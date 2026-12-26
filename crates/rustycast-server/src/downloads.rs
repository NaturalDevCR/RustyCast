//! The optional module that downloads music: what is installed, and the jobs that change it. Until
//! an administrator installs it, it has no folder, uses no network and runs no thread.
//!
//! Locks are taken in this order:
//!
//! 1. `turn`, by whoever changes the files, for as long as that takes. While `state` is held it is
//!    only tried, never waited for.
//! 2. `state`, for moments. Never while a program runs or something is downloaded, and never around
//!    `keep`, `remove` or `tidy` of [`Tools`], which wait for installations.
//! 3. The locks inside the store and the channel of events.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rustycast_downloads::cookies::{self, CookieError, CookieFailure, Cookies, Site, SiteCookies};
use rustycast_downloads::release::Release;
use rustycast_downloads::tools::{Channel, Tool, Toolbox, Tools};
use rustycast_downloads::{ToolError, check};
use rustycast_store::{Store, StoreError, now};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::{App, Event, lock};
use crate::config::Config;
use crate::error::{ApiError, ApiResult};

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
    cookies: StoredCookies,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StoredTool {
    active: Version,
    previous: Option<Kept>,
    /// Installed, but YouTube did not work with it.
    waiting: Option<Kept>,
    latest: Option<Version>,
}

/// A version that is there but not in use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    version: Version,
    /// Why YouTube did not answer at its last test.
    youtube: Option<String>,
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
    /// FFmpeg belongs to the system and is not updated here.
    pub system_ffmpeg: bool,
    pub cookies: CookieStatus,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ToolStatus {
    pub tool: Tool,
    pub active: Version,
    pub previous: Option<Version>,
    /// Installed, but not in use because YouTube did not work with it.
    pub waiting: Option<Version>,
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
    TestCookies,
}

#[derive(Default)]
struct State {
    stored: Stored,
    job: Option<Job>,
    work: Option<Work>,
    problem: Option<Problem>,
    /// A tool is there but did not work when the server started.
    broken: bool,
}

/// See the top of this file for the order of the locks.
pub struct Module {
    modules: PathBuf,
    folder: PathBuf,
    tools: Tools,
    cookies: Cookies,
    turn: Mutex<()>,
    state: Mutex<State>,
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
        // YouTube is not tested with another FFmpeg.
        let youtube = match tool {
            Tool::Ffmpeg => None,
            _ => std::mem::replace(&mut self.youtube, to.youtube),
        };
        t.previous = Some(Kept { version, youtube });
    }
}

impl Module {
    pub fn new(config: &Config, store: &Store) -> Result<Self, StoreError> {
        let modules = config.modules_dir();
        let folder = modules.join("downloader");
        let unpacker = config.unpacker.clone();
        let stored = store.setting(KEY)?.unwrap_or_default();
        Ok(Self {
            tools: Tools::new(folder.join("tools"), config.releases.clone(), None, unpacker),
            cookies: Cookies::new(folder.join("cookies.txt")),
            modules,
            folder,
            turn: Mutex::default(),
            state: Mutex::new(State { stored, ..State::default() }),
        })
    }

    /// Looks on the disk whether the tools and the cookies are there, so not for async workers.
    pub fn status(&self) -> ModuleStatus {
        self.view(&lock(&self.state))
    }

    /// The tools, if they can be used. Touches the disk like [`status`](Self::status).
    pub fn ready(&self) -> ApiResult<Toolbox> {
        let state = lock(&self.state);
        if self.condition(&state) != ModuleState::Ready {
            return Err(not_installed());
        }
        self.toolbox(&state.stored).map_err(|_| not_installed())
    }

    /// To read them. They are changed with [`set_cookies`] and [`delete_cookies`].
    pub fn cookies(&self) -> &Cookies {
        &self.cookies
    }

    /// Waits until no job runs any more, for the end of the server. Its programs have process
    /// groups of their own and would outlive the server. They end by themselves as soon as
    /// [`App::is_stopping`], and no others start.
    pub async fn finish(&self, limit: Duration) {
        let start = Instant::now();
        // Only tried: this is an async worker.
        let idle =
            || self.state.try_lock().is_ok_and(|s| s.job.is_none()) && self.turn.try_lock().is_ok();
        while !idle() && start.elapsed() < limit {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn condition(&self, s: &State) -> ModuleState {
        match s.job {
            Some(Job::Install) => ModuleState::Installing,
            Some(Job::Uninstall) => ModuleState::Removing,
            _ if !s.stored.installed => ModuleState::NotInstalled,
            // With `state` held, so that nobody deletes the folder that this may create.
            _ if s.broken || self.toolbox(&s.stored).is_err() => ModuleState::Broken,
            _ => ModuleState::Ready,
        }
    }

    fn view(&self, s: &State) -> ModuleStatus {
        let stored = &s.stored;
        let there = |tool, kept: &Option<Kept>| {
            let version = kept.as_ref().map(|k| k.version.clone());
            version.filter(|v| self.tools.has(tool, &v.name))
        };
        let tools = self.tools.needed().into_iter().filter_map(|tool| {
            let t = stored.tools.get(&tool)?;
            Some(ToolStatus {
                tool,
                active: t.active.clone(),
                previous: there(tool, &t.previous),
                waiting: there(tool, &t.waiting),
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
            system_ffmpeg: self.tools.system_ffmpeg(),
            cookies,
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

    /// Deletes the versions of a tool that are not remembered, and `except`.
    fn keep_known(&self, tool: Tool, except: Option<&str>) {
        let known = lock(&self.state).stored.tools.get(&tool).cloned();
        let names = known.iter().flat_map(StoredTool::versions).map(|v| v.name.as_str());
        let names: Vec<&str> = names.filter(|n| Some(*n) != except).collect();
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

/// Sends the status to the panel. It is sent with `state` held, so that the last one that arrives is
/// also the newest.
fn announce(app: &App) {
    let state = lock(&app.downloads.state);
    app.emit(Event::Module { module: Box::new(app.downloads.view(&state)) });
}

fn remember(app: &App, edit: impl FnOnce(&mut Stored)) -> Result<(), StoreError> {
    app.downloads.edit(|new| app.store.set_setting(KEY, new), edit)
}

fn not_saved(e: StoreError) -> ToolError {
    ToolError::Io(std::io::Error::other(e))
}

/// Starts a job, whose progress arrives as events.
pub fn start(app: &Arc<App>, job: Job) -> ApiResult<()> {
    launch(app, job, false)
}

/// Once a day, looks for new versions. Nobody has asked for it, so a failure is only logged.
pub fn daily(app: &Arc<App>) {
    let due = {
        let state = lock(&app.downloads.state);
        let recent = state.stored.checked_at.is_some_and(|at| (0..DAY).contains(&(now() - at)));
        state.stored.installed && state.job.is_none() && !recent
    };
    // It fails if an administrator was faster, and then it is tried again later.
    if due {
        let _ = launch(app, Job::Check, true);
    }
}

/// `quiet`: the panel shows no new problem, and goes on showing an old one.
fn launch(app: &Arc<App>, job: Job, quiet: bool) -> ApiResult<()> {
    let module = &app.downloads;
    {
        let mut state = lock(&module.state);
        if state.job.is_some() {
            return Err(busy());
        }
        if job != Job::Install && !state.stored.installed {
            return Err(not_installed());
        }
        if let Job::Update(tool) = job
            && !(state.stored.tools.contains_key(&tool) && module.tools.needed().contains(&tool))
        {
            return Err(ApiError::not_found());
        }
        state.job = Some(job);
        state.work = None;
        if !quiet {
            state.problem = None;
        }
    }
    announce(app);
    let owner = app.clone();
    let thread = std::thread::Builder::new().name("rc-module".into());
    if let Err(e) = thread.spawn(move || run(&owner, job, quiet)) {
        lock(&module.state).job = None;
        announce(app);
        return Err(ApiError::internal(e));
    }
    Ok(())
}

fn run(app: &App, job: Job, quiet: bool) {
    let module = &app.downloads;
    let result = {
        // The checks at the start of the server may still be running.
        let _turn = lock(&module.turn);
        catch_unwind(AssertUnwindSafe(|| perform(app, job)))
            .unwrap_or_else(|_| Err(ToolError::Test("internal error, see the server log".into())))
    };
    // After giving up the turn: whoever sees that the job is over may go on at once.
    {
        let mut state = lock(&module.state);
        state.job = None;
        state.work = None;
        if let Err(e) = result {
            tracing::warn!(?job, "download module: {e}");
            if !quiet {
                state.problem = Some(Problem { code: e.code(), message: e.to_string() });
            }
        }
    }
    announce(app);
}

fn perform(app: &App, job: Job) -> Result<(), ToolError> {
    if app.is_stopping() {
        return Err(ToolError::Cancelled);
    }
    match job {
        Job::Install => install(app),
        Job::Uninstall => uninstall(app),
        Job::Update(tool) => {
            let result = update(app, tool);
            // Neither a version that does not work nor one that is too old stays.
            app.downloads.keep_known(tool, None);
            result
        }
        Job::Check => look_for_news(app),
        Job::TestCookies => test_cookies(app),
    }
}

/// Whether a tool has failed its check, and not just been stopped.
fn failed(result: &Result<(), ToolError>) -> bool {
    matches!(result, Err(e) if !matches!(e, ToolError::Cancelled))
}

fn fetch(app: &App, tool: Tool, release: &Release) -> Result<Version, ToolError> {
    let module = &app.downloads;
    let mut told: Option<Instant> = None;
    let result = module.tools.install(tool, release, &|| app.is_stopping(), &mut |done, total| {
        lock(&module.state).work = Some(Work { tool: Some(tool), done, total });
        // Every block would be too much for the panel.
        if told.is_none_or(|at| at.elapsed() >= Duration::from_millis(500)) {
            told = Some(Instant::now());
            announce(app);
        }
    });
    lock(&module.state).work = None;
    announce(app);
    result.map(|()| release.into())
}

/// Why YouTube does not answer, if so. Fails only if the server stops.
fn try_youtube(app: &App, set: &Toolbox) -> Result<Option<ToolError>, ToolError> {
    match check::youtube(set, &|| app.is_stopping()) {
        Ok(()) => Ok(None),
        Err(ToolError::Cancelled) => Err(ToolError::Cancelled),
        Err(e) => Ok(Some(e)),
    }
}

fn install(app: &App) -> Result<(), ToolError> {
    let module = &app.downloads;
    let first = !module.stored().installed;
    if first {
        // What could not be deleted earlier is not to be trusted.
        let _ = module.clear();
    }
    let result = install_tools(app);
    // After a failed repair, what is there stays: it may be better than nothing.
    if first
        && result.is_err()
        && let Err(e) = module.clear()
    {
        tracing::warn!("a failed installation was not deleted: {e}");
    }
    result
}

/// Gets the tools that are missing or do not work. What works stays as it is: updating is a
/// decision of its own.
fn install_tools(app: &App) -> Result<(), ToolError> {
    let module = &app.downloads;
    let tools = &module.tools;
    let Stored { channel, tools: known, .. } = module.stored();
    let needed = tools.needed();
    let mut versions: BTreeMap<Tool, Version> = known
        .into_iter()
        .map(|(tool, t)| (tool, t.active))
        .filter(|(tool, active)| tools.has(*tool, &active.name))
        .collect();
    let toolbox = |versions: &BTreeMap<Tool, Version>| {
        tools.toolbox(&|tool| versions.get(&tool).map(|v| v.name.clone()))
    };
    let mut new = BTreeSet::new();
    // First all that is missing, because each check needs all tools.
    for &tool in &needed {
        if let Entry::Vacant(entry) = versions.entry(tool) {
            entry.insert(fetch(app, tool, &tools.latest(tool, channel)?)?);
            new.insert(tool);
        }
    }
    for tool in Tool::ALL {
        let mut result = check::basic(tool, &toolbox(&versions)?, &|| app.is_stopping());
        if failed(&result) && needed.contains(&tool) && !new.contains(&tool) {
            // Asked first: without an answer, nothing is deleted.
            let release = tools.latest(tool, channel)?;
            module.keep_known(tool, Some(&versions[&tool].name));
            versions.insert(tool, fetch(app, tool, &release)?);
            new.insert(tool);
            result = check::basic(tool, &toolbox(&versions)?, &|| app.is_stopping());
        }
        if failed(&result) && new.contains(&tool) {
            // Or the next attempt would take it for complete.
            module.keep_known(tool, Some(&versions[&tool].name));
        }
        result?;
    }
    // Not a reason to refuse. If the server stops, what works is kept all the same.
    let youtube = try_youtube(app, &toolbox(&versions)?);
    remember(app, |s| {
        if !s.installed {
            (s.installed, s.checked_at) = (true, Some(now()));
        }
        if let Ok(refused) = youtube {
            s.youtube = refused.as_ref().map(reason);
        }
        for (tool, version) in versions.into_iter().filter(|(tool, _)| new.contains(tool)) {
            match s.tools.entry(tool) {
                Entry::Vacant(entry) => {
                    entry.insert(StoredTool::new(version));
                }
                // The one that was in use is not worth returning to.
                Entry::Occupied(mut entry) => {
                    let t = entry.get_mut();
                    for kept in [&mut t.previous, &mut t.waiting] {
                        kept.take_if(|k| k.version.name == version.name);
                    }
                    t.latest = Some(version.clone());
                    t.active = version;
                }
            }
        }
    })
    .map_err(not_saved)?;
    lock(&module.state).broken = false;
    needed.into_iter().for_each(|tool| module.keep_known(tool, None));
    Ok(())
}

/// The explanation without what is the same every time.
fn reason(e: &ToolError) -> String {
    match e {
        ToolError::Test(why) => why.clone(),
        e => e.to_string(),
    }
}

/// Leaves versions on the disk that are not remembered.
fn update(app: &App, tool: Tool) -> Result<(), ToolError> {
    let module = &app.downloads;
    let mut stored = module.stored();
    // If another tool is missing, the new version could not be tested.
    module.toolbox(&stored)?;
    let release = module.tools.latest(tool, stored.channel)?;
    let new = Version::from(&release);
    let known = |s: &mut Stored, edit: &dyn Fn(&mut StoredTool)| {
        s.tools.get_mut(&tool).into_iter().for_each(edit);
    };
    remember(app, |s| known(s, &|t| t.latest = Some(new.clone()))).map_err(not_saved)?;
    if stored.tools.get(&tool).is_none_or(|t| t.active.name == new.name) {
        return Ok(());
    }
    fetch(app, tool, &release)?;
    known(&mut stored, &|t| t.active = new.clone());
    let set = module.toolbox(&stored)?;
    let result = check::basic(tool, &set, &|| app.is_stopping());
    if failed(&result) {
        let waited = |t: &mut StoredTool| {
            t.waiting.take_if(|k| k.version.name == new.name);
        };
        remember(app, |s| known(s, &waited)).map_err(not_saved)?;
    }
    result?;
    let refused = if tool == Tool::Ffmpeg { None } else { try_youtube(app, &set)? };
    let Some(e) = refused else {
        return remember(app, |s| {
            known(s, &|t| t.waiting = None);
            s.switch(tool, Kept { version: new, youtube: None });
        })
        .map_err(not_saved);
    };
    let waiting = Kept { version: new.clone(), youtube: Some(reason(&e)) };
    remember(app, |s| {
        known(s, &|t| {
            // It can be the one before, after returning to an older one.
            t.previous.take_if(|k| k.version.name == new.name);
            t.waiting = Some(waiting.clone());
        });
    })
    .map_err(not_saved)?;
    Err(e)
}

fn look_for_news(app: &App) -> Result<(), ToolError> {
    let module = &app.downloads;
    let channel = module.stored().channel;
    let mut result = Ok(());
    let mut found = Vec::new();
    for tool in module.tools.needed() {
        if app.is_stopping() {
            return Err(ToolError::Cancelled);
        }
        match module.tools.latest(tool, channel) {
            Ok(release) => found.push((tool, Version::from(&release))),
            // The others may answer.
            Err(e) => result = result.and(Err(e)),
        }
    }
    remember(app, |s| {
        for (tool, version) in found {
            if let Some(t) = s.tools.get_mut(&tool) {
                t.latest = Some(version);
            }
        }
        if result.is_ok() {
            s.checked_at = Some(now());
        }
    })
    .map_err(not_saved)?;
    result
}

fn test_cookies(app: &App) -> Result<(), ToolError> {
    let module = &app.downloads;
    let set = module.toolbox(&module.stored())?;
    let copy = module.cookies.copy_for(Site::Youtube, &set.home)?;
    let copy = copy.ok_or_else(|| ToolError::Test("there are no cookies of YouTube".into()))?;
    let result = check::youtube_login(&set, &copy, &|| app.is_stopping());
    let youtube = match &result {
        Ok(()) => CookieState::Accepted,
        Err(ToolError::Test(_)) => CookieState::Rejected,
        // Says nothing about the cookies.
        Err(_) => return result,
    };
    // Only after a run that ended well. The old ones may still work if this fails.
    if result.is_ok()
        && let Err(e) = copy.keep()
    {
        tracing::warn!("renewed cookies were not saved: {e}");
    }
    remember(app, |s| s.cookies.youtube = youtube).map_err(not_saved)?;
    result
}

/// The database comes last: until everything is gone, this can be tried again.
fn uninstall(app: &App) -> Result<(), ToolError> {
    app.downloads.clear()?;
    remember(app, |s| *s = Stored::default()).map_err(not_saved)?;
    lock(&app.downloads.state).broken = false;
    Ok(())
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
        match module.turn.try_lock() {
            Ok(turn) => turn,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(busy()),
        }
    };
    let result = work(module);
    drop(turn);
    announce(app);
    result
}

/// Returns to the version before.
pub fn rollback(app: &App, tool: Tool) -> ApiResult<()> {
    use_kept(app, tool, |t| &mut t.previous)
}

/// Uses a version although YouTube did not work with it.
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
        module.keep_known(tool, None);
        Ok(())
    })
}

/// Which versions of yt-dlp are offered from now on. The one in use stays.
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

/// Replaces the cookies with those of a file in Netscape format.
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

pub fn delete_cookies(app: &App) -> ApiResult<()> {
    change_now(app, |module| {
        module.cookies.remove()?;
        remember(app, |s| s.cookies = StoredCookies::default())?;
        Ok(())
    })
}

/// Puts in order what an interruption left, and finds out whether the tools work, in the background.
/// For the start of the server.
pub fn recover(app: &Arc<App>) {
    let module = &app.downloads;
    let installed = lock(&module.state).stored.installed;
    if !installed && module.folder.symlink_metadata().is_err() {
        return;
    }
    let app = app.clone();
    let thread = std::thread::Builder::new().name("rc-module".into());
    let started = thread.spawn(move || {
        // Jobs wait for this one, or have been faster: what is there is read only now.
        let _turn = lock(&app.downloads.turn);
        put_in_order(&app);
    });
    if let Err(e) = started {
        tracing::error!("the download module was not checked: {e}");
    }
}

fn put_in_order(app: &App) {
    let module = &app.downloads;
    let stored = module.stored();
    if !stored.installed {
        // The first installation was interrupted, or a backup from before it was restored.
        tracing::info!("deleting what is left of the download module, which is not installed");
        if let Err(e) = module.clear() {
            tracing::warn!("an interrupted installation was not deleted: {e}");
        }
        return;
    }
    module.tools.tidy();
    cookies::tidy(&module.tools.home());
    // An update was interrupted before its version was remembered.
    stored.tools.keys().for_each(|tool| module.keep_known(*tool, None));
    let result = module.toolbox(&stored).and_then(|set| {
        Tool::ALL.into_iter().try_for_each(|tool| check::basic(tool, &set, &|| app.is_stopping()))
    });
    if failed(&result) {
        if let Err(e) = result {
            tracing::warn!("the download module has to be repaired: {e}");
        }
        lock(&module.state).broken = true;
        announce(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        s.switch(Tool::YtDlp, Kept { version: version("2", 1), youtube: None });
        assert_eq!(s.youtube, None);
        let t = &s.tools[&Tool::YtDlp];
        let before = t.previous.clone().unwrap();
        assert_eq!((&t.active.name[..], &before.version.name[..]), ("2", "1"));
        s.switch(Tool::YtDlp, before);
        assert_eq!(s.youtube.as_deref(), Some("old"));
        s.switch(Tool::Ffmpeg, Kept { version: version("2", 1), youtube: None });
        assert_eq!(s.youtube.as_deref(), Some("old"));
    }
}
