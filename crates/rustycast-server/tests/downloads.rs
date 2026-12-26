//! The state of the download module and its jobs, with fake releases. FFmpeg comes from the system.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use rustycast_downloads::ToolError;
use rustycast_downloads::fake::Fake;
use rustycast_downloads::tools::{Channel, Tool};
use rustycast_server::app::{App, Event};
use rustycast_server::config::Config;
use rustycast_server::downloads::{
    self, CookieState, Job, ModuleState, ModuleStatus, ToolStatus, accept, daily, delete_cookies,
    recover, rollback, set_channel, set_cookies, start,
};
use rustycast_server::error::ApiResult;
use rustycast_server::{backup, http};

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
    let url = fake.url();
    let env = |name: &str| (name == "RUSTYCAST_RELEASES_URL").then(|| url.clone());
    App::new(Config::load(dir, env).unwrap()).unwrap()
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
        let folder = self.folder().join("tools/yt_dlp").join(version);
        let program = names(&folder).into_iter().find(|n| n.starts_with("yt-dlp")).unwrap();
        std::fs::write(folder.join(program), format!("#!/bin/sh\n{script}\n")).unwrap();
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
    for job in [Job::Uninstall, Job::Update(Tool::YtDlp), Job::Check, Job::TestCookies] {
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
    let loading = |t| seen.iter().filter_map(|m| m.work.as_ref()).any(|w| w.tool == Some(t));
    assert!(loading(Tool::YtDlp) && loading(Tool::Quickjs));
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

    // The version before is newer now. It is damaged, but only the newer one could replace it.
    rollback(&s.app, Tool::YtDlp).unwrap();
    s.damage("2026.12.22");
    let status = s.run(Job::Update(Tool::YtDlp));
    assert_eq!(three(&status), [Some(NEW), Some("2026.12.22"), None]);
    assert_eq!((s.versions().len(), s.problem()), (2, Some("test")));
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
    s.fake.set(|b| (b.yt_dlp, b.starts) = (NEW.into(), false));
    s.run(Job::Update(Tool::YtDlp));
    assert_eq!(s.problem(), Some("test"));

    // What is known about another channel does not count, so it is due at once.
    set_channel(&s.app, Channel::Nightly).unwrap();
    set_channel(&s.app, Channel::Stable).unwrap();
    assert_eq!((yt_dlp(&s.status()).update.as_ref(), s.status().checked_at), (None, None));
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
    for job in [Job::Install, Job::Uninstall, Job::Check, Job::TestCookies] {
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
    assert_eq!((status.cookies.youtube, s.problem()), (CookieState::Rejected, Some("test")));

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
