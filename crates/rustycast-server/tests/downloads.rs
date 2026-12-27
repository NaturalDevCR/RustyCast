//! The state of the download module and its jobs, with fake releases. FFmpeg comes from the system.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustycast_downloads::ToolError;
use rustycast_downloads::fake::{Fake, QUICKJS_KILLED, set_memory};
use rustycast_downloads::tools::{Channel, Tool};
use rustycast_server::app::{App, Event};
use rustycast_server::config::Config;
use rustycast_server::downloads::{
    self, CookieState, Job, ModuleState, ModuleStatus, ToolStatus, accept, daily, delete_cookies,
    recover, rollback, set_channel, set_cookies, start,
};
use rustycast_server::error::ApiResult;
use rustycast_server::{backup, http};
use tokio::sync::broadcast::error::TryRecvError;

const COOKIES: &str = ".youtube.com\tTRUE\t/\tTRUE\t4000000000\tLOGIN_INFO\ttop-secret\n";
const OLD: &str = "2026.12.12";
const NEW: &str = "2026.12.20";

/// Waits for a file `go` in the home of the tools, after it has written its process number to
/// `pid`, and with another program in its group.
const HOLD: &str =
    "sleep 60 >/dev/null 2>&1 & echo $$ > pid; while [ ! -e go ]; do sleep 0.1; done";

struct Server {
    app: Arc<App>,
    fake: Fake,
    dir: tempfile::TempDir,
}

fn open(dir: &Path, fake: &Fake) -> Arc<App> {
    open_at(dir, fake.url())
}

fn open_at(dir: &Path, url: String) -> Arc<App> {
    let env = |name: &str| (name == "RUSTYCAST_RELEASES_URL").then(|| url.clone());
    let mut config = Config::load(dir, env).unwrap();
    // Not that of this computer. See `Server::memory`.
    config.memory = set_memory(&dir.join("machine"), 1000);
    App::new(config).unwrap()
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn code<T>(result: ApiResult<T>) -> (u16, &'static str) {
    let e = result.err().expect("it was accepted");
    (e.status.as_u16(), e.code)
}

fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries.map(|e| e.file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

impl Server {
    fn new() -> Self {
        let (fake, dir) = (Fake::start("127.0.0.1:0"), tempfile::tempdir().unwrap());
        Self { app: open(dir.path(), &fake), fake, dir }
    }

    fn installed() -> Self {
        let s = Self::new();
        let status = s.run(Job::Install);
        assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
        s
    }

    /// The same data after a restart.
    fn restart(self) -> Self {
        let Self { app, fake, dir } = self;
        drop(app);
        Self { app: open(dir.path(), &fake), fake, dir }
    }

    fn status(&self) -> ModuleStatus {
        self.app.downloads.status()
    }

    fn problem(&self) -> Option<&'static str> {
        self.status().problem.map(|p| p.code)
    }

    fn idle(&self) -> ModuleStatus {
        wait("the job", || !self.status().busy);
        self.status()
    }

    fn run(&self, job: Job) -> ModuleStatus {
        start(&self.app, job).unwrap();
        self.idle()
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("modules/downloader")
    }

    /// From now on, this many megabytes are left.
    fn memory(&self, left: u64) {
        set_memory(&self.dir.path().join("machine"), left);
    }

    fn versions(&self) -> Vec<String> {
        names(&self.folder().join("tools/yt_dlp"))
    }

    /// Runs the checks of the start and waits for them.
    fn recover(&self) {
        recover(&self.app);
        // They let nothing else happen at the same time, so this waits for them.
        wait("the checks", || Arc::strong_count(&self.app) == 1);
    }

    /// Replaces the program of a version with one that is there but fails.
    fn damage(&self, version: &str) {
        self.replace(version, "echo damaged >&2; exit 1");
    }

    fn replace(&self, version: &str, script: &str) {
        std::fs::write(self.program(version), format!("#!/bin/sh\n{script}\n")).unwrap();
    }

    fn program(&self, version: &str) -> PathBuf {
        let folder = self.folder().join("tools/yt_dlp").join(version);
        let name = names(&folder).into_iter().find(|n| n.starts_with("yt-dlp")).unwrap();
        folder.join(name)
    }

    /// Like [`replace`](Self::replace), but the program starts and tells its version.
    fn answer(&self, version: &str, script: &str) {
        let starts = format!("case \"$*\" in *--version*) echo {version}; exit 0 ;; esac");
        self.replace(version, &format!("{starts}\n{script}"));
    }

    /// The system refuses to run a version, as in a folder that allows no programs.
    fn forbid(&self, version: &str) {
        let shell = self.dir.path().join("shell");
        std::fs::write(&shell, "").unwrap();
        std::fs::write(self.program(version), format!("#!{}\n", shell.display())).unwrap();
    }

    /// From the next release on, the test of YouTube waits. See [`HOLD`].
    fn hold(&self) {
        self.fake.set(|b| b.warning = Some(format!("'; {HOLD}; echo '")));
    }

    fn home(&self) -> PathBuf {
        self.folder().join("tools/home")
    }

    /// Waits until a script holds, and gives its process number.
    fn held(&self) -> String {
        let file = self.home().join("pid");
        wait("the test of YouTube", || {
            std::fs::read_to_string(&file).is_ok_and(|t| t.ends_with('\n'))
        });
        std::fs::read_to_string(file).unwrap().trim().to_owned()
    }
}

fn yt_dlp(status: &ModuleStatus) -> &ToolStatus {
    status.tools.iter().find(|t| t.tool == Tool::YtDlp).unwrap()
}

/// The versions of yt-dlp: in use, before, waiting.
fn three(status: &ModuleStatus) -> [Option<&str>; 3] {
    let t = yt_dlp(status);
    [Some(&t.active), t.previous.as_ref(), t.waiting.as_ref()].map(|v| v.map(|v| v.name.as_str()))
}

#[test]
fn nothing_happens_without_the_module() {
    let s = Server::new();
    s.recover();
    daily(&s.app);
    let missing = (409, "module_not_installed");
    for job in [Job::Uninstall, Job::Update(Tool::YtDlp), Job::Check, Job::Test, Job::TestCookies] {
        assert_eq!(code(start(&s.app, job)), missing, "{job:?}");
    }
    assert_eq!(code(rollback(&s.app, Tool::YtDlp)), missing);
    assert_eq!(code(accept(&s.app, Tool::YtDlp)), missing);
    assert_eq!(code(set_channel(&s.app, Channel::Nightly)), missing);
    assert_eq!(code(set_cookies(&s.app, COOKIES)), missing);
    assert_eq!(code(delete_cookies(&s.app)), missing);
    assert_eq!(code(s.app.downloads.ready()), missing);
    let status = s.status();
    assert_eq!((status.state, status.busy), (ModuleState::NotInstalled, false));
    assert!(status.tools.is_empty() && status.cookies.sites.is_empty());
    assert_eq!(s.fake.requests(), 0);
    assert!(!s.dir.path().join("modules").exists());
}

#[test]
fn a_failed_installation_leaves_nothing() {
    let s = Server::new();
    s.fake.set(|b| b.corrupt = true);
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::NotInstalled, Some("checksum")));
    assert!(!s.folder().exists());
    s.fake.set(|b| (b.corrupt, b.starts) = (false, false));
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::NotInstalled, Some("test")));
    assert!(!s.folder().exists());
    // The next attempt starts from the beginning and forgets the problem.
    s.fake.set(|b| b.starts = true);
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert!(s.app.downloads.ready().is_ok());
}

#[test]
fn youtube_is_no_reason_to_refuse_the_installation() {
    let s = Server::new();
    s.fake.set(|b| b.youtube = false);
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert!(status.youtube.unwrap().contains("page changed"));
    assert!(status.checked_at.is_some());
    // A version that YouTube accepts clears it.
    s.fake.set(|b| (b.youtube, b.yt_dlp) = (true, NEW.into()));
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some(NEW), Some(OLD), None]);
    assert_eq!(status.youtube, None);
    // Returning to the version before also returns to what is known about it.
    rollback(&s.app, Tool::YtDlp).unwrap();
    assert!(s.status().youtube.is_some());
}

#[test]
fn everybody_is_told_what_happens() {
    let s = Server::new();
    let mut events = s.app.events.subscribe();
    s.run(Job::Install);
    let mut seen = Vec::new();
    wait("the last event", || {
        while let Ok(Event::Module { module }) = events.try_recv() {
            seen.push(module);
        }
        seen.last().is_some_and(|m| !m.busy)
    });
    assert!(seen[0].busy && seen[0].state == ModuleState::Installing);
    let complete = |t| {
        let mut work = seen.iter().filter_map(|m| m.work.as_ref());
        work.any(|w| w.tool == Some(t) && w.done == w.total)
    };
    assert!(complete(Tool::YtDlp) && complete(Tool::Quickjs));
    let last = seen.last().unwrap();
    assert!(last.state == ModuleState::Ready && last.work.is_none());
}

#[test]
fn an_update_that_youtube_refuses_waits() {
    let s = Server::installed();
    s.fake.set(|b| (b.yt_dlp, b.youtube) = (NEW.into(), false));
    assert_eq!(yt_dlp(&s.status()).update, None);
    let status = s.run(Job::Check);
    assert_eq!(yt_dlp(&status).update.as_ref().unwrap().name, NEW);
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some(OLD), None, Some(NEW)]);
    assert!(status.problem.unwrap().message.contains("page changed"));
    assert_eq!(status.youtube, None, "the version in use has not failed");
    assert_eq!(code(rollback(&s.app, Tool::YtDlp)), (404, "not_found"));

    // It is remembered.
    let s = s.restart();
    s.recover();
    accept(&s.app, Tool::YtDlp).unwrap();
    let status = s.status();
    assert_eq!(three(&status), [Some(NEW), Some(OLD), None]);
    assert!(status.youtube.unwrap().contains("page changed"));
    assert_eq!(code(accept(&s.app, Tool::YtDlp)), (404, "not_found"));

    rollback(&s.app, Tool::YtDlp).unwrap();
    let status = s.status();
    assert_eq!(three(&status), [Some(OLD), Some(NEW), None]);
    assert_eq!(status.youtube, None);
    assert_eq!(s.versions(), [OLD, NEW]);
    assert_eq!(code(rollback(&s.app, Tool::Quickjs)), (404, "not_found"));

    // What was gone from the disk cannot be used again.
    std::fs::remove_dir_all(s.folder().join("tools/yt_dlp").join(NEW)).unwrap();
    assert_eq!(three(&s.status()), [Some(OLD), None, None]);
    assert_eq!(code(rollback(&s.app, Tool::YtDlp)), (404, "not_found"));
}

#[test]
fn a_broken_update_deletes_only_itself() {
    let s = Server::installed();
    s.fake.set(|b| b.yt_dlp = NEW.into());
    s.run(Job::Update(Tool::YtDlp));
    s.fake.set(|b| (b.yt_dlp, b.starts) = ("2026.12.21".into(), false));
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some(NEW), Some(OLD), None]);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, Some("test")));
    assert_eq!(s.versions(), [OLD, NEW]);

    // The oldest goes when there is a newer one that works.
    s.fake.set(|b| (b.yt_dlp, b.starts) = ("2026.12.22".into(), true));
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some("2026.12.22"), Some(NEW), None]);
    assert_eq!(s.versions(), [NEW, "2026.12.22"]);
    assert_eq!(s.problem(), None);

    // The version before is newer now, and damaged. It goes, so that it can be downloaded again.
    rollback(&s.app, Tool::YtDlp).unwrap();
    s.damage("2026.12.22");
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some(NEW), None, None]);
    assert_eq!((s.versions(), s.problem()), (vec![NEW.to_owned()], Some("test")));
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some("2026.12.22"), Some(NEW), None]);
}

#[test]
fn a_waiting_version_that_no_longer_starts_goes() {
    let s = Server::installed();
    s.fake.set(|b| (b.yt_dlp, b.youtube) = (NEW.into(), false));
    s.run(Job::Update(Tool::YtDlp));
    s.damage(NEW);
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(OLD), None, None], Some("test")));
    assert_eq!(s.versions(), [OLD]);
    // So that it can be downloaded again.
    s.fake.set(|b| b.youtube = true);
    assert_eq!(three(&s.run(Job::Update(Tool::YtDlp))), [Some(NEW), Some(OLD), None]);
}

#[test]
fn an_update_without_news_changes_nothing() {
    let s = Server::installed();
    let requests = s.fake.requests();
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(OLD), None, None], None));
    assert_eq!(s.fake.requests(), requests + 1);
}

#[test]
fn a_repair_replaces_only_what_is_broken() {
    let s = Server::installed();
    // There is something newer, but updating is another decision.
    s.fake.set(|b| b.yt_dlp = NEW.into());
    std::fs::remove_dir_all(s.folder().join("tools/quickjs")).unwrap();
    assert_eq!(s.status().state, ModuleState::Broken);
    assert_eq!(code(s.app.downloads.ready()), (409, "module_not_installed"));
    let status = s.run(Job::Install);
    assert_eq!((status.state, three(&status)), (ModuleState::Ready, [Some(OLD), None, None]));

    // Complete, but it does not start. Only running it can show that.
    s.damage(OLD);
    let s = s.restart();
    assert_eq!(s.status().state, ModuleState::Ready);
    s.recover();
    assert_eq!(s.status().state, ModuleState::Broken);
    // Without an answer from GitHub nothing is deleted.
    s.fake.set(|b| b.yt_dlp = "2026.12.99".into());
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Broken, Some("download")));
    assert_eq!(s.versions(), [OLD]);
    // The same version again: it has to be deleted first.
    s.fake.set(|b| b.yt_dlp = OLD.into());
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert_eq!(three(&status), [Some(OLD), None, None]);

    // A newer one takes the place of the broken one, which is not worth returning to.
    s.damage(OLD);
    s.fake.set(|b| b.yt_dlp = NEW.into());
    let status = s.run(Job::Install);
    assert_eq!(three(&status), [Some(NEW), None, None]);
    assert_eq!(s.versions(), [NEW]);
}

#[test]
fn a_repair_finds_a_damaged_system_ffmpeg() {
    let s = Server::installed();
    // FFmpeg cannot write over a folder, so its test fails like that of a damaged program.
    let blocked = s.home().join("tone.opus");
    std::fs::create_dir(&blocked).unwrap();
    assert_eq!(s.status().state, ModuleState::Ready);
    let requests = s.fake.requests();
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Broken, Some("test")));
    assert_eq!(code(s.app.downloads.ready()), (409, "module_not_installed"));
    // It belongs to the system, so nothing is replaced.
    assert_eq!((s.versions(), s.fake.requests()), (vec![OLD.to_owned()], requests));
    std::fs::remove_dir(&blocked).unwrap();
    assert_eq!((s.run(Job::Install).state, s.problem()), (ModuleState::Ready, None));
}

#[test]
fn a_failed_repair_leaves_the_module_broken() {
    let s = Server::installed();
    // Damaged since the start of the server, so that only the repair can find it.
    s.damage(OLD);
    assert_eq!(s.status().state, ModuleState::Ready);
    s.fake.set(|b| b.yt_dlp = "2026.12.99".into());
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Broken, Some("download")));
    assert_eq!(code(s.app.downloads.ready()), (409, "module_not_installed"));
}

#[test]
fn nothing_stays_after_uninstalling() {
    let s = Server::installed();
    set_cookies(&s.app, COOKIES).unwrap();
    set_channel(&s.app, Channel::Nightly).unwrap();
    let status = s.run(Job::Uninstall);
    assert_eq!((status.state, s.problem()), (ModuleState::NotInstalled, None));
    assert!(status.tools.is_empty() && status.cookies.sites.is_empty());
    assert_eq!(status.channel, Channel::Stable);
    assert!(!s.dir.path().join("modules").exists());
    let s = s.restart();
    assert_eq!(s.status().state, ModuleState::NotInstalled);
}

#[test]
fn the_daily_check_is_quiet() {
    let s = Server::installed();
    let requests = s.fake.requests();
    daily(&s.app);
    assert!(!s.status().busy, "it was checked during the installation");

    // What is known about another channel does not count, so it is due at once.
    set_channel(&s.app, Channel::Nightly).unwrap();
    set_channel(&s.app, Channel::Stable).unwrap();
    assert_eq!((yt_dlp(&s.status()).update.as_ref(), s.status().checked_at), (None, None));
    s.fake.set(|b| (b.yt_dlp, b.starts) = (NEW.into(), false));
    s.run(Job::Update(Tool::YtDlp));
    assert_eq!(s.problem(), Some("test"));
    // A release that cannot be read.
    s.fake.set(|b| b.yt_dlp = "2026.12.99".into());
    let before = s.fake.requests();
    assert!(before > requests);
    daily(&s.app);
    s.idle();
    assert!(s.fake.requests() > before);
    assert_eq!(s.problem(), Some("test"), "the one of the update stays");
    assert_eq!(s.status().checked_at, None);

    // An administrator wants to know.
    s.run(Job::Check);
    assert_eq!(s.problem(), Some("download"));

    s.fake.set(|b| b.yt_dlp = NEW.into());
    daily(&s.app);
    let status = s.idle();
    assert_eq!(yt_dlp(&status).update.as_ref().unwrap().name, NEW);
    assert_eq!(s.problem(), Some("download"));
    let requests = s.fake.requests();
    daily(&s.app);
    s.idle();
    assert_eq!(s.fake.requests(), requests);
}

#[test]
fn one_thing_at_a_time() {
    let s = Server::installed();
    s.hold();
    s.fake.set(|b| b.yt_dlp = NEW.into());
    start(&s.app, Job::Update(Tool::YtDlp)).unwrap();
    s.held();
    // The version in use goes on working.
    let status = s.status();
    assert!(status.busy && status.state == ModuleState::Ready);
    assert!(s.app.downloads.ready().is_ok());
    let busy = (409, "module_busy");
    for job in [Job::Install, Job::Uninstall, Job::Check, Job::Test, Job::TestCookies] {
        assert_eq!(code(start(&s.app, job)), busy, "{job:?}");
    }
    assert_eq!(code(rollback(&s.app, Tool::YtDlp)), busy);
    assert_eq!(code(accept(&s.app, Tool::YtDlp)), busy);
    assert_eq!(code(set_channel(&s.app, Channel::Nightly)), busy);
    assert_eq!(code(set_cookies(&s.app, COOKIES)), busy);
    assert_eq!(code(delete_cookies(&s.app)), busy);
    let requests = s.fake.requests();
    daily(&s.app);
    assert_eq!(s.fake.requests(), requests);
    std::fs::write(s.home().join("go"), "").unwrap();
    assert_eq!(three(&s.idle()), [Some(NEW), Some(OLD), None]);
    // As soon as the job is over, everything is possible again.
    rollback(&s.app, Tool::YtDlp).unwrap();
}

#[test]
fn an_interrupted_installation_is_cleared_at_the_start() {
    let s = Server::new();
    let new = s.folder().join("tools/new/out");
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(new.join("half"), "x").unwrap();
    std::fs::create_dir_all(s.folder().join("tools/yt_dlp").join(OLD)).unwrap();
    s.recover();
    assert!(!s.folder().exists());
    assert_eq!((s.fake.requests(), s.status().state), (0, ModuleState::NotInstalled));

    // A job that starts at the same moment waits.
    std::fs::create_dir_all(&new).unwrap();
    recover(&s.app);
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));

    // With the module, only what does not belong to it goes.
    std::fs::create_dir_all(&new).unwrap();
    std::fs::create_dir_all(s.folder().join("tools/yt_dlp/2026.12.13")).unwrap();
    let copy = s.home().join("cookies-0123456789abcdef.txt");
    std::fs::write(&copy, "x").unwrap();
    s.recover();
    assert!(!copy.exists() && !s.folder().join("tools/new").exists());
    assert_eq!((s.versions(), s.status().state), (vec![OLD.to_owned()], ModuleState::Ready));
}

#[test]
fn jobs_wait_for_the_checks_of_the_start() {
    let s = Server::installed();
    s.replace(OLD, &format!("{HOLD}; echo 1"));
    recover(&s.app);
    s.held();
    let status = s.status();
    assert_eq!((status.state, status.busy), (ModuleState::Ready, false));
    // What is immediate cannot wait.
    assert_eq!(code(set_channel(&s.app, Channel::Nightly)), (409, "module_busy"));
    start(&s.app, Job::Uninstall).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(s.status().busy && s.versions() == [OLD], "tools were deleted while they ran");
    std::fs::write(s.home().join("go"), "").unwrap();
    assert_eq!((s.idle().state, s.problem()), (ModuleState::NotInstalled, None));
    assert!(!s.folder().exists());
}

#[test]
fn cookies_are_tested_and_never_shown() {
    let s = Server::installed();
    let file = s.folder().join("cookies.txt");
    assert_eq!(code(set_cookies(&s.app, "not a cookie file")), (422, "cookies_format"));
    let other = ".google.com\tTRUE\t/\tTRUE\t0\tSID\tx\n";
    assert_eq!(code(set_cookies(&s.app, other)), (422, "cookies_empty"));
    assert_eq!(code(set_cookies(&s.app, &"#".repeat(1 << 21))), (422, "cookies_too_large"));
    // There is nothing to test.
    let status = s.run(Job::TestCookies);
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Untested, Some("test")));

    let mut events = s.app.events.subscribe();
    set_cookies(&s.app, COOKIES).unwrap();
    let Ok(Event::Module { module }) = events.try_recv() else { panic!("nobody was told") };
    assert!(module.cookies.sites[0].logged_in);
    assert!(!serde_json::to_string(&module).unwrap().contains("top-secret"));
    assert_eq!(s.status().cookies.youtube, CookieState::Untested);
    let status = s.run(Job::TestCookies);
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Accepted, None));
    assert!(names(&s.home()).is_empty(), "the copy is gone");

    // New cookies are not tested yet.
    set_cookies(&s.app, &COOKIES.replace("LOGIN_INFO", "PREF")).unwrap();
    assert_eq!(s.status().cookies.youtube, CookieState::Untested);
    let status = s.run(Job::TestCookies);
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Rejected, None));

    // Another failure says nothing about them. Nothing that yt-dlp writes is shown.
    s.replace(OLD, "echo 'ERROR: Unable to download, top-secret' >&2; exit 1");
    let status = s.run(Job::TestCookies);
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Rejected, Some("test")));
    assert!(!serde_json::to_string(&status).unwrap().contains("top-secret"));
    set_cookies(&s.app, &COOKIES.replace("LOGIN_INFO", "PREF")).unwrap();
    // A successful change also clears an old problem.
    assert_eq!(s.problem(), None);
    let status = s.run(Job::TestCookies);
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Untested, Some("test")));
    // yt-dlp can go on after a refusal.
    s.replace(OLD, "echo 'WARNING: the cookies are no longer VALID.' >&2; echo later >&2");
    let status = s.run(Job::TestCookies);
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Rejected, None));

    // What the database says does not matter without the file.
    let text = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    let c = s.status().cookies;
    assert!(c.sites.is_empty() && c.uploaded_at.is_none() && c.youtube == CookieState::Untested);
    std::fs::write(&file, text).unwrap();
    assert_eq!(s.status().cookies.youtube, CookieState::Rejected);
    delete_cookies(&s.app).unwrap();
    assert!(!file.exists());
    delete_cookies(&s.app).unwrap();
    set_cookies(&s.app, COOKIES).unwrap();
    assert_eq!(s.status().cookies.youtube, CookieState::Untested);
    // They can also go while the module does not work.
    s.damage(OLD);
    s.recover();
    let status = s.status();
    assert_eq!((status.state, status.cookies.sites.len()), (ModuleState::Broken, 1));
    delete_cookies(&s.app).unwrap();
    assert!(!file.exists() && s.status().cookies.sites.is_empty());
}

#[test]
fn youtube_is_tested_with_the_cookies() {
    let s = Server::installed();
    let file = s.folder().join("cookies.txt");
    // YouTube blocks this address, but not somebody who is signed in. Like yt-dlp, it writes into
    // the file that it gets.
    s.answer(
        OLD,
        "for a; do [ \"$last\" != --cookies ] || { echo x >> \"$a\"; echo opus; exit 0; }; last=$a; done
        echo 'ERROR: Sign in to confirm you are not a bot' >&2; exit 1",
    );
    assert!(s.run(Job::Test).youtube.unwrap().contains("not a bot"));
    // Those of another site do not matter.
    let other = ".soundcloud.com\tTRUE\t/\tTRUE\t4000000000\toauth_token\ttop-secret\n";
    set_cookies(&s.app, other).unwrap();
    assert!(s.run(Job::Test).youtube.unwrap().contains("not a bot"));

    set_cookies(&s.app, COOKIES).unwrap();
    let before = std::fs::read(&file).unwrap();
    let status = s.run(Job::Test);
    assert_eq!((status.youtube, s.problem()), (None, None));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(names(&s.home()).is_empty(), "the copy is gone");

    let blocked = "'; [ \"$cookies\" = 1 ] || { echo blocked >&2; exit 1; }; echo '";
    s.fake.set(|b| (b.yt_dlp, b.warning) = (NEW.into(), Some(blocked.into())));
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(NEW), Some(OLD), None], None));
}

#[test]
fn bad_cookies_do_not_hold_back_a_good_version() {
    // YouTube works from this address, only not with these cookies.
    let s = Server::installed();
    set_cookies(&s.app, COOKIES).unwrap();
    let bad = "'; [ \"$cookies\" != 1 ] || { echo 'ERROR: old session' >&2; exit 1; }; echo '";
    s.fake.set(|b| (b.yt_dlp, b.warning) = (NEW.into(), Some(bad.into())));
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(NEW), Some(OLD), None], None));
    assert_eq!(status.youtube, None);
}

#[test]
fn cookies_that_cannot_be_read_do_not_matter_for_the_tools() {
    let s = Server::installed();
    set_cookies(&s.app, COOKIES).unwrap();
    std::fs::write(s.folder().join("cookies.txt"), ".youtube.com\tTRUE\t/\tTR").unwrap();
    s.answer(OLD, "echo 'ERROR: Sign in to confirm you are not a bot' >&2; exit 1");
    let status = s.run(Job::Test);
    assert!(status.youtube.unwrap().contains("not a bot"));
    assert_eq!(s.problem(), None);
    s.fake.set(|b| b.yt_dlp = NEW.into());
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(NEW), Some(OLD), None], None));
}

/// What all tests of this file have logged so far.
fn logged() -> String {
    static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    struct Log;
    impl std::io::Write for Log {
        fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
            LOG.lock().unwrap().write(text)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(|| Log).try_init();
    String::from_utf8_lossy(&LOG.lock().unwrap()).into_owned()
}

#[test]
fn the_test_of_youtube_never_shows_the_cookies() {
    logged();
    let s = Server::installed();
    set_cookies(&s.app, &COOKIES.replace("top-secret", "hidden-value")).unwrap();
    let mut events = s.app.events.subscribe();
    let load = "http.cookiejar.LoadError: invalid Netscape format cookies file";
    let solving = "WARNING: [youtube] Error solving n challenge";
    for (i, (script, shown)) in [
        (format!("echo \"{load}: hidden-value\" >&2; exit 1"), "could not read the cookies"),
        ("echo 'ERROR: refused hidden-value' >&2; exit 1".into(), "quotes the cookies"),
        // It goes on without QuickJS.
        (format!("echo '{solving}: hidden-value' >&2; echo opus"), "quotes the cookies"),
        // What is not theirs is still told.
        ("echo 'ERROR: page changed, case 7' >&2; exit 1".into(), "page changed, case 7"),
    ]
    .into_iter()
    .enumerate()
    {
        s.answer(OLD, &script);
        let status = s.run(Job::Test);
        assert!(status.youtube.as_ref().unwrap().contains(shown), "{i}: {:?}", status.youtube);
        assert!(!serde_json::to_string(&status).unwrap().contains("hidden-value"), "{i}");
        let saved: serde_json::Value = s.app.store.setting("downloader").unwrap().unwrap();
        assert!(!saved.to_string().contains("hidden-value"), "{i}");
    }
    while let Ok(Event::Module { module }) = events.try_recv() {
        assert!(!serde_json::to_string(&module).unwrap().contains("hidden-value"));
    }
    // An update tells the reason as its problem.
    let blocked = "'; echo 'ERROR: hidden-value' >&2; exit 1; echo '";
    s.fake.set(|b| (b.yt_dlp, b.warning) = (NEW.into(), Some(blocked.into())));
    let problem = s.run(Job::Update(Tool::YtDlp)).problem.unwrap();
    assert!(problem.message.contains("quotes the cookies"), "{}", problem.message);
    let log = logged();
    assert!(log.contains("page changed, case 7"));
    assert!(!log.contains("hidden-value"));
}

#[test]
fn a_backup_brings_no_tools_and_no_cookies() {
    let s = Server::installed();
    set_cookies(&s.app, COOKIES).unwrap();
    s.run(Job::TestCookies);
    let made = backup::create(&s.app.store, &s.app.config).unwrap();
    let file = s.app.config.backup_dir().join(made.name);
    assert_eq!(names(&s.app.config.backup_dir()).len(), 1, "one file, which is the database");
    let text = std::fs::read(&file).unwrap();
    assert!(!text.windows(10).any(|w| w == b"top-secret"));

    let dir = tempfile::tempdir().unwrap();
    backup::restore(&Config::load(dir.path(), |_| None).unwrap(), &file).unwrap();
    let other = Server { app: open(dir.path(), &s.fake), fake: Fake::start("127.0.0.1:0"), dir };
    other.recover();
    let status = other.status();
    assert_eq!((status.state, status.busy), (ModuleState::Broken, false));
    assert!(status.cookies.sites.is_empty() && status.cookies.youtube == CookieState::Untested);
    let status = other.run(Job::Install);
    assert_eq!((status.state, other.problem()), (ModuleState::Ready, None));
}

#[test]
fn problems_of_the_machine_are_not_damage() {
    let s = Server::installed();
    let broken = "echo 'Could not write: No space left on device' >&2; exit 1";
    for (script, code) in [(broken, "disk_full"), ("kill -KILL $$", "killed")] {
        s.replace(OLD, script);
        s.recover();
        assert_eq!(s.status().state, ModuleState::Ready, "{code}");
        assert!(s.app.downloads.ready().is_ok());
        let requests = s.fake.requests();
        let status = s.run(Job::Install);
        assert_eq!((status.state, s.problem()), (ModuleState::Ready, Some(code)));
        assert_eq!((s.versions(), s.fake.requests()), (vec![OLD.to_owned()], requests));
    }

    // It is damaged, but where nothing can be written, nothing can be judged.
    s.damage(OLD);
    let blocked = s.home().join("probe");
    std::fs::create_dir_all(&blocked).unwrap();
    s.recover();
    assert_eq!(s.status().state, ModuleState::Ready);
    assert_eq!((s.run(Job::Install).state, s.problem()), (ModuleState::Ready, Some("io")));
    assert_eq!(s.versions(), [OLD]);
    std::fs::remove_dir(&blocked).unwrap();
    s.recover();
    assert_eq!(s.status().state, ModuleState::Broken);

    // Without room for another one, the damaged one stays.
    s.fake.set(|b| b.huge = true);
    assert_eq!((s.run(Job::Install).state, s.problem()), (ModuleState::Broken, Some("disk_full")));
    assert_eq!(s.versions(), [OLD]);
    s.fake.set(|b| b.huge = false);
    assert_eq!((s.run(Job::Install).state, s.problem()), (ModuleState::Ready, None));
}

#[test]
fn too_little_memory_for_youtube_is_no_failure() {
    let s = Server::new();
    s.memory(300);
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert_eq!(status.youtube, None, "YouTube was not asked");
    let why = "there is not enough memory: 414 MB have to be free, and there are 300 MB";
    assert_eq!(status.untested.as_deref(), Some(why));
    // It is remembered, and a repair finds the same.
    let s = s.restart();
    assert_eq!(s.status().untested.as_deref(), Some(why));
    s.memory(300);
    let status = s.run(Job::Install);
    assert_eq!((s.problem(), status.untested.as_deref()), (None, Some(why)));
    // QuickJS can also be ended by the kernel, while yt-dlp goes on.
    s.memory(1000);
    s.replace(OLD, &format!("echo 'WARNING: {QUICKJS_KILLED}' >&2; echo opus"));
    let status = s.run(Job::Test);
    assert_eq!((status.youtube, s.problem()), (None, None));
    assert!(status.untested.unwrap().contains("QuickJS"));
}

#[test]
fn an_update_that_could_not_be_tested_waits() {
    let s = Server::installed();
    s.memory(300);
    s.fake.set(|b| b.yt_dlp = NEW.into());
    let status = s.run(Job::Update(Tool::YtDlp));
    // The version in use is known to work. The new one stays on the disk.
    assert_eq!(three(&status), [Some(OLD), None, Some(NEW)]);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, Some("memory")));
    assert!(yt_dlp(&status).untested.as_ref().unwrap().contains("300 MB"));
    assert_eq!((&status.youtube, &status.untested), (&None, &None), "that is the one in use");

    // An administrator can use it all the same, and then it is this one that is not tested.
    accept(&s.app, Tool::YtDlp).unwrap();
    let status = s.status();
    assert_eq!(three(&status), [Some(NEW), Some(OLD), None]);
    assert!(status.untested.is_some() && yt_dlp(&status).untested.is_none());
    rollback(&s.app, Tool::YtDlp).unwrap();
    assert_eq!(s.status().untested, None);

    // With memory, another attempt needs no download.
    s.memory(1000);
    let requests = s.fake.requests();
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(NEW), Some(OLD), None], None));
    assert_eq!((status.untested, s.fake.requests()), (None, requests + 1));
}

/// Docker has a folder where programs cannot run. Elsewhere there may be none.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_that_allows_no_programs_is_a_problem_and_no_damage() {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap();
    let Some(dir) = ["/dev/shm", "/run/lock"].into_iter().find_map(|folder| {
        let line = mounts.lines().find(|l| l.split(' ').nth(1) == Some(folder))?;
        line.contains("noexec").then(|| tempfile::tempdir_in(folder).ok())?
    }) else {
        return eprintln!("not tested: every folder allows programs");
    };
    // It was installed before the folder was mounted like this.
    let Server { app, fake, dir: before } = Server::installed();
    drop(app);
    let from = before.path().join(".");
    assert!(Command::new("cp").arg("-a").args([&from, dir.path()]).status().unwrap().success());
    let s = Server { app: open(dir.path(), &fake), fake, dir };
    s.recover();
    assert_eq!((s.status().state, s.problem()), (ModuleState::Ready, Some("not_executable")));
    assert_eq!(s.versions(), [OLD]);

    s.run(Job::Uninstall);
    let requests = s.fake.requests();
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::NotInstalled, Some("not_executable")));
    let needed = if s.app.downloads.status().system_ffmpeg { 2 } else { 3 };
    assert_eq!(s.fake.requests(), requests + needed, "only releases were read, no files");
    assert!(!s.folder().exists());
}

#[test]
fn memory_that_runs_out_damages_nothing() {
    let s = Server::installed();
    s.memory(40);
    s.recover();
    assert_eq!((s.status().state, s.problem()), (ModuleState::Ready, None));
    let requests = s.fake.requests();
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, Some("memory")));
    assert_eq!((s.versions(), s.fake.requests()), (vec![OLD.to_owned()], requests));
}

#[test]
fn youtube_is_tested_again_on_request() {
    let s = Server::new();
    s.fake.set(|b| b.youtube = false);
    assert!(s.run(Job::Install).youtube.unwrap().contains("page changed"));
    let requests = s.fake.requests();
    // Still the same, which is an answer and no failure of the job.
    let status = s.run(Job::Test);
    assert!(status.youtube.unwrap().contains("page changed") && status.problem.is_none());
    s.replace(OLD, "echo opus");
    let status = s.run(Job::Test);
    assert_eq!((status.youtube, status.untested, s.problem()), (None, None, None));
    assert_eq!((status.state, s.fake.requests()), (ModuleState::Ready, requests));
    // Only yt-dlp was asked. What it says is also remembered.
    s.answer(OLD, "echo 'ERROR: no video' >&2; exit 1");
    s.run(Job::Test);
    assert_eq!(s.restart().status().youtube.as_deref(), Some("ERROR: no video"));
}

/// systemd sends its signal to the tools and to the server at the same moment.
#[test]
fn a_shutdown_is_no_answer() {
    let ended = format!("{HOLD}; kill -TERM $$");
    let s = Server::new();
    // The server notices a little later than the program.
    let stop = || {
        s.held();
        std::fs::write(s.home().join("go"), "").unwrap();
        std::thread::sleep(Duration::from_millis(250));
        s.app.stopping.store(true, Ordering::Release);
    };
    let go_on = || {
        for file in ["pid", "go"] {
            std::fs::remove_file(s.home().join(file)).unwrap();
        }
        s.app.stopping.store(false, Ordering::Release);
    };
    s.fake.set(|b| b.warning = Some(format!("'; {ended}; echo '")));
    start(&s.app, Job::Install).unwrap();
    stop();
    let status = s.idle();
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert_eq!((status.youtube, status.untested), (None, None));
    go_on();

    start(&s.app, Job::Test).unwrap();
    stop();
    let status = s.idle();
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, Some("cancelled")));
    assert_eq!((status.youtube, status.untested), (None, None));
    go_on();

    s.fake.set(|b| b.yt_dlp = NEW.into());
    start(&s.app, Job::Update(Tool::YtDlp)).unwrap();
    stop();
    assert_eq!((three(&s.idle()), s.problem()), ([Some(OLD), None, None], Some("cancelled")));
    go_on();

    s.replace(OLD, &ended);
    recover(&s.app);
    stop();
    wait("the checks", || Arc::strong_count(&s.app) == 1);
    assert_eq!(s.status().state, ModuleState::Ready);
}

/// `earlyoom` sends the same signal when there is little memory.
#[test]
fn a_program_that_somebody_ends_was_not_cancelled() {
    let s = Server::new();
    s.fake.set(|b| b.warning = Some("'; kill -TERM $$; echo '".into()));
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert_eq!(status.youtube, None);
    assert!(status.untested.unwrap().contains("the system stopped yt-dlp"));

    s.fake.set(|b| b.yt_dlp = NEW.into());
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(OLD), None, Some(NEW)], Some("memory")));

    s.replace(OLD, "kill -TERM $$");
    s.recover();
    assert_eq!(s.status().state, ModuleState::Ready, "it says nothing about the tool");
}

/// What keeps the tools from running has nothing to do with YouTube.
#[test]
fn a_test_on_request_looks_at_the_tools_first() {
    let s = Server::installed();
    let test = || {
        let status = s.run(Job::Test);
        assert_eq!((status.youtube, status.untested), (None, None));
        (status.state, status.problem.map(|p| p.code))
    };
    s.damage(OLD);
    assert_eq!(test(), (ModuleState::Broken, Some("test")));
    assert_eq!(s.run(Job::Install).state, ModuleState::Ready);

    let folder = s.folder().join("tools/quickjs");
    let folder = folder.join(&names(&folder)[0]);
    let quickjs = folder.join(&names(&folder)[0]);
    let whole = std::fs::read(&quickjs).unwrap();
    std::fs::write(&quickjs, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(test(), (ModuleState::Broken, Some("test")));
    assert_eq!(s.run(Job::Install).state, ModuleState::Ready);
    assert_eq!(test(), (ModuleState::Ready, None));

    s.forbid(OLD);
    assert_eq!(test(), (ModuleState::Ready, Some("not_executable")));
    assert_eq!(s.versions(), [OLD]);
}

/// The tools worked a moment before, so a repair succeeds.
#[test]
fn a_repair_keeps_problems_of_the_machine_away_from_youtube() {
    let s = Server::installed();
    s.forbid(OLD);
    let program = s.program(OLD);
    std::fs::rename(&program, s.home().join("later")).unwrap();
    std::fs::write(&program, "").unwrap();
    s.replace(OLD, "echo 1; mv later \"$0\"");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let status = s.run(Job::Install);
    assert_eq!((status.state, status.youtube, status.untested), (ModuleState::Ready, None, None));
    assert_eq!(s.problem(), Some("not_executable"));
}

#[test]
fn a_folder_without_programs_stays_a_problem() {
    let s = Server::installed();
    s.forbid(OLD);
    s.recover();
    let still = |after: &str| assert_eq!(s.problem(), Some("not_executable"), "{after}");
    still("the start");
    s.run(Job::Check);
    still("looking for versions");
    set_channel(&s.app, Channel::Nightly).unwrap();
    still("another channel");
    // Something else can be wrong too.
    s.run(Job::TestCookies);
    assert_eq!(s.problem(), Some("test"));
    s.run(Job::Check);
    still("another problem");

    s.answer(OLD, "echo opus");
    s.run(Job::Test);
    assert_eq!(s.problem(), None);
    s.run(Job::Check);
    assert_eq!(s.problem(), None);
}

#[test]
fn a_refusal_stays_known_without_memory() {
    let s = Server::installed();
    s.answer(OLD, "echo 'ERROR: no video' >&2; exit 1");
    s.run(Job::Test);
    s.memory(300);
    for (job, problem) in [(Job::Test, Some("memory")), (Job::Install, None)] {
        let status = s.run(job);
        assert_eq!((status.youtube.as_deref(), status.untested), (Some("ERROR: no video"), None));
        assert_eq!((status.state, s.problem()), (ModuleState::Ready, problem), "{job:?}");
    }

    s.memory(1000);
    s.fake.set(|b| (b.yt_dlp, b.youtube) = (NEW.into(), false));
    s.run(Job::Update(Tool::YtDlp));
    s.memory(300);
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status)[2], s.problem()), (Some(NEW), Some("memory")));
    assert_eq!(yt_dlp(&status).untested, None);
    accept(&s.app, Tool::YtDlp).unwrap();
    assert!(s.status().youtube.unwrap().contains("page changed"));
}

/// A job that starts at once is busy again and forgets the problem of the one before.
#[test]
fn the_end_of_every_job_is_told() {
    let s = Server::installed();
    let mut events = s.app.events.subscribe();
    let stop = AtomicBool::new(false);
    let (mut begins, mut ends) = (0, 0);
    std::thread::scope(|scope| {
        // Many, because the moment between two jobs is short.
        for _ in 0..8 {
            scope.spawn(|| {
                while !stop.load(Ordering::Acquire) {
                    // Without cookies, it fails at once.
                    let _ = start(&s.app, Job::TestCookies);
                }
            });
        }
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(3) {
            let module = match events.try_recv() {
                Ok(Event::Module { module }) => module,
                // This computer is too slow to count them all.
                Err(TryRecvError::Lagged(_)) => {
                    (begins, ends) = (0, 0);
                    continue;
                }
                _ => continue,
            };
            if module.busy {
                begins += 1;
            } else {
                ends += usize::from(module.problem.is_some_and(|p| p.code == "test"));
            }
        }
        stop.store(true, Ordering::Release);
    });
    assert!(begins > 10, "{begins}");
    assert!(ends + 1 >= begins, "{begins} jobs began, and {ends} ends were told");
}

#[test]
fn a_waiting_version_stays_if_the_machine_has_a_problem() {
    let s = Server::installed();
    s.fake.set(|b| (b.yt_dlp, b.youtube) = (NEW.into(), false));
    s.run(Job::Update(Tool::YtDlp));
    s.replace(NEW, "kill -KILL $$");
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(OLD), None, Some(NEW)], Some("killed")));
}

#[test]
fn a_repair_replaces_a_damaged_version_that_was_waiting() {
    let s = Server::installed();
    s.fake.set(|b| (b.yt_dlp, b.youtube) = (NEW.into(), false));
    s.run(Job::Update(Tool::YtDlp));
    s.damage(OLD);
    s.damage(NEW);
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert_eq!((three(&status), s.versions()), ([Some(NEW), None, None], vec![NEW.to_owned()]));
}

#[test]
fn an_unreadable_entry_deletes_nothing() {
    let s = Server::installed();
    set_cookies(&s.app, COOKIES).unwrap();
    s.fake.set(|b| b.yt_dlp = NEW.into());
    s.run(Job::Update(Tool::YtDlp));
    s.app.store.set_setting("downloader", &"from another version").unwrap();
    let s = s.restart();
    let requests = s.fake.requests();
    s.recover();
    daily(&s.app);
    assert_eq!((s.idle().state, s.fake.requests()), (ModuleState::Broken, requests));
    assert_eq!(s.versions(), [OLD, NEW]);
    let kept: Option<String> = s.app.store.setting("downloader").unwrap();
    assert_eq!(kept.unwrap(), "from another version", "another version may still read it");

    // A repair that fails deletes only what it has brought.
    s.fake.set(|b| (b.yt_dlp, b.starts) = ("2026.12.21".into(), false));
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Broken, Some("test")));
    assert_eq!(s.versions(), [OLD, NEW]);

    // What is there is not taken for new: it can be replaced at once if it is damaged.
    s.damage(NEW);
    s.fake.set(|b| (b.yt_dlp, b.starts) = (NEW.into(), true));
    let status = s.run(Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
    assert_eq!(three(&status), [Some(NEW), None, None]);
    assert!(status.cookies.sites[0].logged_in);
    assert_eq!(s.restart().status().state, ModuleState::Ready);
}

/// The processes of a group that are running. One that has ended may still wait to be collected.
fn running(group: &str) -> Vec<String> {
    let out = Command::new("ps").args(["-A", "-o", "pid=,pgid=,stat="]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let words = text.lines().map(|line| line.split_whitespace().collect::<Vec<_>>());
    words
        .filter(|w| w.len() == 3 && w[1] == group && !w[2].starts_with('Z'))
        .map(|w| w[0].to_owned())
        .collect()
}

#[test]
fn stopping_the_server_ends_a_job_and_its_programs() {
    let s = Server::new();
    s.hold();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let app = s.app.clone();
    let served = runtime.spawn(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        http::serve(app, listener, async { drop(stopped.await) }).await.unwrap();
    });
    start(&s.app, Job::Install).unwrap();
    let group = s.held();
    // With at least the `sleep 60` beside it.
    assert!(running(&group).contains(&group) && running(&group).len() > 1);
    let begin = Instant::now();
    stop.send(()).unwrap();
    runtime.block_on(served).unwrap();
    assert!(!running(&group).contains(&group), "a program outlives the server");
    assert!(!s.status().busy);
    assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", begin.elapsed());
    // On macOS, a `sleep 0.1` that is just being started can miss the signal. It ends by itself.
    wait("the rest of the group", || running(&group).is_empty());

    // Only the test of YouTube was missing, which decides nothing.
    let s = s.restart();
    s.recover();
    assert_eq!(s.status().state, ModuleState::Ready);
}

#[test]
fn an_answer_that_does_not_come_does_not_hold_up_the_end() {
    // Accepts connections and says nothing.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = open_at(dir.path(), format!("http://{}", silent.local_addr().unwrap()));
    start(&app, Job::Install).unwrap();
    let _connection = silent.accept().unwrap();
    let begin = Instant::now();
    app.stopping.store(true, Ordering::Release);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(app.downloads.finish(Duration::from_secs(5)));
    assert!(!app.downloads.status().busy);
    assert!(begin.elapsed() < Duration::from_secs(3), "{:?}", begin.elapsed());
}

#[test]
fn nothing_starts_while_the_server_stops() {
    let s = Server::installed();
    s.app.stopping.store(true, Ordering::Release);
    let requests = s.fake.requests();
    s.fake.set(|b| b.yt_dlp = NEW.into());
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!((three(&status), s.problem()), ([Some(OLD), None, None], Some("cancelled")));
    assert_eq!(s.fake.requests(), requests);

    // A version that is not tested yet goes, or nobody would know about it.
    s.app.stopping.store(false, Ordering::Release);
    s.hold();
    start(&s.app, Job::Update(Tool::YtDlp)).unwrap();
    s.held();
    assert_eq!(s.versions(), [OLD, NEW]);
    s.app.stopping.store(true, Ordering::Release);
    assert_eq!((three(&s.idle()), s.problem()), ([Some(OLD), None, None], Some("cancelled")));
    assert_eq!(s.versions(), [OLD]);
    // The checks of the start prove nothing if they are stopped.
    s.recover();
    assert_eq!(s.status().state, ModuleState::Ready);
}

fn rustycast(cwd: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustycast"));
    // Like the server runs it.
    c.env_clear().current_dir(cwd);
    c
}

#[test]
fn the_server_unpacks_archives_for_itself() {
    let dir = tempfile::tempdir().unwrap();
    // Neither a data folder nor a valid configuration is needed.
    std::fs::create_dir(dir.path().join("data")).unwrap();
    std::fs::write(dir.path().join("data/config.toml"), "nonsense").unwrap();
    let archive = dir.path().join("a.zip");
    std::fs::write(&archive, "not an archive").unwrap();
    let out = dir.path().join("out");
    let run = rustycast(dir.path()).arg("unpack").arg(&archive).arg(&out).output().unwrap();
    let why = rustycast_downloads::archive::unpack(&archive, &out).unwrap_err();
    assert!(matches!(why, ToolError::Archive(_)));
    assert_eq!(run.status.code(), Some(1));
    assert_eq!(String::from_utf8(run.stderr).unwrap(), format!("{why}\n"));
    assert!(run.stdout.is_empty());
    assert_eq!(names(&dir.path().join("data")), ["config.toml"]);
    let help = rustycast(dir.path()).arg("--help").output().unwrap();
    assert!(!String::from_utf8(help.stdout).unwrap().contains("unpack"));

    // A whole installation that uses it.
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::load(dir.path(), |_| None).unwrap();
    config.releases = fake.url();
    config.unpacker = Some(env!("CARGO_BIN_EXE_rustycast").into());
    let s = Server { app: App::new(config).unwrap(), fake, dir };
    let status = s.run(downloads::Job::Install);
    assert_eq!((status.state, s.problem()), (ModuleState::Ready, None));
}
