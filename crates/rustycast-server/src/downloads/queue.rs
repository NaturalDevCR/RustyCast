//! The queue of downloads: what is next, what happens after a failure, and who may stop it.
//!
//! Its threads only exist while there is something to do. [`wake`] starts them.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::{self, Kind, Link, Source, Target};
use rustycast_downloads::process::Cancelled;
use rustycast_downloads::song::Song;
use rustycast_store::{
    Batch, Download, DownloadOptions, DownloadPage, DownloadState, DownloadView, Next, Place,
    Store, StoreError, Which, now,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::preview::may_use_other_sites;
use super::song::{Outcome, download};
use super::try_lock;
use crate::app::{AlertKind, App, Event, lock};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::splits;

/// Where the database keeps why the queue is paused.
const PAUSED: &str = "downloads_paused";
/// The key of the alert.
const ALERT: &str = "downloads";
/// How long a site that has had enough is left alone, in seconds.
const BLOCKED: i64 = 30 * 60;
/// How long to wait before the second and the third attempt, in seconds.
const RETRY: [i64; 2] = [60, 300];
/// How many attempts can have failed before the last one.
pub(super) const ATTEMPTS: i64 = RETRY.len() as i64;
/// So many failures of the same kind, one after the other, are no coincidence.
const TOO_MANY: u32 = 3;
/// How long the queue rests if song after song finds no connection or memory, in seconds.
const REST: i64 = 300;
/// How long it goes on like that before the songs themselves count as failed.
const OUTAGE: Duration = Duration::from_secs(24 * 3600);
/// Without another failure for this long, it was over.
const CALM: Duration = Duration::from_secs(3600);
/// How often progress is told.
const TELL: Duration = Duration::from_millis(500);
/// An account that was needed once is used from the start for this long.
const ACCOUNT: Duration = Duration::from_secs(6 * 3600);

const HOUR: Duration = Duration::from_secs(3600);
/// The longest break between looking for a song and downloading it.
const BREATH: Duration = Duration::from_secs(10);

/// Why nothing is downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pause {
    /// Somebody wanted it.
    Person,
    DiskFull,
}

struct Outage {
    since: Instant,
    last: Instant,
    songs: HashSet<i64>,
}

struct Running {
    cancel: Arc<AtomicBool>,
    /// From 0 to 1.
    progress: f64,
}

/// When the downloads of the last hour began, by site. A restart of the server forgets them.
#[derive(Default)]
struct Hour(HashMap<Source, VecDeque<Instant>>);

impl Hour {
    fn began(&mut self, site: Source, now: Instant) {
        let times = self.0.entry(site).or_default();
        times.retain(|at| now.duration_since(*at) < HOUR);
        times.push_back(now);
    }

    /// The last one did not contact its site after all.
    fn forget_one(&mut self, site: Source) {
        if let Some(times) = self.0.get_mut(&site) {
            times.pop_back();
        }
    }

    /// The sites that have given as much as they may, and how long that lasts.
    fn full(&self, most: u32, now: Instant) -> Vec<(Source, Duration)> {
        let most = most as usize;
        if most == 0 {
            return Vec::new();
        }
        let left = |times: &VecDeque<Instant>| {
            // As soon as this one is over, there is room for another.
            let at = times.get(times.len().checked_sub(most)?)?;
            HOUR.checked_sub(now.duration_since(*at)).filter(|left| !left.is_zero())
        };
        self.0.iter().filter_map(|(site, times)| Some((*site, left(times)?))).collect()
    }
}

#[derive(Default)]
struct State {
    paused: Option<Pause>,
    workers: u32,
    /// Changes with every [`wake`], so that nobody goes to sleep on old news.
    news: u64,
    running: BTreeMap<i64, Running>,
    /// Until when a site is left alone.
    blocked: HashMap<Source, i64>,
    hour: Hour,
    /// Since when a site only answers with an account.
    account: HashMap<Source, Instant>,
    /// The songs that found no connection or too little memory, one after the other.
    outage: Option<Outage>,
    /// Until when nothing is tried because of that.
    rest: Option<i64>,
    /// How often in a row a site refused, and how often yt-dlp did not understand it.
    blocks: u32,
    misreads: u32,
    /// When the last download began or ended.
    last: Option<Instant>,
    told: Option<Instant>,
}

pub(super) struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

impl State {
    /// The sites that have reached the limit for an hour, and until when.
    fn limited(&self, most: u32) -> Vec<(Source, i64)> {
        let now = now();
        let until = |left: Duration| now + left.as_secs().cast_signed() + 1;
        let full = self.hour.full(most, Instant::now());
        full.into_iter().map(|(site, left)| (site, until(left))).collect()
    }
}

impl Queue {
    pub fn new(store: &Store) -> Self {
        if let Err(e) = store.restart_downloads() {
            tracing::error!("the queue of downloads: {e}");
        }
        let paused = store.setting(PAUSED).unwrap_or_else(|e| {
            tracing::error!("the queue of downloads: {e}");
            None
        });
        let state = State { paused: paused.flatten(), ..State::default() };
        Self { state: Mutex::new(state), changed: Condvar::new() }
    }

    /// Lets threads that sleep look again whether they have to end. Never waits.
    pub fn hurry(&self) {
        if let Some(mut state) = try_lock(&self.state) {
            state.news += 1;
        }
        self.changed.notify_all();
    }

    /// Never waits.
    pub fn is_idle(&self) -> bool {
        try_lock(&self.state).is_some_and(|s| s.workers == 0)
    }

    fn sleep(&self, news: u64, limit: Duration) {
        let state = lock(&self.state);
        if state.news == news {
            let slept = self.changed.wait_timeout(state, limit);
            drop(slept.unwrap_or_else(PoisonError::into_inner));
        }
    }

    /// Until when a site is left alone, if it is.
    pub fn blocked_until(&self, source: Source) -> Option<i64> {
        lock(&self.state).blocked.get(&source).copied().filter(|until| *until > now())
    }

    /// Leaves a site alone that wants no more requests. Gives until when.
    pub fn block(&self, source: Source) -> i64 {
        let until = now() + BLOCKED;
        lock(&self.state).blocked.insert(source, until);
        until
    }

    pub fn needs_account(&self, source: Source) -> bool {
        lock(&self.state).account.get(&source).is_some_and(|since| since.elapsed() < ACCOUNT)
    }

    pub fn account_was_needed(&self, source: Source) {
        lock(&self.state).account.insert(source, Instant::now());
    }
}

/// Not with the queue locked.
pub(super) fn tell(app: &App, list: bool) {
    app.emit(Event::Downloads { list, ready: app.downloads.is_open() });
}

/// How far a download is.
pub(super) fn progress(app: &App, id: i64, done: f64) {
    let mut state = lock(&app.downloads.queue.state);
    if let Some(running) = state.running.get_mut(&id) {
        running.progress = done;
    }
    if state.told.is_none_or(|at| at.elapsed() >= TELL) {
        state.told = Some(Instant::now());
        drop(state);
        tell(app, false);
    }
}

/// Looks for something to do. Call this whenever something could be possible that was not before.
pub fn wake(app: &Arc<App>) {
    let queue = &app.downloads.queue;
    let open = app.downloads.is_open() && !app.is_stopping();
    let parallel = app.downloads.settings().parallel;
    let mut state = lock(&queue.state);
    state.news += 1;
    if open && state.paused.is_none() {
        while state.workers < parallel {
            state.workers += 1;
            let app = app.clone();
            let thread = std::thread::Builder::new().name("rc-download".into());
            if let Err(e) = thread.spawn(move || work(&app)) {
                state.workers -= 1;
                tracing::error!("no thread for downloads: {e}");
                break;
            }
        }
    }
    drop(state);
    queue.changed.notify_all();
}

enum Task {
    Download(Box<Download>, Arc<AtomicBool>),
    /// See [`Queue::sleep`].
    Sleep(u64, Duration),
    End,
}

/// Not longer than a minute: the clock of the machine can be changed.
fn seconds(left: i64) -> Duration {
    Duration::from_secs(left.clamp(1, 60).unsigned_abs())
}

/// Takes the next one, or gives up the place of this thread.
fn next(app: &App) -> Result<Task, StoreError> {
    let settings = app.downloads.settings();
    let open = app.downloads.is_open() && !app.is_stopping();
    let mut state = lock(&app.downloads.queue.state);
    if !open || state.paused.is_some() || state.workers > settings.parallel {
        state.workers -= 1;
        return Ok(Task::End);
    }
    let pause = Duration::from_secs(settings.wait.into());
    if let Some(left) = state.last.and_then(|at| pause.checked_sub(at.elapsed()))
        && !left.is_zero()
    {
        return Ok(Task::Sleep(state.news, left));
    }
    let now = now();
    if let Some(until) = state.rest.filter(|until| *until > now) {
        return Ok(Task::Sleep(state.news, seconds(until - now)));
    }
    state.blocked.retain(|_, until| *until > now);
    let limited = state.limited(settings.hourly);
    let resting = limited.iter().map(|(site, _)| *site);
    let mut held: Vec<Source> = state.blocked.keys().copied().chain(resting).collect();
    if held.contains(&Source::Youtube) {
        // Their songs come from there.
        held.extend([Source::Spotify, Source::Deezer]);
    }
    let task = match app.store.next_download(&held) {
        Ok(Next::Download(download)) => {
            let cancel = Arc::new(AtomicBool::new(false));
            let running = Running { cancel: cancel.clone(), progress: 0.0 };
            state.running.insert(download.id, running);
            state.last = Some(Instant::now());
            state.hour.began(site(&download), Instant::now());
            Task::Download(download, cancel)
        }
        Ok(Next::Wait(retry_at)) => {
            let limited = limited.iter().map(|(_, until)| *until);
            let until = state.blocked.values().copied().chain(limited).chain(retry_at).min();
            Task::Sleep(state.news, seconds(until.map_or(60, |at| at - now)))
        }
        Ok(Next::Nothing) => {
            state.workers -= 1;
            Task::End
        }
        Err(e) => {
            state.workers -= 1;
            return Err(e);
        }
    };
    Ok(task)
}

fn work(app: &Arc<App>) {
    loop {
        match next(app) {
            Ok(Task::Download(download, cancel)) => one(app, *download, &cancel),
            Ok(Task::Sleep(news, limit)) => app.downloads.queue.sleep(news, limit),
            Ok(Task::End) => return,
            Err(e) => return tracing::error!("the queue of downloads: {e}"),
        }
    }
}

/// One download from start to end, whatever happens.
fn one(app: &Arc<App>, song: Download, cancel: &AtomicBool) {
    let (id, attempts, site) = (song.id, song.attempts, site(&song));
    tell(app, true);
    let result = catch_unwind(AssertUnwindSafe(|| download(app, song, cancel)));
    let result = result.unwrap_or_else(|_| {
        Err(Failure::new(FailureKind::Internal, "internal error, see the server log"))
    });
    let saved = match &result {
        Ok(Outcome::Done(track)) => app.store.finish_download(id, *track, false),
        // Whoever splits it ends the download as well.
        Ok(Outcome::Splitting) => Ok(()),
        Ok(Outcome::Skipped { track, .. }) => app.store.finish_download(id, *track, true),
        Ok(Outcome::Several(songs)) => {
            let why = Failure::new(FailureKind::NoMatch, "no version is certainly this song");
            app.store.ask_download(id, songs, &why)
        }
        Ok(Outcome::Unsure(e)) => again(app, id, attempts, e),
        Ok(Outcome::Later) => app.store.requeue_download(id, None, false, Some(now() + RETRY[0])),
        Err(e) => failed(app, id, attempts, site, cancel, e),
    };
    if let Err(e) = saved {
        // It stays as it was until the server starts again.
        tracing::error!("the queue of downloads: {e}");
    }
    {
        let mut state = lock(&app.downloads.queue.state);
        state.running.remove(&id);
        let asked = !matches!(result, Ok(Outcome::Skipped { asked: false, .. }));
        state.last = asked.then(Instant::now);
        if !asked || matches!(result, Ok(Outcome::Later)) {
            state.hour.forget_one(site);
        }
        if matches!(result, Ok(Outcome::Done(_) | Outcome::Splitting)) {
            (state.blocks, state.misreads) = (0, 0);
        }
        if got_answer(&result) {
            (state.outage, state.rest) = (None, None);
        }
    }
    if matches!(result, Ok(Outcome::Done(_) | Outcome::Splitting)) {
        app.clear_alert(ALERT);
    }
    if matches!(result, Ok(Outcome::Splitting)) {
        splits::wake(app);
    }
    tell(app, true);
}

/// Whether a site answered, whatever it said.
fn got_answer(result: &Result<Outcome, Failure>) -> bool {
    use FailureKind::{Blocked, Extractor, NeedsLogin, NoMatch, TooLong, Unavailable};
    match result {
        Ok(Outcome::Done(_) | Outcome::Splitting | Outcome::Several(_) | Outcome::Unsure(_)) => {
            true
        }
        Ok(Outcome::Skipped { asked, .. }) => *asked,
        Ok(Outcome::Later) => false,
        Err(e) => {
            matches!(e.kind, Blocked | Extractor | NeedsLogin | NoMatch | TooLong | Unavailable)
        }
    }
}

/// A break between two requests for the same song, like that between downloads but never long.
pub(super) fn breathe(app: &App, cancelled: Cancelled) -> Result<(), Failure> {
    let wait = Duration::from_secs(app.downloads.settings().wait.into()).min(BREATH);
    let began = Instant::now();
    while let Some(left) = wait.checked_sub(began.elapsed()).filter(|left| !left.is_zero()) {
        if cancelled() {
            return Err(Failure::new(FailureKind::Cancelled, "cancelled"));
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
    Ok(())
}

/// Where a song is downloaded from in the end.
fn site(download: &Download) -> Source {
    match download.choice.as_ref().unwrap_or(&download.song).source {
        source if source.is_catalogue() => Source::Youtube,
        source => source,
    }
}

/// Tries it another time, unless that was the last attempt.
fn again(app: &App, id: i64, attempts: i64, e: &Failure) -> Result<(), StoreError> {
    match RETRY.get(usize::try_from(attempts).unwrap_or(usize::MAX)) {
        Some(wait) => app.store.requeue_download(id, Some(e), true, Some(now() + wait)),
        None => {
            log(id, e);
            app.store.fail_download(id, e)
        }
    }
}

fn failed(
    app: &App,
    id: i64,
    attempts: i64,
    site: Source,
    cancel: &AtomicBool,
    e: &Failure,
) -> Result<(), StoreError> {
    let queue = &app.downloads.queue;
    let store = &app.store;
    match e.kind {
        FailureKind::Cancelled if cancel.load(Ordering::Acquire) || app.downloads.is_leaving() => {
            store.fail_download(id, e)
        }
        // The server stops, and goes on with it the next time.
        FailureKind::Cancelled => store.requeue_download(id, None, false, None),
        FailureKind::Network | FailureKind::Memory if is_outage(queue, id) => {
            log(id, e);
            store.requeue_download(id, Some(e), false, Some(now() + REST))
        }
        FailureKind::Network | FailureKind::Memory | FailureKind::Damaged => {
            again(app, id, attempts, e)
        }
        FailureKind::Blocked => {
            log(id, e);
            let until = now() + BLOCKED;
            let blocks = {
                let mut state = lock(&queue.state);
                // Several downloads can find out at the same time.
                if state.blocked.insert(site, until).is_none_or(|before| before <= now()) {
                    state.blocks += 1;
                }
                state.blocks
            };
            if blocks >= TOO_MANY {
                app.alert(ALERT, AlertKind::DownloadsFailing, None, &e.message);
            }
            store.requeue_download(id, Some(e), false, Some(until))
        }
        FailureKind::DiskFull => {
            log(id, e);
            store.fail_download(id, e)?;
            set_pause(app, Some(Pause::DiskFull))
        }
        // The addresses of the sound do not live long, and some do not work from the start.
        FailureKind::Extractor if attempts == 0 && e.message.contains("HTTP Error 403") => {
            store.requeue_download(id, Some(e), true, Some(now() + RETRY[0]))
        }
        FailureKind::Extractor => {
            log(id, e);
            let misreads = {
                let mut state = lock(&queue.state);
                state.misreads += 1;
                state.misreads
            };
            if misreads >= TOO_MANY {
                app.alert(ALERT, AlertKind::DownloadsFailing, None, &e.message);
            }
            store.fail_download(id, e)
        }
        _ => {
            log(id, e);
            store.fail_download(id, e)
        }
    }
}

/// Whether so many songs, one after the other, found no connection or memory that it has nothing to
/// do with them. The queue rests then.
fn is_outage(queue: &Queue, id: i64) -> bool {
    let mut state = lock(&queue.state);
    let now = Instant::now();
    let before = state.outage.take().filter(|o| o.last.elapsed() < CALM);
    let mut o = before.unwrap_or(Outage { since: now, last: now, songs: HashSet::new() });
    o.last = now;
    o.songs.insert(id);
    let outage = o.songs.len() >= TOO_MANY as usize && o.since.elapsed() < OUTAGE;
    state.outage = Some(o);
    if outage {
        state.rest = Some(rustycast_store::now() + REST);
    }
    outage
}

fn log(id: i64, e: &Failure) {
    tracing::warn!(download = id, kind = ?e.kind, "a download failed: {e}");
}

fn set_pause(app: &App, pause: Option<Pause>) -> Result<(), StoreError> {
    app.store.set_setting(PAUSED, &pause)?;
    lock(&app.downloads.queue.state).paused = pause;
    tell(app, true);
    Ok(())
}

/// Starts no more downloads. Those that run go on.
pub fn pause(app: &App) -> ApiResult<()> {
    app.downloads.ready()?;
    Ok(set_pause(app, Some(Pause::Person))?)
}

/// Goes on, also with sites that wanted no more requests for a while.
pub fn resume(app: &Arc<App>) -> ApiResult<()> {
    app.downloads.ready()?;
    set_pause(app, None)?;
    {
        let mut state = lock(&app.downloads.queue.state);
        state.blocked.clear();
        state.rest = None;
    }
    app.store.hurry_downloads()?;
    wake(app);
    Ok(())
}

/// Fails if somebody may not see it, as if it did not exist.
pub(super) fn check(app: &App, auth: &Auth, which: Which) -> ApiResult<Batch> {
    app.downloads.ready()?;
    let batch = match which {
        Which::One(id) => app.store.download(id)?.batch,
        Which::Batch(id) => id,
        Which::All => return Err(ApiError::not_found()),
    };
    let batch = app.store.download_batch(batch)?;
    match auth.limit() {
        Some(s) if !app.store.folder_rules()?.allow(&batch.folder, s) => Err(ApiError::not_found()),
        _ => Ok(batch),
    }
}

/// Cancels what waits or runs. What is over stays as it is.
/// `view`: only what is there.
pub fn cancel(app: &App, auth: &Auth, which: Which, view: Option<DownloadView>) -> ApiResult<()> {
    check(app, auth, which)?;
    stop(app, which, view)?;
    if matches!(view, None | Some(DownloadView::Queue)) {
        for id in app.store.splitting_downloads(which)? {
            match splits::give_up_download(app, id) {
                // The others are cancelled all the same.
                Err(e) if !matches!(which, Which::One(_)) => {
                    tracing::warn!(download = id, "a split was not cancelled: {}", e.message);
                }
                result => result?,
            }
        }
    }
    tell(app, true);
    Ok(())
}

fn stop(app: &App, which: Which, view: Option<DownloadView>) -> Result<(), StoreError> {
    // Held, so that none can begin between the two.
    let state = lock(&app.downloads.queue.state);
    for id in app.store.cancel_downloads(which, view)? {
        if let Some(running) = state.running.get(&id) {
            running.cancel.store(true, Ordering::Release);
        }
    }
    Ok(())
}

/// For the removal of the module. Nothing of the queue stays but its history, and what has arrived
/// and is being split.
pub(super) fn cancel_all(app: &App) -> Result<(), StoreError> {
    stop(app, Which::All, None)?;
    set_pause(app, None)?;
    {
        let mut state = lock(&app.downloads.queue.state);
        state.blocked.clear();
        state.account.clear();
        (state.outage, state.rest) = (None, None);
    }
    app.downloads.queue.hurry();
    app.clear_alert(ALERT);
    tell(app, true);
    Ok(())
}

/// Tries again what failed, and a single download also if it was cancelled.
pub fn retry(app: &Arc<App>, auth: &Auth, which: Which) -> ApiResult<()> {
    if check(app, auth, which)?.source == Source::Other {
        may_use_other_sites(app, auth)?;
    }
    app.store.retry_downloads(which)?;
    changed(app);
    Ok(())
}

/// Changes when something of the queue has its turn. What has failed for now still waits.
pub fn reorder(app: &App, auth: &Auth, which: Which, to: Place) -> ApiResult<()> {
    check(app, auth, which)?;
    match which {
        Which::One(id) => app.store.move_download(id, to)?,
        Which::Batch(id) => app.store.move_batch(id, to, auth.limit())?,
        Which::All => {}
    }
    tell(app, true);
    Ok(())
}

/// Which song it is.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// One of the candidates, counted from 0.
    Candidate(usize),
    /// A link to a video or song of YouTube.
    Link(String),
}

/// Says which song it is, for one that waits for a choice or that failed.
pub fn choose(app: &Arc<App>, auth: &Auth, id: i64, answer: Answer) -> ApiResult<()> {
    check(app, auth, Which::One(id))?;
    let download = app.store.download(id)?;
    if !download.song.source.is_catalogue()
        || !matches!(download.state, DownloadState::NeedsChoice | DownloadState::Failed)
    {
        return Err(ApiError::conflict("there is nothing to choose for this song"));
    }
    let song = match answer {
        Answer::Candidate(i) => {
            download.candidates.get(i).cloned().ok_or_else(ApiError::not_found)?
        }
        Answer::Link(text) => match link::read(&text) {
            Ok(Target::Link(link))
                if (link.source, link.kind) == (Source::Youtube, Kind::Track) =>
            {
                named_by(&link)
            }
            _ => {
                return Err(ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "choice_link",
                    "a link to one song or video of YouTube is needed",
                ));
            }
        },
    };
    app.store.choose_download(id, &song)?;
    changed(app);
    Ok(())
}

/// A song of which only the address is known.
fn named_by(link: &Link) -> Song {
    Song {
        source: link.source,
        id: link.id.clone(),
        url: link.url(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        genre: String::new(),
        year: None,
        duration: None,
        artwork: None,
        exact: false,
        parts: 0,
    }
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Progress {
    pub id: i64,
    /// From 0 to 1.
    pub done: f64,
}

/// A site that is left alone for a while.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Blocked {
    pub source: Source,
    pub until: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DownloadList {
    #[serde(flatten)]
    pub page: DownloadPage,
    /// How far those of this page are that are being downloaded.
    pub progress: Vec<Progress>,
    pub paused: Option<Pause>,
    /// The sites that want no more requests.
    pub blocked: Vec<Blocked>,
    /// The sites that have reached the limit for an hour.
    pub limited: Vec<Blocked>,
    /// The last options of whoever asks.
    pub options: DownloadOptions,
    /// Whoever asks may use other sites than the known ones.
    pub other_sites: bool,
}

pub fn list(
    app: &App,
    auth: &Auth,
    view: DownloadView,
    collapsed: &[i64],
    (limit, offset): (u32, u32),
) -> ApiResult<DownloadList> {
    app.downloads.ready()?;
    let page = app.store.downloads(view, auth.limit(), collapsed, (limit.min(500), offset))?;
    let options = match auth.user {
        Some(user) => app.store.download_preference(user)?,
        None => None,
    };
    let settings = app.downloads.settings();
    let other_sites = auth.role == rustycast_store::Role::Admin && settings.other_sites;
    let state = lock(&app.downloads.queue.state);
    let running = page.downloads.iter().filter_map(|d| Some((d.id, state.running.get(&d.id)?)));
    let progress = running.map(|(id, r)| Progress { id, done: r.progress }).collect();
    let blocked =
        state.blocked.iter().map(|(source, until)| Blocked { source: *source, until: *until });
    let limited = state.limited(settings.hourly).into_iter();
    let limited = limited.map(|(source, until)| Blocked { source, until }).collect();
    let now = now();
    Ok(DownloadList {
        progress,
        paused: state.paused,
        blocked: blocked.filter(|b| b.until > now).collect(),
        limited,
        options: options.unwrap_or_default(),
        other_sites,
        page,
    })
}

/// Tells about a change, and looks for something to do.
pub(super) fn changed(app: &Arc<App>) {
    tell(app, true);
    wake(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_hour_has_room_for_so_many_downloads_of_each_site() {
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(60 * minutes);
        let mut hour = Hour::default();
        for minute in [0, 10, 20] {
            hour.began(Source::Youtube, at(minute));
        }
        hour.began(Source::Soundcloud, at(20));
        assert_eq!(hour.full(4, at(20)), []);
        assert_eq!(hour.full(0, at(20)), [], "no limit");
        let left = |minutes: u64| [(Source::Youtube, Duration::from_secs(60 * minutes))];
        assert_eq!(hour.full(3, at(20)), left(40), "until the first is an hour ago");
        assert_eq!(hour.full(2, at(20)), left(50), "after a lower limit, the second counts");
        assert_eq!(hour.full(3, at(60)), []);

        hour.began(Source::Youtube, at(60));
        assert_eq!(hour.full(3, at(60)), left(10));
        hour.forget_one(Source::Youtube);
        assert_eq!(hour.full(3, at(60)), []);
    }
}
