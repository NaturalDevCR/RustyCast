//! Watched playlists: looks at them from time to time, and puts their new songs into the queue.
//!
//! The thread only exists while a playlist is due. [`wake`] starts it, at least once an hour.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::{self, Kind, Source, Target};
use rustycast_downloads::naming::Pattern;
use rustycast_store::{DownloadOptions, NewWatch, Role, StoreError, Watch, WatchPause, now};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::preview::{self, check_options, may_use_other_sites, read_target};
use super::queue;
use crate::app::{App, lock};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;

/// How long reading a playlist may take. Longer than for people, because nobody waits.
const PATIENCE: Duration = Duration::from_secs(180);
/// How long to wait after a failure that has nothing to do with the playlist, in seconds.
const RETRY: i64 = 3600;
/// Hours between two looks.
const INTERVALS: [u32; 4] = [6, 12, 24, 168];

#[derive(Default)]
struct State {
    running: bool,
    /// Something is due that the thread may not have seen.
    news: bool,
    current: Option<i64>,
}

#[derive(Default)]
pub(super) struct Watcher(Mutex<State>);

/// Looks at the playlists that are due. Touches the database, so not for async workers.
pub fn wake(app: &Arc<App>) {
    if !app.downloads.is_open() || app.is_stopping() {
        return;
    }
    let mut state = lock(&app.downloads.watcher.0);
    state.news = true;
    if state.running {
        return;
    }
    state.running = true;
    drop(state);
    let owner = app.clone();
    let thread = std::thread::Builder::new().name("rc-watch".into());
    if let Err(e) = thread.spawn(move || work(&owner)) {
        lock(&app.downloads.watcher.0).running = false;
        tracing::error!("no thread for watched playlists: {e}");
    }
}

/// Whether nothing is looked at. Then nothing new comes into the queue either.
pub(super) fn is_idle(app: &App) -> bool {
    !lock(&app.downloads.watcher.0).running
}

fn work(app: &Arc<App>) {
    let watcher = &app.downloads.watcher.0;
    loop {
        lock(watcher).news = false;
        let due = if app.is_stopping() || !app.downloads.is_open() {
            Ok(None)
        } else {
            app.store.next_watch()
        };
        let result = match due {
            Ok(Some(watch)) => {
                lock(watcher).current = Some(watch.id);
                queue::tell(app, true);
                let result = look(app, &watch);
                lock(watcher).current = None;
                queue::changed(app);
                result
            }
            Ok(None) => Ok(false),
            Err(e) => Err(e),
        };
        // Whether to look for the next one, whatever the news are.
        let (go_on, well) = match result {
            Ok(go_on) => (go_on, true),
            // Deleted while it was read.
            Err(StoreError::NotFound) => (true, true),
            Err(e) => {
                tracing::error!("watched playlists: {e}");
                (false, false)
            }
        };
        let mut state = lock(watcher);
        if !go_on && !(well && state.news) {
            state.running = false;
            return;
        }
    }
}

/// Looks at one of them. Afterwards it is not due any more, unless this gives `false` because the
/// server stops or the module goes.
fn look(app: &App, watch: &Watch) -> Result<bool, StoreError> {
    let read = catch_unwind(AssertUnwindSafe(|| read(app, watch))).unwrap_or_else(|_| {
        Err(Failure::new(FailureKind::Internal, "internal error, see the server log").into())
    });
    let failure = match read {
        Ok((songs, incomplete)) => {
            // Whoever changed it meanwhile gets another look.
            let new = app.store.watch_read(watch, &songs, incomplete)?.unwrap_or_default();
            if new > 0 {
                tracing::info!(watch = watch.id, new, "new songs in a watched playlist");
            }
            return Ok(true);
        }
        Err(Refusal::Leaving) => return Ok(false),
        Err(Refusal::Pause(why)) => {
            tracing::warn!(watch = watch.id, ?why, "a playlist is not watched any more");
            app.store.pause_watch(watch.id, Some(why))?;
            return Ok(true);
        }
        Err(Refusal::Later(until)) => {
            app.store.postpone_watch(watch.id, until)?;
            return Ok(true);
        }
        Err(Refusal::Failed(e)) => e,
    };
    tracing::warn!(watch = watch.id, kind = ?failure.kind, "a watched playlist: {failure}");
    use FailureKind::{Blocked, Cancelled, Memory, Network};
    if failure.kind == Blocked {
        app.downloads.queue.block(watch.source);
    }
    let wait = match failure.kind {
        Network | Memory | Blocked | Cancelled => RETRY,
        _ => i64::from(watch.every) * 3600,
    };
    app.store.watch_failed(watch.id, &failure, now() + wait)?;
    Ok(true)
}

enum Refusal {
    Failed(Failure),
    Pause(WatchPause),
    /// The site wants no requests until then.
    Later(i64),
    Leaving,
}

impl From<Failure> for Refusal {
    fn from(e: Failure) -> Self {
        Self::Failed(e)
    }
}

/// What it is about if something is not allowed, and a failure of its own if it is something else.
fn because(why: WatchPause) -> impl Fn(ApiError) -> Refusal {
    move |e| {
        if e.status.is_server_error() {
            Refusal::Failed(super::song::internal(e.message))
        } else {
            Refusal::Pause(why)
        }
    }
}

/// Whoever it belongs to has to be allowed all of it now, and not only when it was created.
fn permitted(app: &App, watch: &Watch) -> Result<(), Refusal> {
    let users = app.store.users().map_err(super::song::internal)?;
    let owner = users.into_iter().find(|u| Some(u.id) == watch.owner_id);
    let owner = owner.ok_or(Refusal::Pause(WatchPause::OwnerGone))?;
    let auth = Auth {
        name: owner.name,
        role: owner.role,
        stations: owner.stations,
        user: Some(owner.id),
        key: None,
        ip: std::net::Ipv4Addr::LOCALHOST.into(),
    };
    auth.need(Role::Manager).map_err(because(WatchPause::OwnerRole))?;
    if watch.source == Source::Other {
        may_use_other_sites(app, &auth).map_err(because(WatchPause::OtherSites))?;
    }
    let folder = DownloadOptions { playlist: None, ..watch.options.clone() };
    check_options(app, &auth, folder, None).map_err(because(WatchPause::Folder))?;
    check_options(app, &auth, watch.options.clone(), None)
        .map_err(because(WatchPause::Playlist))?;
    Ok(())
}

type Songs = Vec<rustycast_downloads::song::Song>;

/// Its songs, and whether there are more that cannot be read.
fn read(app: &App, watch: &Watch) -> Result<(Songs, bool), Refusal> {
    permitted(app, watch)?;
    let module = &app.downloads;
    if let Some(until) = module.queue.blocked_until(watch.source) {
        return Err(Refusal::Later(until));
    }
    let leaving = || app.is_stopping() || module.is_leaving();
    let target = match watch.source {
        Source::Other => Target::Site(watch.link.clone()),
        _ => link::read(&watch.link)
            .map_err(|e| Failure::new(FailureKind::Internal, e.to_string()))?,
    };
    // People do not wait for this. It starts again after them.
    let result = loop {
        while module.previews.people_wait() && !leaving() {
            std::thread::sleep(Duration::from_millis(100));
        }
        let start = Instant::now();
        let interrupted = AtomicBool::new(false);
        let cancelled = || {
            if module.previews.people_wait() {
                interrupted.store(true, Ordering::Release);
            }
            interrupted.load(Ordering::Acquire) || start.elapsed() > PATIENCE || leaving()
        };
        let result = read_target(app, &target, &cancelled);
        if leaving() {
            return Err(Refusal::Leaving);
        }
        let done = result.as_ref().is_ok_and(|read| read.listing.is_ok());
        if done || !interrupted.into_inner() {
            break result;
        }
    };
    let found = match result {
        Ok(found) => found.listing?,
        // The tools are being changed.
        Err(e) if e.code == "module_not_installed" => return Err(Refusal::Leaving),
        Err(e) => return Err(Failure::new(FailureKind::Network, e.message).into()),
    };
    if found.songs.is_empty() {
        // Whoever empties a playlist and whoever gets no answer look the same.
        return Err(Failure::new(FailureKind::Unavailable, "there are no songs").into());
    }
    Ok((found.songs, found.cut))
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WatchStatus {
    #[serde(flatten)]
    pub watch: Watch,
    /// It is being looked at right now.
    pub checking: bool,
}

fn status(app: &App, watch: Watch) -> WatchStatus {
    let checking = lock(&app.downloads.watcher.0).current == Some(watch.id);
    WatchStatus { watch, checking }
}

pub fn list(app: &App, auth: &Auth) -> ApiResult<Vec<WatchStatus>> {
    app.downloads.ready()?;
    Ok(app.store.watches(auth.limit())?.into_iter().map(|w| status(app, w)).collect())
}

/// Fails if somebody may not see it, as if it did not exist.
fn seen(app: &App, auth: &Auth, id: i64) -> ApiResult<Watch> {
    app.downloads.ready()?;
    let watch = app.store.watch(id)?;
    auth.may_put(app, &watch.options.folder)?;
    Ok(watch)
}

/// Whoever makes it download something needs the right to do so, not only its owner.
fn may_start(app: &App, auth: &Auth, watch: &Watch) -> ApiResult<()> {
    if watch.source == Source::Other { may_use_other_sites(app, auth) } else { Ok(()) }
}

fn account(auth: &Auth) -> ApiResult<i64> {
    auth.user
        .ok_or_else(|| ApiError::conflict("only an account can watch playlists, not an API key"))
}

/// What is added later has no place among the others. Takes checked options, as they are saved.
fn unnumbered(options: DownloadOptions) -> ApiResult<DownloadOptions> {
    if Pattern::or_usual(&options.name).is_numbered() {
        return Err(ApiError::invalid("songs of a watched playlist have no number"));
    }
    Ok(options)
}

fn interval(every: u32) -> ApiResult<u32> {
    if INTERVALS.contains(&every) {
        Ok(every)
    } else {
        Err(ApiError::invalid("the interval must be 6, 12, 24 or 168 hours"))
    }
}

fn daily() -> u32 {
    24
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewWatchedPlaylist {
    /// Of a preview of a playlist.
    pub preview: String,
    /// Download the songs that are in it now. Otherwise, only those that are added later.
    pub all: bool,
    /// Hours between two looks at it: 6, 12, 24 or 168.
    #[serde(default = "daily")]
    #[schema(default = 24)]
    pub every: u32,
    pub options: DownloadOptions,
}

pub fn create(app: &Arc<App>, auth: &Auth, new: NewWatchedPlaylist) -> ApiResult<WatchStatus> {
    app.downloads.ready()?;
    let owner = account(auth)?;
    let every = interval(new.every)?;
    let (preview, link) = preview::take(app, auth, &new.preview)?;
    if preview.kind != Some(Kind::Playlist) {
        return Err(ApiError::invalid("only playlists can be watched"));
    }
    if preview.source == Source::Other {
        may_use_other_sites(app, auth)?;
    }
    let title = if preview.title.is_empty() { &link } else { &preview.title };
    let (options, folder) = check_options(app, auth, new.options, Some(title))?;
    let options = unnumbered(options)?;
    let mut last = DownloadOptions { playlist: None, ..options.clone() };
    // A list cannot have numbers, so this says nothing about wanting them for downloads.
    if let Some(before) = app.store.download_preference(owner)?
        && Pattern::or_usual(&before.name).is_numbered()
    {
        last.name = before.name;
    }
    app.store.set_download_preference(owner, &last)?;
    auth.target(app, &folder)?;
    let watch = NewWatch {
        title,
        link: &link,
        source: preview.source,
        options: &DownloadOptions { folder, subfolder: false, ..options },
        every,
        owner,
        incomplete: preview.incomplete,
    };
    let songs: Songs = preview.songs.into_iter().map(|s| s.song).collect();
    let id = app.store.create_watch(&watch, &songs, new.all)?;
    auth.audit(app, "watch.create", title);
    queue::changed(app);
    Ok(status(app, app.store.watch(id)?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchChange {
    pub options: Option<DownloadOptions>,
    pub every: Option<u32>,
    /// `false` also looks at it at once.
    pub paused: Option<bool>,
    /// It belongs to whoever asks from now on. Only for administrators.
    pub take_over: Option<bool>,
}

pub fn change(app: &Arc<App>, auth: &Auth, id: i64, new: WatchChange) -> ApiResult<WatchStatus> {
    let watch = seen(app, auth, id)?;
    if new.options.is_some() || new.every.is_some() || new.paused == Some(false) {
        may_start(app, auth, &watch)?;
    }
    let every = interval(new.every.unwrap_or(watch.every))?;
    let owner = if new.take_over == Some(true) {
        auth.need(Role::Admin)?;
        Some(account(auth)?)
    } else {
        None
    };
    if let Some(options) = new.options {
        let (options, folder) = check_options(app, auth, options, Some(&watch.title))?;
        let options = unnumbered(options)?;
        if folder != watch.options.folder {
            auth.target(app, &folder)?;
        }
        let options = DownloadOptions { folder, subfolder: false, ..options };
        app.store.update_watch(id, &options, every)?;
    } else if new.every.is_some() {
        app.store.update_watch(id, &watch.options, every)?;
    }
    if let Some(owner) = owner {
        app.store.set_watch_owner(id, owner)?;
        auth.audit(app, "watch.take_over", &watch.title);
    }
    match new.paused {
        Some(true) => app.store.pause_watch(id, Some(WatchPause::Person))?,
        Some(false) => app.store.pause_watch(id, None)?,
        None => {}
    }
    queue::tell(app, true);
    wake(app);
    Ok(status(app, app.store.watch(id)?))
}

/// The songs stay, and those in the queue too.
pub fn delete(app: &App, auth: &Auth, id: i64) -> ApiResult<()> {
    let watch = seen(app, auth, id)?;
    app.store.delete_watch(id)?;
    auth.audit(app, "watch.delete", &watch.title);
    queue::tell(app, true);
    Ok(())
}

/// Looks at it as soon as possible.
pub fn check(app: &Arc<App>, auth: &Auth, id: i64) -> ApiResult<()> {
    let watch = seen(app, auth, id)?;
    may_start(app, auth, &watch)?;
    if watch.paused.is_some() {
        return Err(ApiError::conflict("this playlist is paused"));
    }
    app.store.postpone_watch(id, now())?;
    wake(app);
    Ok(())
}
