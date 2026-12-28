//! The optional module that downloads music: what is installed, the jobs that change it, and the
//! queue of songs. Until an administrator installs it, it has no folder, uses no network and runs no
//! thread.
//!
//! Locks are taken in this order:
//!
//! 1. `turn`, by whoever changes the files, for as long as that takes. While `state` is held it is
//!    only tried, never waited for.
//! 2. `state`, for moments. Never while a program runs or something is downloaded, and never around
//!    `keep`, `delete`, `remove` or `tidy` of [`Tools`], which wait for installations.
//! 3. The locks inside the store and the channel of events.
//!
//! The queue has a lock of its own, which is never held together with the first two.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rustycast_downloads::ToolError;
use rustycast_downloads::convert::Ffmpeg;
use rustycast_downloads::cookies::{CookieError, CookieFailure, Cookies, SiteCookies};
use rustycast_downloads::release::Release;
use rustycast_downloads::tools::{Channel, Tool, Toolbox, Tools};
use rustycast_store::{Store, StoreError, now};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::{App, Event, lock};
use crate::config::Config;
use crate::error::{ApiError, ApiResult};

mod find;
mod import;
mod jobs;
mod preview;
mod queue;
mod song;
pub mod watch;

pub(crate) use import::add_to_playlist;
pub use jobs::{daily, recover, start};
pub use preview::{NewDownload, Preview, PreviewSong, create, preview};
pub(crate) use preview::{check_playlist, check_quality};
pub use queue::{
    Answer, Blocked, DownloadList, Pause, Progress, cancel, choose, list, pause, reorder, resume,
    retry, wake,
};

/// Where the database keeps [`Stored`].
const KEY: &str = "downloader";
const DAY: i64 = 86_400;

/// What the database remembers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    installed: bool,
    channel: Channel,
    tools: BTreeMap<Tool, StoredTool>,
    checked_at: Option<i64>,
    /// Why YouTube did not answer at the last test of the versions in use.
    youtube: Option<String>,
    /// Why there was no such test: too little memory.
    untested: Option<String>,
    cookies: StoredCookies,
    settings: DownloadSettings,
}

/// How the queue works.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct DownloadSettings {
    /// Downloads at the same time.
    #[schema(minimum = 1, maximum = 4)]
    pub parallel: u32,
    /// Seconds between two downloads.
    #[schema(maximum = 300)]
    pub wait: u32,
    /// Downloads within an hour from the same site. 0: as many as possible.
    #[schema(maximum = 2000)]
    pub hourly: u32,
    /// Administrators may use all sites that yt-dlp knows.
    pub other_sites: bool,
}

/// Changes to [`DownloadSettings`]. What is left out stays as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NewDownloadSettings {
    /// Downloads at the same time.
    #[schema(minimum = 1, maximum = 4)]
    pub parallel: Option<u32>,
    /// Seconds between two downloads.
    #[schema(maximum = 300)]
    pub wait: Option<u32>,
    /// Downloads within an hour from the same site. 0: as many as possible.
    #[schema(maximum = 2000)]
    pub hourly: Option<u32>,
    /// Administrators may use all sites that yt-dlp knows.
    pub other_sites: Option<bool>,
}

impl NewDownloadSettings {
    pub fn check(&self) -> ApiResult<()> {
        if self.parallel.is_some_and(|n| !(1..=4).contains(&n))
            || self.wait.is_some_and(|w| w > 300)
            || self.hourly.is_some_and(|n| n > 2000)
        {
            return Err(ApiError::invalid(
                "1 to 4 downloads at once, up to 300 seconds between them, and up to 2000 in an hour",
            ));
        }
        Ok(())
    }
}

impl Default for DownloadSettings {
    fn default() -> Self {
        // YouTube refuses after about 300 videos in an hour without an account, and yt-dlp advises
        // 5 to 10 seconds between them.
        Self { parallel: 1, wait: 10, hourly: 150, other_sites: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StoredTool {
    active: Version,
    previous: Option<Kept>,
    /// Installed, but YouTube did not work with it, or there was too little memory to find out.
    waiting: Option<Kept>,
    latest: Option<Version>,
}

/// A version that is there but not in use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    version: Version,
    /// Why YouTube did not answer at its last test. Forgotten with another QuickJS.
    youtube: Option<String>,
    /// Why there was no such test. This stays with another QuickJS: there is still none.
    untested: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct StoredCookies {
    uploaded_at: Option<i64>,
    youtube: CookieState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Version {
    pub name: String,
    pub published_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModuleState {
    NotInstalled,
    Installing,
    Ready,
    /// Tools are missing or do not work. Installing again repairs this.
    Broken,
    Removing,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ModuleStatus {
    pub state: ModuleState,
    /// Something is being done, so nothing else can be started.
    pub busy: bool,
    /// What is being downloaded right now.
    pub work: Option<Work>,
    /// Why the last attempt failed.
    pub problem: Option<Problem>,
    pub channel: Channel,
    pub tools: Vec<ToolStatus>,
    pub checked_at: Option<i64>,
    /// Why YouTube did not answer at the last test of the versions in use. This can have to do with
    /// the address of the server.
    pub youtube: Option<String>,
    /// Why YouTube could not be asked at that test: too little memory. This says nothing about
    /// YouTube.
    pub untested: Option<String>,
    /// FFmpeg belongs to the system and is not updated here.
    pub system_ffmpeg: bool,
    pub cookies: CookieStatus,
    pub settings: DownloadSettings,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ToolStatus {
    pub tool: Tool,
    pub active: Version,
    pub previous: Option<Version>,
    /// Installed, but not in use because YouTube did not work with it, or could not be asked.
    pub waiting: Option<Version>,
    /// Why YouTube could not be asked with the version that is waiting: too little memory.
    pub untested: Option<String>,
    /// Set if there is something newer.
    pub update: Option<Version>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Work {
    pub tool: Option<Tool>,
    /// In bytes.
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct CookieStatus {
    pub uploaded_at: Option<i64>,
    pub sites: Vec<SiteCookies>,
    /// Whether YouTube accepted them at the last test.
    pub youtube: CookieState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CookieState {
    #[default]
    Untested,
    Accepted,
    Rejected,
}

/// What takes a while and runs on a thread of its own, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Also repairs what is installed.
    Install,
    Uninstall,
    Update(Tool),
    Check,
    /// Asks YouTube again with the versions in use.
    Test,
    TestCookies,
}

#[derive(Default)]
struct State {
    stored: Stored,
    job: Option<Job>,
    work: Option<Work>,
    problem: Option<Problem>,
    /// A tool is there but did not work when it was last checked.
    broken: bool,
    /// The folder allowed no programs when a tool was last run. Whatever else is done, this stays a
    /// problem until one runs.
    not_executable: bool,
    /// Versions that something runs right now. They stay on the disk until it ends. The same one can
    /// be here several times.
    reserved: Vec<(Tool, String)>,
}

impl State {
    /// Forgets the last problem, and shows what is still wrong.
    fn no_new_problem(&mut self) {
        self.problem = self.not_executable.then(|| ToolError::NotExecutable.into());
    }
}

/// See the top of this file for the order of the locks.
pub struct Module {
    modules: PathBuf,
    folder: PathBuf,
    tools: Tools,
    cookies: Cookies,
    turn: Mutex<()>,
    state: Mutex<State>,
    /// The module is being removed, so whatever uses the tools has to end.
    leaving: AtomicBool,
    queue: queue::Queue,
    previews: preview::Previews,
    watcher: watch::Watcher,
}

/// The tools of the versions in use. They stay on the disk until this is dropped, even if others
/// take their place.
pub(crate) struct Reserved<'a, T = Toolbox> {
    pub tools: T,
    versions: Vec<(Tool, String)>,
    module: &'a Module,
}

impl<T> Reserved<'_, T> {
    /// Whether the module is being removed, and what is used here belongs to it.
    pub fn is_leaving(&self) -> bool {
        !self.versions.is_empty() && self.module.is_leaving()
    }
}

impl<T> Drop for Reserved<'_, T> {
    fn drop(&mut self) {
        let mut state = lock(&self.module.state);
        for version in &self.versions {
            if let Some(i) = state.reserved.iter().position(|v| v == version) {
                state.reserved.swap_remove(i);
            }
        }
    }
}

impl From<&Release> for Version {
    fn from(r: &Release) -> Self {
        Self { name: r.version.clone(), published_at: r.published_at }
    }
}

impl StoredTool {
    fn new(active: Version) -> Self {
        Self { latest: Some(active.clone()), active, previous: None, waiting: None }
    }

    /// Forgets a version that is not in use.
    fn drop_kept(&mut self, name: &str) {
        for kept in [&mut self.previous, &mut self.waiting] {
            kept.take_if(|k| k.version.name == name);
        }
    }

    /// Keeps a version for later that is not in use. A refusal by YouTube stays known if there was
    /// too little memory to ask again.
    fn wait(&mut self, mut new: Kept) {
        // It can be the one before, after returning to an older one.
        for kept in [&mut self.previous, &mut self.waiting] {
            let same = kept.take_if(|k| k.version.name == new.version.name);
            if let Some(why) = same.and_then(|k| k.youtube)
                && new.untested.is_some()
            {
                (new.youtube, new.untested) = (Some(why), None);
            }
        }
        self.waiting = Some(new);
    }

    /// Everything that has to stay on the disk.
    fn versions(&self) -> impl Iterator<Item = &Version> {
        let kept = self.previous.iter().chain(&self.waiting).map(|k| &k.version);
        std::iter::once(&self.active).chain(kept)
    }
}

impl Stored {
    /// Puts a version in use. The one before stays, to be able to return to it, together with what
    /// is known about each.
    fn switch(&mut self, tool: Tool, to: Kept) {
        let Some(t) = self.tools.get_mut(&tool) else { return };
        let version = std::mem::replace(&mut t.active, to.version);
        let mut before = Kept { version, youtube: None, untested: None };
        if tool == Tool::YtDlp {
            before.youtube = std::mem::replace(&mut self.youtube, to.youtube);
            before.untested = std::mem::replace(&mut self.untested, to.untested);
            t.previous = Some(before);
        } else {
            t.previous = Some(before);
            if tool == Tool::Quickjs {
                self.forget_youtube();
                self.untested = to.untested;
            }
        }
    }

    /// Remembers how the test of YouTube ended with the versions in use. A refusal stays known if
    /// there was too little memory to ask again.
    fn tested(&mut self, refused: Option<&ToolError>) {
        if self.youtube.is_none() || !matches!(refused, Some(ToolError::Memory(_))) {
            (self.youtube, self.untested) = why(refused);
        }
    }

    /// With another QuickJS, the test of YouTube could end differently for every version of yt-dlp.
    /// FFmpeg has no part in it.
    fn forget_youtube(&mut self) {
        self.tested(None);
        for t in self.tools.values_mut() {
            t.previous.iter_mut().chain(&mut t.waiting).for_each(|k| k.youtube = None);
        }
    }
}

/// Tells that something has changed about a download.
pub(crate) fn tell_list(app: &App) {
    queue::tell(app, true);
}

impl Module {
    pub fn new(config: &Config, store: &Store) -> Self {
        let modules = config.modules_dir();
        let folder = modules.join("downloader");
        let unpacker = config.unpacker.clone();
        let stored = store.setting(KEY).map(Option::unwrap_or_default).unwrap_or_else(|e| {
            tracing::error!("the state of the download module cannot be read: {e}");
            // As installed, or everything would be deleted; without tools, it has to be repaired.
            // The entry stays until something is changed: another version of the server may be able
            // to read it.
            Stored { installed: true, ..Stored::default() }
        });
        Self {
            tools: Tools::new(folder.join("tools"), config.releases.clone(), None, unpacker)
                .with_memory(config.memory.clone()),
            cookies: Cookies::new(folder.join("cookies.txt")),
            modules,
            folder,
            turn: Mutex::default(),
            state: Mutex::new(State { stored, ..State::default() }),
            leaving: AtomicBool::new(false),
            queue: queue::Queue::new(store),
            previews: preview::Previews::default(),
            watcher: watch::Watcher::default(),
        }
    }

    /// Looks on the disk whether the tools and the cookies are there, so not for async workers.
    pub fn status(&self) -> ModuleStatus {
        self.view(&lock(&self.state))
    }

    /// Fails if the tools cannot be used. Touches the disk like [`status`](Self::status).
    pub fn ready(&self) -> ApiResult<()> {
        self.reserve().map(drop)
    }

    /// The tools, if they can be used, for as long as somebody needs them.
    pub(crate) fn reserve(&self) -> ApiResult<Reserved<'_>> {
        let mut state = lock(&self.state);
        if self.is_leaving() || self.condition(&state) != ModuleState::Ready {
            return Err(not_installed());
        }
        let tools = self.toolbox(&state.stored).map_err(|e| match e {
            ToolError::Io(e) => e.into(),
            ToolError::DiskFull => std::io::Error::from(std::io::ErrorKind::StorageFull).into(),
            _ => not_installed(),
        })?;
        let used = state.stored.tools.iter();
        let versions: Vec<_> = used.map(|(tool, t)| (*tool, t.active.name.clone())).collect();
        state.reserved.extend(versions.iter().cloned());
        Ok(Reserved { tools, versions, module: self })
    }

    /// Only FFmpeg, which can also be there without the module. It runs in `home`.
    pub(crate) fn sound(&self, home: PathBuf) -> Option<Reserved<'_, Ffmpeg>> {
        let mut state = lock(&self.state);
        let usable = state.stored.installed && !self.is_leaving();
        let kept = state.stored.tools.get(&Tool::Ffmpeg).filter(|_| usable);
        let version = kept.map(|t| t.active.name.clone());
        let tools = self.tools.sound(version.as_deref(), home)?;
        let mut versions = Vec::new();
        if tools.ffmpeg.starts_with(&self.folder) {
            versions.extend(version.map(|name| (Tool::Ffmpeg, name)));
        }
        state.reserved.extend(versions.iter().cloned());
        Some(Reserved { tools, versions, module: self })
    }

    fn settings(&self) -> DownloadSettings {
        lock(&self.state).stored.settings.clone()
    }

    /// Whether what uses the tools has to end.
    fn is_leaving(&self) -> bool {
        self.leaving.load(Ordering::Acquire)
    }

    /// Whether downloads can be started, without a look at the disk. Can wait for the database, so
    /// not for async workers.
    pub fn is_open(&self) -> bool {
        let state = lock(&self.state);
        state.stored.installed
            && !state.broken
            && !matches!(state.job, Some(Job::Install | Job::Uninstall))
            && !self.is_leaving()
    }

    /// To read them. They are changed with [`set_cookies`] and [`delete_cookies`].
    pub fn cookies(&self) -> &Cookies {
        &self.cookies
    }

    /// Waits until no job and no download runs any more, for the end of the server. Its programs
    /// have process groups of their own and would outlive the server. They end by themselves as soon
    /// as [`App::is_stopping`], and no others start.
    pub async fn finish(&self, limit: Duration) {
        let start = Instant::now();
        // Only tried: this is an async worker.
        let idle = || {
            try_lock(&self.state).is_some_and(|s| s.job.is_none() && s.reserved.is_empty())
                && try_lock(&self.turn).is_some()
                && self.queue.is_idle()
        };
        while !idle() && start.elapsed() < limit {
            self.queue.hurry();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn condition(&self, s: &State) -> ModuleState {
        match s.job {
            Some(Job::Install) => ModuleState::Installing,
            Some(Job::Uninstall) => ModuleState::Removing,
            _ if !s.stored.installed => ModuleState::NotInstalled,
            // With `state` held, so that nobody deletes the folder that this may create.
            _ if s.broken => ModuleState::Broken,
            _ => match self.toolbox(&s.stored) {
                // The tools are there, only that folder could not be made.
                Ok(_) | Err(ToolError::Io(_) | ToolError::DiskFull) => ModuleState::Ready,
                Err(_) => ModuleState::Broken,
            },
        }
    }

    fn view(&self, s: &State) -> ModuleStatus {
        let stored = &s.stored;
        let there = |tool, kept: &Option<Kept>| {
            kept.clone().filter(|k| self.tools.has(tool, &k.version.name))
        };
        let tools = self.tools.needed().into_iter().filter_map(|tool| {
            let t = stored.tools.get(&tool)?;
            let waiting = there(tool, &t.waiting);
            Some(ToolStatus {
                tool,
                active: t.active.clone(),
                previous: there(tool, &t.previous).map(|k| k.version),
                untested: waiting.as_ref().and_then(|k| k.untested.clone()),
                waiting: waiting.map(|k| k.version),
                update: t.latest.clone().filter(|latest| is_news(tool, &t.active, latest)),
            })
        });
        // After restoring a backup, the database may tell about cookies that are not there.
        let sites = if stored.installed { self.cookies.sites() } else { Vec::new() };
        let cookies = if sites.is_empty() {
            CookieStatus::default()
        } else {
            let StoredCookies { uploaded_at, youtube } = stored.cookies;
            CookieStatus { uploaded_at, sites, youtube }
        };
        ModuleStatus {
            state: self.condition(s),
            busy: s.job.is_some(),
            work: s.work.clone(),
            problem: s.problem.clone(),
            channel: stored.channel,
            tools: tools.collect(),
            checked_at: stored.checked_at,
            youtube: stored.youtube.clone(),
            untested: stored.untested.clone(),
            system_ffmpeg: self.tools.system_ffmpeg(),
            cookies,
            settings: stored.settings.clone(),
        }
    }

    fn stored(&self) -> Stored {
        lock(&self.state).stored.clone()
    }

    /// The versions in use.
    fn toolbox(&self, stored: &Stored) -> Result<Toolbox, ToolError> {
        self.tools.toolbox(&|tool| stored.tools.get(&tool).map(|t| t.active.name.clone()))
    }

    /// Changes what is remembered. Saving comes first: if it fails, nothing has changed.
    fn edit(
        &self,
        save: impl FnOnce(&Stored) -> Result<(), StoreError>,
        edit: impl FnOnce(&mut Stored),
    ) -> Result<(), StoreError> {
        let mut state = lock(&self.state);
        let mut new = state.stored.clone();
        edit(&mut new);
        save(&new)?;
        state.stored = new;
        Ok(())
    }

    /// Deletes the versions of a tool that are not remembered. Those that something still runs go
    /// the next time.
    fn keep_known(&self, tool: Tool) {
        let (known, reserved) = {
            let state = lock(&self.state);
            (state.stored.tools.get(&tool).cloned(), state.reserved.clone())
        };
        let used = reserved.iter().filter(|(t, _)| *t == tool).map(|(_, name)| name.as_str());
        let names: Vec<&str> = known
            .iter()
            .flat_map(StoredTool::versions)
            .map(|v| v.name.as_str())
            .chain(used)
            .collect();
        self.tools.keep(tool, &names);
    }

    /// Deletes everything on the disk.
    fn clear(&self) -> std::io::Result<()> {
        // Cookies are worth as much as a password: they go even if a tool cannot be deleted.
        let cookies = self.cookies.remove();
        cookies.and(self.tools.remove())?;
        match std::fs::remove_dir_all(&self.folder) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // Fails if there is something else in it, which is fine.
        let _ = std::fs::remove_dir(&self.modules);
        Ok(())
    }
}

/// `None` only while somebody else has it, not after a crash of whoever had it.
fn try_lock<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Why YouTube did not work, and why it was not even asked. At most one of them.
fn why(refused: Option<&ToolError>) -> (Option<String>, Option<String>) {
    match refused {
        None => (None, None),
        Some(e @ ToolError::Memory(_)) => (None, Some(e.to_string())),
        // Without what is the same every time.
        Some(ToolError::Test(why)) => (Some(why.clone()), None),
        Some(e) => (Some(e.to_string()), None),
    }
}

fn is_news(tool: Tool, active: &Version, latest: &Version) -> bool {
    // FFmpeg is built almost every day.
    let wait = if tool == Tool::Ffmpeg { 90 * DAY } else { 0 };
    latest.name != active.name && latest.published_at - active.published_at > wait
}

fn not_installed() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "module_not_installed", "the module is not installed")
}

fn busy() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "module_busy", "the module is busy")
}

fn announce(app: &App) {
    tell(app, &lock(&app.downloads.state));
}

/// Sends the status to the panel. It is sent with `state` held, so that the last one that arrives is
/// also the newest.
fn tell(app: &App, state: &State) {
    app.emit(Event::Module { module: Box::new(app.downloads.view(state)) });
}

fn remember(app: &App, edit: impl FnOnce(&mut Stored)) -> Result<(), StoreError> {
    app.downloads.edit(|new| app.store.set_setting(KEY, new), edit)
}

/// Changes something at once, without a thread. Not during a job, nor during the checks at the start
/// of the server.
fn change_now(app: &App, work: impl FnOnce(&Module) -> ApiResult<()>) -> ApiResult<()> {
    let module = &app.downloads;
    let turn = {
        let state = lock(&module.state);
        if state.job.is_some() {
            return Err(busy());
        }
        if !state.stored.installed {
            return Err(not_installed());
        }
        try_lock(&module.turn).ok_or_else(busy)?
    };
    let result = work(module);
    if result.is_ok() {
        lock(&module.state).no_new_problem();
    }
    drop(turn);
    announce(app);
    result
}

/// Returns to the version before. Touches the disk and the database, so not for async workers.
pub fn rollback(app: &App, tool: Tool) -> ApiResult<()> {
    use_kept(app, tool, |t| &mut t.previous)
}

/// Uses the version that is waiting. Touches the disk and the database, so not for async workers.
pub fn accept(app: &App, tool: Tool) -> ApiResult<()> {
    use_kept(app, tool, |t| &mut t.waiting)
}

fn use_kept(
    app: &App,
    tool: Tool,
    which: fn(&mut StoredTool) -> &mut Option<Kept>,
) -> ApiResult<()> {
    change_now(app, |module| {
        let take = |s: &mut Stored| s.tools.get_mut(&tool).and_then(|t| which(t).take());
        let to = take(&mut module.stored())
            .filter(|k| module.tools.has(tool, &k.version.name))
            .ok_or_else(ApiError::not_found)?;
        remember(app, |s| {
            take(s);
            s.switch(tool, to);
        })?;
        module.keep_known(tool);
        Ok(())
    })
}

/// Which versions of yt-dlp are offered from now on. The one in use stays. Touches the disk and the
/// database, so not for async workers.
pub fn set_channel(app: &App, channel: Channel) -> ApiResult<()> {
    change_now(app, |_| {
        remember(app, |s| {
            if s.channel != channel {
                // Nothing is known about this channel yet.
                (s.channel, s.checked_at) = (channel, None);
                s.tools.get_mut(&Tool::YtDlp).into_iter().for_each(|t| t.latest = None);
            }
        })?;
        Ok(())
    })
}

/// Changes how the queue works. Touches the database, so not for async workers.
pub fn set_settings(app: &Arc<App>, new: NewDownloadSettings) -> ApiResult<DownloadSettings> {
    new.check()?;
    if !lock(&app.downloads.state).stored.installed {
        return Err(not_installed());
    }
    remember(app, |s| {
        let settings = &mut s.settings;
        settings.parallel = new.parallel.unwrap_or(settings.parallel);
        settings.wait = new.wait.unwrap_or(settings.wait);
        settings.hourly = new.hourly.unwrap_or(settings.hourly);
        settings.other_sites = new.other_sites.unwrap_or(settings.other_sites);
    })?;
    announce(app);
    wake(app);
    Ok(app.downloads.settings())
}

/// Replaces the cookies with those of a file in Netscape format. Touches the disk and the database,
/// so not for async workers.
pub fn set_cookies(app: &App, text: &str) -> ApiResult<()> {
    change_now(app, |module| {
        module.cookies.save(text).map_err(|e| match e {
            CookieFailure::Io(e) => e.into(),
            CookieFailure::Invalid(e) => {
                let code = match e {
                    CookieError::TooLarge => "cookies_too_large",
                    CookieError::Format => "cookies_format",
                    CookieError::Empty => "cookies_empty",
                };
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, e.to_string())
            }
        })?;
        let new = StoredCookies { uploaded_at: Some(now()), youtube: CookieState::Untested };
        remember(app, |s| s.cookies = new).map_err(|e| {
            // Or the state of those before would be shown for them.
            let _ = module.cookies.remove();
            e.into()
        })
    })
}

/// Touches the disk and the database, so not for async workers.
pub fn delete_cookies(app: &App) -> ApiResult<()> {
    change_now(app, |module| {
        module.cookies.remove()?;
        remember(app, |s| s.cookies = StoredCookies::default())?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn version(name: &str, day: i64) -> Version {
        Version { name: name.into(), published_at: day * DAY }
    }

    #[test]
    fn only_news_that_matter_are_announced() {
        let v = version;
        let news = |tool, a: &Version, l: &Version| is_news(tool, a, l);
        assert!(news(Tool::YtDlp, &v("1", 0), &v("2", 1)));
        assert!(!news(Tool::YtDlp, &v("2", 1), &v("2", 1)));
        // Another channel can be older.
        assert!(!news(Tool::YtDlp, &v("2", 5), &v("1", 1)));
        assert!(!news(Tool::Ffmpeg, &v("a", 0), &v("b", 90)));
        assert!(news(Tool::Ffmpeg, &v("a", 0), &v("b", 91)));
    }

    #[test]
    fn what_cannot_be_saved_does_not_change() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Config::load(dir.path(), |_| None).unwrap()).unwrap();
        let module = &app.downloads;
        remember(&app, |s| s.youtube = Some("saved".into())).unwrap();
        let before = module.stored();
        let result = module.edit(|_| Err(StoreError::NotFound), |s| s.installed = true);
        assert!(result.is_err());
        assert_eq!(module.stored(), before);
        assert_eq!(app.store.setting::<Stored>(KEY).unwrap(), Some(before));
    }

    #[test]
    fn what_is_known_about_youtube_stays_with_its_version() {
        let mut s = Stored { youtube: Some("old".into()), ..Stored::default() };
        s.tools.insert(Tool::YtDlp, StoredTool::new(version("1", 0)));
        s.tools.insert(Tool::Ffmpeg, StoredTool::new(version("1", 0)));
        s.switch(Tool::YtDlp, Kept { version: version("2", 1), youtube: None, untested: None });
        assert_eq!(s.youtube, None);
        let t = &s.tools[&Tool::YtDlp];
        let before = t.previous.clone().unwrap();
        assert_eq!((&t.active.name[..], &before.version.name[..]), ("2", "1"));
        s.switch(Tool::YtDlp, before);
        assert_eq!(s.youtube.as_deref(), Some("old"));
        // It has no part in the test.
        s.switch(Tool::Ffmpeg, Kept { version: version("2", 1), youtube: None, untested: None });
        assert_eq!(s.youtube.as_deref(), Some("old"));
        // Another QuickJS could give another result, with every version of yt-dlp.
        s.tools.insert(Tool::Quickjs, StoredTool::new(version("1", 0)));
        s.tools.get_mut(&Tool::YtDlp).unwrap().previous.as_mut().unwrap().youtube =
            Some("other".into());
        s.switch(
            Tool::Quickjs,
            Kept { version: version("2", 1), youtube: Some("x".into()), untested: None },
        );
        assert_eq!(s.youtube, None);
        assert_eq!(s.tools[&Tool::YtDlp].previous.as_ref().unwrap().youtube, None);
        assert_eq!(s.tools[&Tool::Quickjs].previous.as_ref().unwrap().youtube, None);
    }

    #[test]
    fn a_refusal_of_a_waiting_version_stays_known() {
        let kept = |youtube: Option<&str>, untested: Option<&str>| Kept {
            version: version("2", 1),
            youtube: youtube.map(Into::into),
            untested: untested.map(Into::into),
        };
        let (refused, untested) = (kept(Some("old"), None), kept(None, Some("memory")));
        let mut t = StoredTool::new(version("1", 0));
        t.wait(untested.clone());
        assert_eq!(t.waiting.as_ref(), Some(&untested));
        for (new, then) in [
            (&refused, &refused),
            (&untested, &refused),
            // A new answer counts more than an old one.
            (&kept(Some("new"), None), &kept(Some("new"), None)),
        ] {
            t.wait(new.clone());
            assert_eq!(t.waiting.as_ref(), Some(then));
        }
        // It was in use before.
        (t.previous, t.waiting) = (Some(refused.clone()), None);
        t.wait(untested.clone());
        assert_eq!((t.previous.take(), t.waiting.as_ref()), (None, Some(&refused)));
        // It says nothing about another version.
        t.wait(Kept { version: version("3", 2), ..untested });
        assert_eq!(t.waiting.unwrap().youtube, None);
    }

    #[test]
    fn a_poisoned_lock_does_not_count_as_busy() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Config::load(dir.path(), |_| None).unwrap()).unwrap();
        for poison in [true, false] {
            let crash = catch_unwind(AssertUnwindSafe(|| {
                let _state = poison.then(|| lock(&app.downloads.state));
                let _turn = (!poison).then(|| lock(&app.downloads.turn));
                panic!("on purpose");
            }));
            assert!(crash.is_err());
        }
        let start = Instant::now();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(app.downloads.finish(Duration::from_secs(5)));
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
