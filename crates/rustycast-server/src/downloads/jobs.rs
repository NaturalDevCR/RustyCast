//! What takes a while and runs on a thread of its own: the jobs, and the checks at the start of the
//! server.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use rustycast_downloads::cookies::{self, CookieCopy, Site};
use rustycast_downloads::release::Release;
use rustycast_downloads::tools::{Tool, Toolbox};
use rustycast_downloads::{ToolError, check};
use rustycast_store::{StoreError, now};

use super::{
    CookieState, DAY, Job, Kept, Problem, State, Stored, StoredTool, Version, Work, announce, busy,
    not_installed, remember, tell, why,
};
use crate::app::{App, lock};
use crate::error::{ApiError, ApiResult};

/// Starts a job, whose progress arrives as events. Touches the disk and the database, so not for
/// async workers.
pub fn start(app: &Arc<App>, job: Job) -> ApiResult<()> {
    launch(app, job, false)
}

/// Once a day, looks for new versions. Nobody has asked for it, so a failure is only logged.
pub fn daily(app: &Arc<App>) {
    let due = {
        let state = lock(&app.downloads.state);
        let recent = state.stored.checked_at.is_some_and(|at| (0..DAY).contains(&(now() - at)));
        // Without tools there is no news of them, and an entry that could not be read stays as it
        // is until somebody decides.
        !state.stored.tools.is_empty() && state.job.is_none() && !recent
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
    super::queue::tell(app, true);
    let owner = app.clone();
    let thread = std::thread::Builder::new().name("rc-module".into());
    if let Err(e) = thread.spawn(move || run(&owner, job, quiet)) {
        lock(&module.state).job = None;
        announce(app);
        return Err(ApiError::internal(e));
    }
    Ok(())
}

fn run(app: &Arc<App>, job: Job, quiet: bool) {
    let module = &app.downloads;
    let result = {
        // The checks at the start of the server may still be running.
        let _turn = lock(&module.turn);
        catch_unwind(AssertUnwindSafe(|| perform(app, job)))
            .unwrap_or_else(|_| Err(ToolError::Test("internal error, see the server log".into())))
    };
    // After giving up the turn: whoever sees that the job is over may go on at once.
    let mut state = lock(&module.state);
    state.job = None;
    state.work = None;
    match result {
        Ok(()) => {
            tracing::info!(?job, versions = in_use(&state), "download module: done");
            if !quiet {
                state.no_new_problem();
            }
        }
        Err(e) => {
            tracing::warn!(?job, "download module: {e}");
            // Also if it was found out before a tool was there.
            state.not_executable |= matches!(e, ToolError::NotExecutable);
            if !quiet {
                state.problem = Some(e.into());
            }
        }
    }
    // Before anybody else gets the state, or a job that starts at once would hide this end.
    tell(app, &state);
    drop(state);
    super::queue::changed(app);
    super::watch::wake(app);
}

/// The versions in use, for the log.
fn in_use(state: &State) -> String {
    let tools = state.stored.tools.iter();
    let names: Vec<_> = tools.map(|(t, s)| format!("{} {}", t.name(), s.active.name)).collect();
    names.join(", ")
}

impl From<ToolError> for Problem {
    fn from(e: ToolError) -> Self {
        Self { code: e.code(), message: e.to_string() }
    }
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
            // Neither a version that does not work nor one that is too old stays. A new one that a
            // problem of the machine kept from being checked goes too: only the download is lost,
            // which is accepted.
            app.downloads.keep_known(tool);
            result
        }
        Job::Check => look_for_news(app),
        Job::Test => test_youtube(app),
        Job::TestCookies => test_cookies(app),
    }
}

/// Remembers whether the folder allows programs, from how one ended.
fn noticed<T>(app: &App, result: Result<T, ToolError>) -> Result<T, ToolError> {
    match &result {
        Ok(_) => lock(&app.downloads.state).not_executable = false,
        Err(ToolError::NotExecutable) => lock(&app.downloads.state).not_executable = true,
        Err(_) => {}
    }
    result
}

/// Whether a tool works at all. The FFmpeg of the system is somewhere else, but yt-dlp always comes
/// first.
fn check_tool(app: &App, tool: Tool, set: &Toolbox) -> Result<(), ToolError> {
    noticed(app, check::basic(tool, set, &|| app.is_stopping()))
}

/// Whether a check has found a tool that does not work.
fn damaged(result: &Result<(), ToolError>) -> bool {
    result.as_ref().is_err_and(ToolError::is_damage)
}

/// Whether to tell the panel about a block: every one would be too much, but not the last.
fn worth_telling(told: Option<Instant>, done: u64, total: u64) -> bool {
    done == total || told.is_none_or(|at| at.elapsed() >= Duration::from_millis(500))
}

fn fetch(app: &App, tool: Tool, release: &Release) -> Result<Version, ToolError> {
    let module = &app.downloads;
    let mut told: Option<Instant> = None;
    let result = module.tools.install(tool, release, &|| app.is_stopping(), &mut |done, total| {
        lock(&module.state).work = Some(Work { tool: Some(tool), done, total });
        if worth_telling(told, done, total) {
            told = Some(Instant::now());
            announce(app);
        }
    });
    lock(&module.state).work = None;
    announce(app);
    result.map(|()| release.into())
}

/// Why YouTube does not answer, or was not asked for lack of memory, if so. Fails if the server
/// stops, or if the machine has a problem that has nothing to do with YouTube.
fn try_youtube(app: &App, set: &Toolbox) -> Result<Option<ToolError>, ToolError> {
    let ask = |cookies: Option<&CookieCopy>| {
        noticed(app, check::youtube(set, cookies, &|| app.is_stopping()))
    };
    // Without cookies first: old ones can make a good version look bad, and the account is only
    // used when it is needed.
    let mut result = ask(None);
    if let Err(ToolError::Test(_)) = result {
        // Only a copy, which goes away here: what yt-dlp writes into it is not kept.
        match app.downloads.cookies.copy_for(Site::Youtube, &set.home) {
            Ok(None) => {}
            Ok(Some(copy)) => result = ask(Some(&copy)),
            Err(e) => tracing::warn!("cannot read the cookies: {e}"),
        }
    }
    match result {
        Ok(()) => Ok(None),
        Err(e @ (ToolError::Cancelled | ToolError::NotExecutable | ToolError::Io(_))) => Err(e),
        Err(e) => {
            // Never with the text of a cookie: see `check::failed_with_cookies`.
            match e {
                ToolError::Memory(_) => tracing::warn!("YouTube could not be tested: {e}"),
                _ => tracing::warn!("YouTube did not work: {e}"),
            }
            Ok(Some(e))
        }
    }
}

/// The answer is no failure of the job, whatever it is.
fn test_youtube(app: &App) -> Result<(), ToolError> {
    let module = &app.downloads;
    let set = module.toolbox(&module.stored())?;
    // Or a tool that does not work would look like an answer.
    for tool in [Tool::YtDlp, Tool::Quickjs] {
        let result = check_tool(app, tool, &set);
        if damaged(&result) {
            lock(&module.state).broken = true;
        }
        result?;
    }
    let refused = try_youtube(app, &set)?;
    remember(app, |s| s.tested(refused.as_ref())).map_err(not_saved)?;
    match refused {
        // What is remembered says nothing of it if YouTube refused before.
        Some(e @ ToolError::Memory(_)) if module.stored().untested.is_none() => Err(e),
        _ => Ok(()),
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
    let cancelled = || app.is_stopping();
    // Downloaded by this job, so nothing is lost if they are deleted.
    let mut brought = BTreeSet::new();
    // First all that is missing, because each check needs all tools.
    let mut missing = Vec::new();
    for &tool in needed.iter().filter(|tool| !versions.contains_key(tool)) {
        missing.push((tool, tools.latest(tool, channel, &cancelled)?));
    }
    tools.prepare(&missing, &cancelled)?;
    for (tool, release) in missing {
        if !tools.has(tool, &release.version) {
            brought.insert(tool);
        }
        versions.insert(tool, fetch(app, tool, &release)?);
    }
    for tool in Tool::ALL {
        let mut result = check_tool(app, tool, &toolbox(&versions)?);
        let found_damaged = damaged(&result) && !brought.contains(&tool);
        if found_damaged {
            // If the repair fails, the damaged tool must not be handed out. That goes for the
            // FFmpeg of the system too, which cannot be replaced here.
            lock(&module.state).broken = true;
        }
        if found_damaged && needed.contains(&tool) {
            // Asked first: without an answer, nothing is deleted.
            let release = tools.latest(tool, channel, &cancelled)?;
            // Twice if this release is there already and is damaged too.
            while damaged(&result) && !brought.contains(&tool) {
                if versions[&tool].name == release.version {
                    // It is in the way, but it stays if nothing can take its place.
                    tools.room_for(tool, &release, &cancelled)?;
                    tools.delete(tool, &release.version)?;
                }
                if !tools.has(tool, &release.version) {
                    brought.insert(tool);
                }
                versions.insert(tool, fetch(app, tool, &release)?);
                result = check_tool(app, tool, &toolbox(&versions)?);
            }
        }
        if damaged(&result)
            && brought.contains(&tool)
            // Or the next attempt would take it for complete.
            && let Err(e) = tools.delete(tool, &versions[&tool].name)
        {
            tracing::warn!("a version that does not work was not deleted: {e}");
        }
        result?;
    }
    // Not a reason to refuse. If the server stops, what works is kept all the same.
    let youtube = try_youtube(app, &toolbox(&versions)?);
    if let Err(e) = &youtube {
        tracing::warn!("YouTube was not tested: {e}");
    }
    remember(app, |s| {
        if !s.installed || s.tools.is_empty() {
            (s.installed, s.checked_at) = (true, Some(now()));
        }
        for (tool, version) in versions {
            let same = s.tools.get(&tool).is_some_and(|t| t.active.name == version.name);
            if same && !brought.contains(&tool) {
                continue;
            }
            match tool {
                Tool::YtDlp => s.tested(None),
                Tool::Quickjs => s.forget_youtube(),
                Tool::Ffmpeg => {}
            }
            match s.tools.entry(tool) {
                Entry::Vacant(entry) => {
                    entry.insert(StoredTool::new(version));
                }
                // The one that was in use is not worth returning to.
                Entry::Occupied(mut entry) => {
                    let t = entry.get_mut();
                    t.drop_kept(&version.name);
                    t.latest = Some(version.clone());
                    t.active = version;
                }
            }
        }
        if let Ok(refused) = youtube {
            s.tested(refused.as_ref());
        }
    })
    .map_err(not_saved)?;
    lock(&module.state).broken = false;
    needed.into_iter().for_each(|tool| module.keep_known(tool));
    Ok(())
}

/// Leaves versions on the disk that are not remembered.
fn update(app: &App, tool: Tool) -> Result<(), ToolError> {
    let module = &app.downloads;
    let mut stored = module.stored();
    // If another tool is missing, the new version could not be tested.
    module.toolbox(&stored)?;
    let release = module.tools.latest(tool, stored.channel, &|| app.is_stopping())?;
    let new = Version::from(&release);
    let known = |s: &mut Stored, edit: &dyn Fn(&mut StoredTool)| {
        s.tools.get_mut(&tool).into_iter().for_each(edit);
    };
    remember(app, |s| known(s, &|t| t.latest = Some(new.clone()))).map_err(not_saved)?;
    if stored.tools.get(&tool).is_none_or(|t| t.active.name == new.name) {
        return Ok(());
    }
    module.tools.prepare(&[(tool, release.clone())], &|| app.is_stopping())?;
    fetch(app, tool, &release)?;
    known(&mut stored, &|t| t.active = new.clone());
    let set = module.toolbox(&stored)?;
    let result = check_tool(app, tool, &set);
    if damaged(&result) {
        // So that it is deleted, and the next attempt downloads it again.
        remember(app, |s| known(s, &|t| t.drop_kept(&new.name))).map_err(not_saved)?;
    }
    result?;
    let refused = if tool == Tool::Ffmpeg { None } else { try_youtube(app, &set)? };
    let Some(e) = refused else {
        return remember(app, |s| {
            known(s, &|t| t.waiting = None);
            s.switch(tool, Kept { version: new, youtube: None, untested: None });
        })
        .map_err(not_saved);
    };
    // Without a test, the one in use stays too: that one is known to work. The new one waits, so
    // that another attempt needs no download, and an administrator can decide.
    let (youtube, untested) = why(Some(&e));
    let waiting = Kept { version: new, youtube, untested };
    remember(app, |s| known(s, &|t| t.wait(waiting.clone()))).map_err(not_saved)?;
    Err(e)
}

fn look_for_news(app: &App) -> Result<(), ToolError> {
    let module = &app.downloads;
    let channel = module.stored().channel;
    let mut result = Ok(());
    let mut found = Vec::new();
    for tool in module.tools.needed() {
        match module.tools.latest(tool, channel, &|| app.is_stopping()) {
            Ok(release) => found.push((tool, Version::from(&release))),
            Err(ToolError::Cancelled) => return Err(ToolError::Cancelled),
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
    let result = noticed(app, check::youtube_login(&set, &copy, &|| app.is_stopping()));
    // An error says nothing about the cookies.
    let accepted = result?;
    // Only after a run that ended well. The old ones may still work if this fails.
    if accepted && let Err(e) = copy.keep() {
        tracing::warn!("renewed cookies were not saved: {e}");
    }
    let youtube = if accepted { CookieState::Accepted } else { CookieState::Rejected };
    remember(app, |s| s.cookies.youtube = youtube).map_err(not_saved)
}

/// How long what uses the tools has to end when the module is removed.
const END: Duration = Duration::from_secs(30);

/// The database comes last: until everything is gone, this can be tried again.
fn uninstall(app: &App) -> Result<(), ToolError> {
    /// Whatever happens, downloads are possible again afterwards.
    struct Leaving<'a>(&'a App);
    impl Drop for Leaving<'_> {
        fn drop(&mut self) {
            self.0.downloads.leaving.store(false, Ordering::Release);
        }
    }
    let module = &app.downloads;
    let _leaving = Leaving(app);
    module.leaving.store(true, Ordering::Release);
    let start = Instant::now();
    let wait = |over: &dyn Fn() -> bool| {
        while !over() {
            if start.elapsed() > END {
                return Err(ToolError::Io(std::io::Error::other("a download does not end")));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    };
    // It could still put songs into the queue.
    wait(&|| super::watch::is_idle(app))?;
    super::queue::cancel_all(app).map_err(not_saved)?;
    wait(&|| lock(&module.state).reserved.is_empty())?;
    // Whatever cannot be deleted, the cookies go first.
    module.cookies.remove()?;
    super::song::tidy(app)?;
    module.clear()?;
    remember(app, |s| *s = Stored::default()).map_err(not_saved)?;
    let mut state = lock(&app.downloads.state);
    (state.broken, state.not_executable) = (false, false);
    Ok(())
}

fn not_saved(e: StoreError) -> ToolError {
    ToolError::Io(std::io::Error::other(e))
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
        {
            let _turn = lock(&app.downloads.turn);
            put_in_order(&app);
        }
        super::queue::changed(&app);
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
    if let Err(e) = super::song::tidy(app) {
        tracing::warn!("interrupted downloads were not deleted: {e}");
    }
    module.tools.tidy();
    cookies::tidy(&module.tools.home());
    // An update was interrupted before its version was remembered.
    stored.tools.keys().for_each(|tool| module.keep_known(*tool));
    let set = match module.toolbox(&stored) {
        Ok(set) => set,
        Err(e) => {
            tracing::warn!("the download module was not checked: {e}");
            // Something is missing, for example after restoring a backup on another machine.
            lock(&module.state).broken |= !matches!(e, ToolError::Io(_) | ToolError::DiskFull);
            return announce(app);
        }
    };
    for tool in Tool::ALL {
        match check_tool(app, tool, &set) {
            Ok(()) => {}
            Err(ToolError::Cancelled) => return,
            Err(e) if e.is_damage() => {
                tracing::warn!("{} has to be repaired: {e}", tool.name());
                lock(&module.state).broken = true;
                announce(app);
            }
            // The same for every tool. Nothing can be done with the module until it is solved.
            Err(e @ ToolError::NotExecutable) => {
                tracing::warn!("the tools could not be checked: {e}");
                lock(&module.state).no_new_problem();
                return announce(app);
            }
            // The machine has a problem, which says nothing about the tool.
            Err(e) => tracing::warn!("{} could not be checked: {e}", tool.name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_download_is_always_told() {
        let just_now = Some(Instant::now());
        assert!(worth_telling(None, 1, 10));
        assert!(!worth_telling(just_now, 5, 10));
        assert!(worth_telling(just_now, 10, 10));
    }
}
