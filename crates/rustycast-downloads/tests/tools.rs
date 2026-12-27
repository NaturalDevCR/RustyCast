use std::fs::Permissions;
use std::io::{Cursor, Read};
use std::net::TcpListener;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use rustycast_downloads::ToolError;
use rustycast_downloads::check;
use rustycast_downloads::cookies::{Cookies, Site};
use rustycast_downloads::fake::{Fake, QUICKJS_KILLED, set_memory};
use rustycast_downloads::release::{Asset, Release, fetch, latest};
use rustycast_downloads::tools::{Channel, Tool, Toolbox, Tools};
use sha2::{Digest, Sha256};

const YT_DLP: &str = "yt-dlp/yt-dlp/releases/latest";
const NIGHTLY: &str = "yt-dlp/yt-dlp-nightly-builds/releases/latest";
const FFMPEG: &str = "yt-dlp/FFmpeg-Builds/releases/tags/latest";
const QUICKJS: &str = "quickjs-ng/quickjs/releases/latest";

#[test]
fn a_release_is_read_and_fetched() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), YT_DLP).unwrap();
    assert_eq!((release.version.as_str(), release.published_at), ("2026.12.12", 1_797_033_600));
    let asset = release.assets.iter().find(|a| a.name == "yt-dlp_linux.zip").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("x.zip");
    let mut last = (0, 0);
    fetch(asset, &to, &|| false, &mut |done, all| last = (done, all)).unwrap();
    assert_eq!(last, (asset.size, asset.size));
    assert_eq!(std::fs::metadata(&to).unwrap().len(), asset.size);
}

#[test]
fn builds_without_a_version_are_named_after_their_day() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), FFMPEG).unwrap();
    assert_eq!(release.version, "2026-12-12");
    assert!(release.assets.iter().any(|a| a.name == "ffmpeg-master-latest-linux64-gpl.tar.xz"));
}

#[test]
fn damaged_and_cancelled_downloads_leave_nothing() {
    let fake = Fake::start("127.0.0.1:0");
    fake.set(|b| b.corrupt = true);
    let release = latest(&fake.url(), YT_DLP).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("x.zip");
    let e = fetch(&release.assets[0], &to, &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Checksum));
    let e = fetch(&release.assets[0], &to, &|| true, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Cancelled));
    assert!(!to.exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_file_appears_only_after_it_is_verified() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), YT_DLP).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("x.zip");
    let mut early = false;
    fetch(&release.assets[0], &to, &|| false, &mut |_, _| early |= to.exists()).unwrap();
    assert!(!early);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn nothing_is_asked_after_cancelling() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/f", listener.local_addr().unwrap());
    let asset = Asset { name: "f".into(), size: 1, sha256: "0".repeat(64), url };
    let dir = tempfile::tempdir().unwrap();
    let e = fetch(&asset, &dir.path().join("x"), &|| true, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Cancelled));
    // A request made on another thread would need a moment to arrive.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        let e = listener.accept().expect_err("something connected");
        assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_fake_redirects_files_like_github() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), YT_DLP).unwrap();
    let asset = &release.assets[0];
    let direct: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).build().new_agent();
    let answer = direct.get(&asset.url).call().unwrap();
    assert_eq!(answer.status().as_u16(), 302);
    let location = answer.headers()["location"].to_str().unwrap().to_owned();
    assert!(location.starts_with(&fake.url()) && location != asset.url, "{location}");
    assert_eq!(get(&location).len() as u64, asset.size);
    let before = fake.requests();
    let dir = tempfile::tempdir().unwrap();
    fetch(asset, &dir.path().join("x"), &|| false, &mut |_, _| {}).unwrap();
    assert_eq!(fake.requests(), before + 2);
}

#[test]
fn a_file_of_another_size_is_damaged() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), YT_DLP).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("x.zip");
    let right = &release.assets[0];
    for size in [right.size - 1, right.size + 1] {
        let wrong = Asset { size, ..right.clone() };
        let e = fetch(&wrong, &to, &|| false, &mut |done, all| assert!(done <= all)).unwrap_err();
        assert!(matches!(e, ToolError::Checksum), "{e}");
        assert!(!to.exists());
    }
}

#[test]
fn a_missing_file_or_release_is_a_failed_download() {
    let fake = Fake::start("127.0.0.1:0");
    let e = latest(&fake.url(), "nobody/nothing/releases/latest").unwrap_err();
    assert!(matches!(e, ToolError::Download(_)));
    let release = latest(&fake.url(), YT_DLP).unwrap();
    let url = format!("{}/files/nothing", fake.url());
    let asset = Asset { url, ..release.assets[0].clone() };
    let dir = tempfile::tempdir().unwrap();
    let e = fetch(&asset, &dir.path().join("x"), &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Download(_)));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// Without `release.rs`, so that mistakes of the fake and of the reader cannot hide each other.
fn get(url: &str) -> Vec<u8> {
    ureq::get(url).call().unwrap().body_mut().read_to_vec().unwrap()
}

fn names(release: &Release) -> Vec<&str> {
    release.assets.iter().map(|a| a.name.as_str()).collect()
}

fn download(fake: &Fake, release: &str, name: &str) -> Vec<u8> {
    let release = latest(&fake.url(), release).unwrap();
    get(&release.assets.iter().find(|a| a.name == name).unwrap().url)
}

/// The program of a ZIP, written to `dir`.
fn unzip(zip: Vec<u8>, name: &str, dir: &Path) -> std::path::PathBuf {
    let mut zip = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
    assert!(zip.by_name("_internal/base_library.txt").is_ok());
    let mut entry = zip.by_name(name).unwrap();
    assert_eq!(entry.unix_mode().map(|m| m & 0o777), Some(0o755));
    let mut script = String::new();
    entry.read_to_string(&mut script).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, script).unwrap();
    path
}

/// Runs a script through the shell, which does not need it to be executable.
fn sh(script: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("/bin/sh").arg(script).args(args).output().unwrap();
    (out.status.success(), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn the_fake_offers_the_files_of_every_platform() {
    let fake = Fake::start("127.0.0.1:0");
    assert!(fake.url().starts_with("http://127.0.0.1:") && !fake.url().ends_with('/'));
    let yt_dlp = ["yt-dlp_linux.zip", "yt-dlp_linux_aarch64.zip", "yt-dlp_macos.zip"];
    let ffmpeg =
        ["ffmpeg-master-latest-linux64-gpl.tar.xz", "ffmpeg-master-latest-linuxarm64-gpl.tar.xz"];
    let quickjs =
        ["qjs-linux-x86_64", "qjs-linux-aarch64", "qjs-darwin-arm64", "qjs-darwin-x86_64"];
    let nightly = "2026.12.22.232701";
    for (path, version, files) in [
        (YT_DLP, "2026.12.12", &yt_dlp[..]),
        (NIGHTLY, nightly, &yt_dlp[..]),
        (FFMPEG, "2026-12-12", &ffmpeg[..]),
        (QUICKJS, "v0.11.0", &quickjs[..]),
    ] {
        let release = latest(&fake.url(), path).unwrap();
        assert_eq!(release.version, version);
        assert_eq!(names(&release), files);
        for asset in &release.assets {
            let content = get(&asset.url);
            let sum: String = Sha256::digest(&content).iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!((content.len() as u64, sum), (asset.size, asset.sha256.clone()));
        }
    }
    let dated = latest(&fake.url(), "yt-dlp/FFmpeg-Builds/releases/latest").unwrap();
    assert_eq!(dated.version, "autobuild-2026-12-12-18-48");
    assert!(names(&dated).contains(&"ffmpeg-N-1-gabc-linux64-gpl.tar.xz"));
}

#[test]
fn the_fake_counts_every_request() {
    let fake = Fake::start("127.0.0.1:0");
    assert_eq!(fake.requests(), 0);
    get(&format!("{}/repos/{YT_DLP}", fake.url()));
    for path in ["/", "/nothing", "/files/quickjs/v0.0.0/qjs-linux-x86_64"] {
        let e = ureq::get(format!("{}{path}", fake.url())).call().unwrap_err();
        assert!(matches!(e, ureq::Error::StatusCode(404)), "{path}: {e}");
    }
    assert_eq!(fake.requests(), 4);
}

#[test]
fn the_fake_damages_only_the_content() {
    let fake = Fake::start("127.0.0.1:0");
    let good = latest(&fake.url(), YT_DLP).unwrap();
    let content = get(&good.assets[0].url);
    fake.set(|b| b.corrupt = true);
    let bad = latest(&fake.url(), YT_DLP).unwrap();
    assert_eq!(
        (bad.assets[0].size, &bad.assets[0].sha256),
        (good.assets[0].size, &good.assets[0].sha256)
    );
    let damaged = get(&bad.assets[0].url);
    let (last, rest) = content.split_last().unwrap();
    let (damaged_last, damaged_rest) = damaged.split_last().unwrap();
    assert_eq!(rest, damaged_rest);
    assert_ne!(last, damaged_last);
}

#[test]
fn the_fake_yt_dlp_behaves_as_told() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let install =
        |release| unzip(download(&fake, release, "yt-dlp_linux.zip"), "yt-dlp_linux", dir.path());
    let video = "https://www.youtube.com/watch?v=x";

    let program = install(YT_DLP);
    assert_eq!(sh(&program, &["--version"]), (true, "2026.12.12\n".into()));
    assert_eq!(sh(&program, &["--simulate", "--", video]), (true, "opus\n".into()));
    assert!(!sh(&program, &[":ytwatchlater"]).0);
    // Only a file that is there and holds a session counts.
    let cookies = dir.path().join("cookies");
    let with_cookies =
        |program: &Path| sh(program, &["--cookies", cookies.to_str().unwrap(), ":ytwatchlater"]).0;
    assert!(!with_cookies(&program));
    std::fs::write(&cookies, "PREF").unwrap();
    assert!(!with_cookies(&program));
    std::fs::write(&cookies, "LOGIN_INFO").unwrap();
    assert!(with_cookies(&program));
    assert!(!sh(&program, &[":ytwatchlater", "--cookies"]).0);

    assert_eq!(sh(&install(NIGHTLY), &["--version"]), (true, "2026.12.22.232701\n".into()));

    fake.set(|b| (b.yt_dlp, b.youtube) = ("2026.12.20".into(), false));
    let program = install(YT_DLP);
    assert_eq!(sh(&program, &["--version"]), (true, "2026.12.20\n".into()));
    assert!(!sh(&program, &["--", video]).0);

    fake.set(|b| b.starts = false);
    assert!(!sh(&install(YT_DLP), &["--version"]).0);
}

#[test]
fn an_old_release_can_still_be_fetched() {
    let fake = Fake::start("127.0.0.1:0");
    let old = latest(&fake.url(), YT_DLP).unwrap();
    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    assert_eq!(latest(&fake.url(), YT_DLP).unwrap().published_at, 1_797_724_800);
    let dir = tempfile::tempdir().unwrap();
    fetch(&old.assets[0], &dir.path().join("x"), &|| false, &mut |_, _| {}).unwrap();
}

#[test]
fn the_fake_ffmpeg_and_quickjs_answer() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let packed = download(&fake, FFMPEG, "ffmpeg-master-latest-linux64-gpl.tar.xz");
    let mut tar = tar::Archive::new(lzma_rust2::XzReader::new(Cursor::new(packed), true));
    tar.unpack(dir.path()).unwrap();
    let folder = dir.path().join("ffmpeg-master-latest-linux64-gpl");
    assert!(folder.join("LICENSE.txt").is_file() && folder.join("bin/ffplay").is_file());
    for name in ["ffmpeg", "ffprobe"] {
        let program = folder.join("bin").join(name);
        assert_eq!(sh(&program, &["-version"]), (true, "ffmpeg version fake\n".into()));
        let out = dir.path().join("tone.opus");
        assert!(sh(&program, &["-i", "sine=duration=1", out.to_str().unwrap()]).0);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "x");
        std::fs::remove_file(&out).unwrap();
    }
    let script = dir.path().join("qjs");
    std::fs::write(&script, download(&fake, QUICKJS, "qjs-linux-x86_64")).unwrap();
    assert_eq!(sh(&script, &["test.js"]), (true, "42\n".into()));
}

fn tools(fake: &Fake, dir: &Path) -> Tools {
    Tools::new(dir.join("tools"), fake.url(), Some("".into()), None)
}

fn install(t: &Tools, tool: Tool) -> Release {
    let release = t.latest(tool, Channel::Stable, &|| false).unwrap();
    t.install(tool, &release, &|| false, &mut |_, _| {}).unwrap();
    release
}

/// The names in a folder, none if it does not exist.
fn inside(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut names: Vec<_> =
        entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

fn program() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", _) => "yt-dlp_macos",
        (_, "aarch64") => "yt-dlp_linux_aarch64",
        _ => "yt-dlp_linux",
    }
}

#[test]
fn every_tool_is_installed_checked_and_replaced() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let mut versions = std::collections::HashMap::new();
    // On macOS, FFmpeg has to come from the system.
    let all =
        if cfg!(target_os = "linux") { &Tool::ALL[..] } else { &[Tool::YtDlp, Tool::Quickjs] };
    for tool in all {
        versions.insert(*tool, install(&t, *tool).version);
    }
    if cfg!(target_os = "linux") {
        let set = t.toolbox(&|x| versions.get(&x).cloned()).unwrap();
        for tool in Tool::ALL {
            check::basic(tool, &set, &|| false).unwrap();
        }
        check::youtube(&set, None, &|| false).unwrap();
    }

    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    install(&t, Tool::YtDlp);
    let folder = |v: &str| dir.path().join("tools/yt_dlp").join(v).exists();
    assert!(folder("2026.12.12") && folder("2026.12.20"));
    t.keep(Tool::YtDlp, &["2026.12.20"]);
    assert!(!folder("2026.12.12") && folder("2026.12.20"));
    t.remove().unwrap();
    assert!(!dir.path().join("tools").exists());
    t.remove().unwrap();
}

/// What a test on every system can check: yt-dlp with a system FFmpeg.
#[test]
fn the_tools_of_this_system_are_checked() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let system = system_ffmpeg(dir.path(), 0o755);
    let t = Tools::new(dir.path().join("tools"), fake.url(), Some(system.clone().into()), None);
    assert!(t.system_ffmpeg());
    assert_eq!(t.needed(), [Tool::YtDlp, Tool::Quickjs]);
    let yt_dlp = install(&t, Tool::YtDlp).version;
    let quickjs = install(&t, Tool::Quickjs).version;
    let version = |tool| match tool {
        Tool::YtDlp => Some(yt_dlp.clone()),
        Tool::Quickjs => Some(quickjs.clone()),
        Tool::Ffmpeg => None,
    };
    let set = t.toolbox(&version).unwrap();
    assert_eq!((&set.ffmpeg, &set.ffprobe), (&system.join("ffmpeg"), &system.join("ffprobe")));
    for tool in Tool::ALL {
        check::basic(tool, &set, &|| false).unwrap();
    }
    check::youtube(&set, None, &|| false).unwrap();
    assert_eq!(inside(&set.home), [""; 0]);
    assert!(matches!(check::youtube(&set, None, &|| true), Err(ToolError::Cancelled)));
}

/// A folder with scripts called `ffmpeg` and `ffprobe`.
fn system_ffmpeg(dir: &Path, mode: u32) -> std::path::PathBuf {
    let folder = dir.join("system");
    std::fs::create_dir(&folder).unwrap();
    for name in ["ffmpeg", "ffprobe"] {
        script(
            &folder.join(name),
            "for a in \"$@\"; do last=$a; done\n[ \"$last\" = -version ] || printf x > \"$last\"",
            mode,
        );
    }
    folder
}

fn script(path: &Path, body: &str, mode: u32) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

#[test]
fn files_that_cannot_run_are_not_the_ffmpeg_of_the_system() {
    let dir = tempfile::tempdir().unwrap();
    let system = system_ffmpeg(dir.path(), 0o644);
    let t = Tools::new(dir.path().join("tools"), String::new(), Some(system.into()), None);
    assert!(!t.system_ffmpeg());
    assert_eq!(t.needed(), Tool::ALL);
    assert!(matches!(t.toolbox(&|_| None), Err(ToolError::Test(_))));
}

#[test]
fn the_ffmpeg_of_the_system_can_come_and_go() {
    let dir = tempfile::tempdir().unwrap();
    let system = system_ffmpeg(dir.path(), 0o755);
    let t = Tools::new(dir.path().join("tools"), String::new(), Some(system.clone().into()), None);
    assert!(t.system_ffmpeg() && !t.needed().contains(&Tool::Ffmpeg));
    std::fs::rename(&system, dir.path().join("elsewhere")).unwrap();
    assert!(!t.system_ffmpeg() && t.needed().contains(&Tool::Ffmpeg));
    std::fs::rename(dir.path().join("elsewhere"), &system).unwrap();
    assert!(t.system_ffmpeg() && !t.needed().contains(&Tool::Ffmpeg));
}

#[test]
fn a_failed_installation_leaves_nothing() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    fake.set(|b| b.corrupt = true);
    let release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    assert!(t.install(Tool::YtDlp, &release, &|| false, &mut |_, _| {}).is_err());
    assert_eq!(inside(&dir.path().join("tools/yt_dlp")), [""; 0]);
    assert_eq!(inside(&dir.path().join("tools")), ["yt_dlp"]);
}

#[test]
fn a_cancelled_installation_leaves_nothing() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    // After the download and the unpacking, just before the version would appear.
    let unpacked = dir.path().join("tools/new/out").join(program());
    let e = t.install(Tool::YtDlp, &release, &|| unpacked.exists(), &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Cancelled), "{e}");
    assert_eq!(inside(&dir.path().join("tools/yt_dlp")), [""; 0]);
    assert_eq!(inside(&dir.path().join("tools")), ["yt_dlp"]);
}

#[test]
fn what_a_crash_left_does_not_disturb() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let new = dir.path().join("tools/new");
    std::fs::create_dir_all(new.join("out")).unwrap();
    std::fs::write(new.join("out").join(program()), "half").unwrap();
    // A version that misses its program.
    let version = dir.path().join("tools/yt_dlp/2026.12.12");
    std::fs::create_dir_all(version.join("_internal")).unwrap();
    std::fs::write(version.join("_internal/old"), "").unwrap();
    install(&t, Tool::YtDlp);
    assert_eq!(inside(&version), ["_internal", program()]);
    assert_eq!(inside(&version.join("_internal")), ["base_library.txt"]);
    assert!(!new.exists());
    // Installing what is there already also clears leftovers.
    std::fs::create_dir_all(new.join("out")).unwrap();
    let requests = fake.requests();
    install(&t, Tool::YtDlp);
    assert!(!new.exists());
    assert_eq!(fake.requests(), requests + 1);
}

#[test]
fn nothing_is_downloaded_without_space() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let mut release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    for asset in &mut release.assets {
        asset.size = u64::MAX;
    }
    let e = t.install(Tool::YtDlp, &release, &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::NoRoom { needed, free } if needed > free), "{e:?}");
    assert_eq!(fake.requests(), 1);
}

#[test]
fn the_unpacker_tells_why_it_failed() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let unpacker = dir.path().join("unpacker");
    let t =
        Tools::new(dir.path().join("tools"), fake.url(), Some("".into()), Some(unpacker.clone()));
    let release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    let why = |body: &str| {
        script(&unpacker, body, 0o755);
        t.install(Tool::YtDlp, &release, &|| false, &mut |_, _| {}).unwrap_err()
    };
    // Without memory, Rust says so and ends itself with a signal.
    let aborted = "echo 'memory allocation of 268435456 bytes failed' >&2; kill -ABRT $$";
    for body in ["kill -KILL $$", "kill -TERM $$", aborted] {
        let e = why(body);
        assert!(e.code() == "memory" && !e.is_damage(), "{body}: {e}");
    }
    let e = why("kill -SEGV $$");
    assert!(
        matches!(&e, ToolError::Archive(w) if w.contains("perhaps") && w.contains("memory")),
        "{e}"
    );
    let e = why("echo 'the disk is full' >&2; exit 1");
    assert!(matches!(e, ToolError::DiskFull), "{e}");
    let e = why("echo noise >&2; echo 'the archive is not as expected: bad entry' >&2; exit 1");
    assert!(matches!(&e, ToolError::Archive(w) if w == "bad entry"), "{e}");
    assert_eq!(e.to_string(), "the archive is not as expected: bad entry");
    let e = why("echo 'Permission denied (os error 13)' >&2; exit 1");
    assert!(matches!(e, ToolError::Io(_)), "{e:?}");
    assert_eq!(e.to_string(), "Permission denied (os error 13)");
    let e = why("echo boom >&2; exit 101");
    assert!(matches!(&e, ToolError::Archive(w) if w.contains("boom")), "{e}");
    let e = why("exit 0");
    assert!(matches!(&e, ToolError::Archive(w) if w.contains("is missing")), "{e}");
    // A program that the archive did not mark as one.
    let body = format!(
        "[ $1 = unpack ] && mkdir -p $3/_internal && : > $3/_internal/x && : > $3/{}",
        program()
    );
    script(&unpacker, &body, 0o755);
    t.install(Tool::YtDlp, &release, &|| false, &mut |_, _| {}).unwrap();
    let made = dir.path().join("tools/yt_dlp/2026.12.12").join(program());
    assert_eq!(made.metadata().unwrap().permissions().mode() & 0o777, 0o755);
}

#[test]
fn a_relative_folder_gives_absolute_paths() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    // From the current folder up to the root, and down again.
    let mut root: std::path::PathBuf =
        std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
    root.push(dir.path().strip_prefix("/").unwrap().join("tools"));
    assert!(root.is_relative());
    let system = system_ffmpeg(dir.path(), 0o755);
    let t = Tools::new(root, fake.url(), Some(system.into()), None);
    let yt_dlp = install(&t, Tool::YtDlp).version;
    let quickjs = install(&t, Tool::Quickjs).version;
    let set = t
        .toolbox(&|x| Some(if x == Tool::YtDlp { yt_dlp.clone() } else { quickjs.clone() }))
        .unwrap();
    assert!(set.yt_dlp.is_absolute() && set.quickjs.is_absolute() && set.home.is_absolute());
    check::basic(Tool::YtDlp, &set, &|| false).unwrap();
}

#[test]
fn a_version_that_is_not_a_folder_name_is_refused() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let outside = dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join(program()), "").unwrap();
    std::fs::write(outside.join("precious"), "").unwrap();
    let release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    for version in ["..", ".", "", "../../outside", outside.to_str().unwrap()] {
        let bad = Release { version: version.into(), ..release.clone() };
        let result = t.install(Tool::YtDlp, &bad, &|| false, &mut |_, _| {});
        assert!(result.is_err(), "{version}");
        assert!(t.toolbox(&|_| Some(version.into())).is_err(), "{version}");
    }
    assert_eq!(inside(&outside), ["precious", program()]);
}

#[test]
fn nothing_outside_the_folder_is_deleted() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(outside.join("2026.12.12")).unwrap();
    std::fs::write(outside.join("2026.12.12/precious"), "").unwrap();
    let root = dir.path().join("tools");
    std::fs::create_dir_all(root.join("yt_dlp")).unwrap();
    // A link among the versions, and a link instead of the folder of a tool.
    symlink(&outside, root.join("yt_dlp/link")).unwrap();
    symlink(&outside, root.join("quickjs")).unwrap();
    t.keep(Tool::YtDlp, &[]);
    t.keep(Tool::Quickjs, &[]);
    assert_eq!(inside(&root.join("yt_dlp")), [""; 0]);
    let release = t.latest(Tool::Quickjs, Channel::Stable, &|| false).unwrap();
    let release = Release { version: "2026.12.12".into(), ..release };
    assert!(t.install(Tool::Quickjs, &release, &|| false, &mut |_, _| {}).is_err());
    t.remove().unwrap();
    assert!(!root.exists());
    assert_eq!(inside(&outside.join("2026.12.12")), ["precious"]);
}

#[test]
fn tools_and_channels_are_written_as_their_names() {
    let versions = std::collections::BTreeMap::from(Tool::ALL.map(|t| (t, 1)));
    let json = serde_json::to_string(&versions).unwrap();
    assert_eq!(json, r#"{"yt_dlp":1,"ffmpeg":1,"quickjs":1}"#);
    assert_eq!(
        serde_json::from_str::<std::collections::BTreeMap<Tool, i32>>(&json).unwrap(),
        versions
    );
    for tool in Tool::ALL {
        assert_eq!(serde_json::to_value(tool).unwrap(), tool.name());
    }
    assert_eq!(serde_json::to_value(Channel::default()).unwrap(), "stable");
    assert_eq!(serde_json::to_value(Channel::Nightly).unwrap(), "nightly");
}

/// Whether `install` downloads and replaces a version after `damage`.
fn repairs(tool: Tool, damage: impl FnOnce(&Path)) {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let version = install(&t, tool).version;
    let folder = dir.path().join("tools").join(tool.name()).join(&version);
    let whole = inside(&folder);
    damage(&folder);
    let set = |x| Some(if x == tool { version.clone() } else { "none".into() });
    assert!(t.toolbox(&set).is_err());
    let before = fake.requests();
    install(&t, tool);
    assert!(fake.requests() > before + 1, "nothing was downloaded");
    assert_eq!(inside(&folder), whole);
    assert!(!dir.path().join("tools/trash").exists());
}

#[test]
fn a_version_of_yt_dlp_without_its_folder_is_replaced() {
    repairs(Tool::YtDlp, |v| std::fs::remove_dir_all(v.join("_internal")).unwrap());
    repairs(Tool::YtDlp, |v| std::fs::remove_file(v.join("_internal/base_library.txt")).unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn a_version_of_ffmpeg_without_ffprobe_is_replaced() {
    repairs(Tool::Ffmpeg, |v| std::fs::remove_file(v.join("ffprobe")).unwrap());
}

#[test]
fn an_archive_that_lacks_a_part_is_not_installed() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let unpacker = dir.path().join("unpacker");
    script(&unpacker, &format!("mkdir $3 && : > $3/{}", program()), 0o755);
    let t = Tools::new(dir.path().join("tools"), fake.url(), Some("".into()), Some(unpacker));
    let release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    let e = t.install(Tool::YtDlp, &release, &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(&e, ToolError::Archive(w) if w.contains("_internal")), "{e}");
    assert_eq!(inside(&dir.path().join("tools/yt_dlp")), [""; 0]);
}

/// A folder inside `version` whose content cannot be deleted, except by root.
fn lock(version: &Path) -> std::path::PathBuf {
    let folder = version.join("_internal");
    std::fs::set_permissions(&folder, Permissions::from_mode(0o555)).unwrap();
    folder
}

/// Lets the temporary folder be deleted, wherever the locked folder has moved to.
fn unlock(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            std::fs::set_permissions(entry.path(), Permissions::from_mode(0o755)).unwrap();
            unlock(&entry.path());
        }
    }
}

#[test]
fn a_version_goes_away_at_once() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let version = dir.path().join("tools/yt_dlp").join(install(&t, Tool::YtDlp).version);
    lock(&version);
    t.keep(Tool::YtDlp, &[]);
    assert!(!version.exists(), "half a version is left");
    unlock(dir.path());
    t.tidy();
    assert!(!dir.path().join("tools/trash").exists());

    install(&t, Tool::YtDlp);
    lock(&version);
    // It may fail, but the tool is gone all the same.
    let _ = t.remove();
    assert!(!dir.path().join("tools/yt_dlp").exists(), "half a tool is left");
    unlock(dir.path());
    t.remove().unwrap();
    assert!(!dir.path().join("tools").exists());
}

#[test]
fn leftovers_are_cleared() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let root = dir.path().join("tools");
    t.tidy();
    assert!(!root.exists());
    let version = install(&t, Tool::YtDlp).version;
    let leave = || {
        for folder in ["new/out", "trash/0/_internal"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
    };
    leave();
    t.tidy();
    assert_eq!(inside(&root), ["yt_dlp"]);
    assert_eq!(inside(&root.join("yt_dlp")), [version]);
    leave();
    install(&t, Tool::YtDlp);
    assert_eq!(inside(&root), ["yt_dlp"]);
}

#[test]
fn a_linked_trash_leads_nowhere() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let outside = dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("precious"), "").unwrap();
    let version = dir.path().join("tools/yt_dlp").join(install(&t, Tool::YtDlp).version);
    symlink(&outside, dir.path().join("tools/trash")).unwrap();
    t.keep(Tool::YtDlp, &[]);
    assert!(!version.exists());
    symlink(&outside, dir.path().join("tools/trash")).unwrap();
    t.tidy();
    assert_eq!(inside(&outside), ["precious"]);
}

#[test]
fn nothing_is_deleted_while_a_tool_is_installed() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = &tools(&fake, dir.path());
    for delete in [(|t| t.keep(Tool::Quickjs, &[])) as fn(&Tools), |t| t.remove().unwrap()] {
        let release = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
        let (inside_tx, inside_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let (done_tx, done_rx) = channel();
        std::thread::scope(|s| {
            s.spawn(move || {
                let mut first = true;
                let mut wait = |_, _| {
                    if std::mem::take(&mut first) {
                        inside_tx.send(()).unwrap();
                        let _ = go_rx.recv_timeout(Duration::from_secs(20));
                    }
                };
                t.install(Tool::YtDlp, &release, &|| false, &mut wait).unwrap();
            });
            inside_rx.recv_timeout(Duration::from_secs(20)).unwrap();
            s.spawn(move || {
                delete(t);
                done_tx.send(()).unwrap();
            });
            let early = done_rx.recv_timeout(Duration::from_millis(300));
            go_tx.send(()).unwrap();
            assert!(early.is_err(), "it did not wait");
            done_rx.recv_timeout(Duration::from_secs(20)).unwrap();
        });
        t.remove().unwrap();
    }
}

#[test]
fn youtube_needs_quickjs() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let system = system_ffmpeg(dir.path(), 0o755);
    let t = Tools::new(dir.path().join("tools"), fake.url(), Some(system.into()), None);
    let quickjs = install(&t, Tool::Quickjs).version;
    let check = |version: &str, warning: &str| {
        fake.set(|b| (b.yt_dlp, b.warning) = (version.into(), Some(warning.into())));
        let yt_dlp = install(&t, Tool::YtDlp).version;
        let version = |x| Some(if x == Tool::YtDlp { yt_dlp.clone() } else { quickjs.clone() });
        check::youtube(&t.toolbox(&version).unwrap(), None, &|| false)
    };
    for (i, warning) in [
        "[youtube] x: Signature solving failed: Some formats may be missing",
        "[youtube] x: n challenge solving failed: Some formats may be missing",
        "[youtube] [jsc] Error solving n challenge request using \"quickjs\" provider",
        "[youtube] No supported JavaScript runtime could be found",
    ]
    .iter()
    .enumerate()
    {
        let e = check(&format!("2026.12.2{i}"), warning).unwrap_err();
        assert!(matches!(&e, ToolError::Test(w) if w.contains("QuickJS")), "{warning}: {e}");
    }
    // What yt-dlp really writes when a signal has ended QuickJS.
    for (version, signal) in [("2026.12.24", "-9"), ("2026.12.25", "-15")] {
        let e = check(version, &QUICKJS_KILLED.replace("-9", signal)).unwrap_err();
        assert_eq!(e.code(), "memory", "{signal}: {e}");
    }
    check("2026.12.29", "[youtube] x: Some formats are missing for another reason").unwrap();
}

/// Nothing that has to do with memory speaks against a tool or against YouTube.
#[test]
fn too_little_memory_is_told_before_it_hurts() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let memory = |left| set_memory(dir.path(), left);
    let system = system_ffmpeg(dir.path(), 0o755);
    let t = Tools::new(dir.path().join("tools"), fake.url(), Some(system.into()), None)
        .with_memory(memory(1000));
    let (yt_dlp, quickjs) = (install(&t, Tool::YtDlp).version, install(&t, Tool::Quickjs).version);
    let version = |x| Some(if x == Tool::YtDlp { yt_dlp.clone() } else { quickjs.clone() });
    let set = t.toolbox(&version).unwrap();

    // Enough for all that the tools need, except for YouTube.
    memory(413);
    let e = check::youtube(&set, None, &|| false).unwrap_err();
    let text = "there is not enough memory: 414 MB have to be free, and there are 413 MB";
    assert_eq!((e.code(), e.to_string().as_str()), ("memory", text));
    check::basic(Tool::YtDlp, &set, &|| false).unwrap();
    memory(414);
    check::youtube(&set, None, &|| false).unwrap();

    // It was enough at the start.
    let file = dir.path().join("proc/meminfo");
    let take = format!("echo 'MemAvailable: 1024 kB' > {}; sleep 60", file.display());
    script(&set.yt_dlp, &take, 0o755);
    let start = Instant::now();
    for youtube in [true, false] {
        memory(1000);
        let result = if youtube {
            check::youtube(&set, None, &|| false)
        } else {
            check::basic(Tool::YtDlp, &set, &|| false)
        };
        let e = result.unwrap_err();
        assert!(e.code() == "memory" && !e.is_damage(), "{e:?}");
    }
    assert!(start.elapsed() < Duration::from_secs(10));

    // The kernel was faster.
    memory(1000);
    script(&set.yt_dlp, "kill -KILL $$", 0o755);
    assert_eq!(check::youtube(&set, None, &|| false).unwrap_err().code(), "memory");
    // yt-dlp can also give up after it has lost QuickJS.
    script(&set.yt_dlp, &format!("echo 'WARNING: {QUICKJS_KILLED}' >&2; exit 1"), 0o755);
    assert_eq!(check::youtube(&set, None, &|| false).unwrap_err().code(), "memory");
}

#[cfg(target_os = "linux")]
#[test]
fn ffmpeg_is_not_even_downloaded_without_memory() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path()).with_memory(set_memory(dir.path(), 320));
    let release = t.latest(Tool::Ffmpeg, Channel::Stable, &|| false).unwrap();
    let requests = fake.requests();
    let wanted = [(Tool::Ffmpeg, release.clone())];
    for result in [
        t.prepare(&wanted, &|| false),
        t.room_for(Tool::Ffmpeg, &release, &|| false),
        t.install(Tool::Ffmpeg, &release, &|| false, &mut |_, _| {}),
    ] {
        assert_eq!(result.unwrap_err().code(), "memory");
    }
    assert_eq!(fake.requests(), requests);
    // Something else takes it during the download.
    set_memory(dir.path(), 321);
    let mut less = |_, _| drop(set_memory(dir.path(), 300));
    let e = t.install(Tool::Ffmpeg, &release, &|| false, &mut less).unwrap_err();
    assert!(e.code() == "memory" && fake.requests() > requests, "{e}");
    assert_eq!(inside(&dir.path().join("tools/ffmpeg")), [""; 0]);
    // The others are small.
    install(&t, Tool::YtDlp);
}

#[test]
fn problems_are_found_before_downloading() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let latest = |tool| (tool, t.latest(tool, Channel::Stable, &|| false).unwrap());
    let mut wanted = vec![latest(Tool::YtDlp), latest(Tool::Quickjs)];
    let requests = fake.requests();
    t.prepare(&wanted, &|| false).unwrap();
    assert_eq!(inside(&t.home()), [""; 0]);
    assert!(matches!(t.prepare(&wanted, &|| true), Err(ToolError::Cancelled)));
    // Each one alone would fit.
    let stat = rustix::fs::statvfs(dir.path()).unwrap();
    let size = (stat.f_bavail * stat.f_frsize - (500 << 20)) / 6 * 3 / 4;
    for asset in wanted.iter_mut().flat_map(|(_, release)| &mut release.assets) {
        asset.size = size;
    }
    t.room_for(Tool::YtDlp, &wanted[0].1, &|| false).unwrap();
    let e = t.prepare(&wanted, &|| false).unwrap_err();
    assert!(matches!(e, ToolError::NoRoom { needed, free } if needed > free), "{e:?}");
    assert_eq!((e.code(), fake.requests()), ("disk_full", requests));
    // What is there already needs no space.
    install(&t, Tool::YtDlp);
    t.prepare(&wanted[..1], &|| false).unwrap();
}

/// A folder where programs cannot run, if this computer has one that anybody can write to. Docker
/// has one.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_that_allows_no_programs_is_found_before_downloading() {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap();
    let Some(dir) = ["/dev/shm", "/run/lock"].into_iter().find_map(|folder| {
        let line = mounts.lines().find(|l| l.split(' ').nth(1) == Some(folder))?;
        line.contains("noexec").then(|| tempfile::tempdir_in(folder).ok())?
    }) else {
        return eprintln!("not tested: every folder allows programs");
    };
    let fake = Fake::start("127.0.0.1:0");
    let t = tools(&fake, dir.path());
    let wanted = [(Tool::YtDlp, t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap())];
    let e = t.prepare(&wanted, &|| false).unwrap_err();
    assert!(matches!(e, ToolError::NotExecutable), "{e:?}");
    assert_eq!(fake.requests(), 1);
}

#[test]
fn youtube_accepts_only_cookies_with_a_session() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let system = system_ffmpeg(dir.path(), 0o755);
    let t = Tools::new(dir.path().join("tools"), fake.url(), Some(system.into()), None);
    let yt_dlp = install(&t, Tool::YtDlp).version;
    let quickjs = install(&t, Tool::Quickjs).version;
    let version = |x| Some(if x == Tool::YtDlp { yt_dlp.clone() } else { quickjs.clone() });
    let set = t.toolbox(&version).unwrap();
    let cookies = Cookies::new(dir.path().join("cookies.txt"));
    let check = |name: &str| {
        cookies.save(&format!(".youtube.com\tTRUE\t/\tTRUE\t0\t{name}\tv\n")).unwrap();
        let copy = cookies.copy_for(Site::Youtube, &set.home).unwrap().unwrap();
        check::youtube_login(&set, &copy, &|| false)
    };
    assert!(check("LOGIN_INFO").unwrap());
    assert!(!check("PREF").unwrap());
    let copy = cookies.copy_for(Site::Youtube, &set.home).unwrap().unwrap();
    std::fs::remove_file(copy.path()).unwrap();
    assert!(!check::youtube_login(&set, &copy, &|| false).unwrap());
    drop(copy);
    assert_eq!(inside(&set.home), [""; 0]);
}

#[test]
fn only_a_known_refusal_speaks_against_the_cookies() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let set = toolbox(&fake, dir.path());
    let cookies = Cookies::new(dir.path().join("cookies.txt"));
    cookies.save(".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tv\n").unwrap();
    let copy = cookies.copy_for(Site::Youtube, &set.home).unwrap().unwrap();
    let says = |text: &str, status: i32| {
        script(&set.yt_dlp, &format!("echo '{text}' >&2; echo later >&2; exit {status}"), 0o755);
        check::youtube_login(&set, &copy, &|| false)
    };
    // Whatever comes after them, and even if yt-dlp goes on.
    for text in ["ERROR: Login details are needed to", "The cookies are no longer VALID. They"] {
        assert!(!says(text, 1).unwrap(), "{text}");
        assert!(!says(text, 0).unwrap(), "{text}");
    }
    for text in ["ERROR: The playlist does not exist.", "ERROR: login required"] {
        assert!(!says(text, 1).unwrap(), "{text}");
        assert!(says(text, 0).unwrap(), "{text}");
    }
    let e = says("ERROR: HTTP Error 429: top-secret", 1).unwrap_err();
    assert!(matches!(&e, ToolError::Test(w) if !w.contains("secret") && !w.contains("later")));
    let e = says("invalid Netscape format cookies file: top-secret", 1).unwrap_err();
    assert_eq!(e.to_string(), "the test failed: yt-dlp could not read the cookies");
    let e = check::youtube_login(&set, &copy, &|| true).unwrap_err();
    assert!(matches!(e, ToolError::Cancelled));
}

fn toolbox(fake: &Fake, dir: &Path) -> Toolbox {
    let system = system_ffmpeg(dir, 0o755);
    let t = Tools::new(dir.join("tools"), fake.url(), Some(system.into()), None);
    let yt_dlp = install(&t, Tool::YtDlp).version;
    let quickjs = install(&t, Tool::Quickjs).version;
    t.toolbox(&|x| Some(if x == Tool::YtDlp { yt_dlp.clone() } else { quickjs.clone() })).unwrap()
}

/// Nothing of the machine or of the Internet changes what yt-dlp does.
#[test]
fn yt_dlp_loads_nothing_foreign() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let set = toolbox(&fake, dir.path());
    let cookies = Cookies::new(dir.path().join("cookies.txt"));
    cookies.save(".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tv\n").unwrap();
    script(&set.yt_dlp, "printf '%s\\n' \"$@\" > args; echo opus", 0o755);
    let args = || {
        let file = set.home.join("args");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        text
    };
    let quickjs = format!("quickjs:{}", set.quickjs.display());
    // The engine comes after turning off all others.
    let first = [
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-remote-components",
        "--no-js-runtimes",
        "--js-runtimes",
        &quickjs,
    ];
    let runs: [(&str, &dyn Fn()); 3] = [
        ("--version", &|| check::basic(Tool::YtDlp, &set, &|| false).unwrap()),
        ("youtube.com/watch", &|| check::youtube(&set, None, &|| false).unwrap()),
        (":ytwatchlater", &|| {
            let copy = cookies.copy_for(Site::Youtube, &set.home).unwrap().unwrap();
            check::youtube_login(&set, &copy, &|| false).unwrap();
        }),
    ];
    for (what, run) in runs {
        run();
        let args = args();
        assert!(args.contains(what), "{args}");
        assert_eq!(args.lines().take(first.len()).collect::<Vec<_>>(), first, "{what}");
    }
}

#[test]
fn only_a_failure_of_the_tool_is_damage() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let set = toolbox(&fake, dir.path());
    let check = |tool| check::basic(tool, &set, &|| false).unwrap_err();
    let tools = [(Tool::YtDlp, &set.yt_dlp), (Tool::Quickjs, &set.quickjs)];
    for (tool, program) in tools.into_iter().chain([(Tool::Ffmpeg, &set.ffmpeg)]) {
        for text in ["No space left on device", "Disk quota exceeded", "Disc quota exceeded"] {
            script(program, &format!("echo 'Cannot write: {text}' >&2; exit 1"), 0o755);
            assert!(matches!(check(tool), ToolError::DiskFull), "{tool:?}: {text}");
        }
        script(program, "kill -KILL $$", 0o755);
        let e = check(tool);
        assert!(matches!(e, ToolError::Killed) && !e.is_damage(), "{e:?}");
        script(program, "kill -SEGV $$", 0o755);
        assert!(check(tool).is_damage());
        script(program, "exit 1", 0o755);
        assert!(check(tool).is_damage());
        script(program, "exit 0", 0o755);
        assert!(check(tool).is_damage());
        // In a folder that allows programs, only this file is wrong.
        script(program, "exit 0", 0o644);
        assert!(check(tool).is_damage());
        // Of another platform, for example: its loader is not there.
        std::fs::write(program, "#!/not/there\n").unwrap();
        std::fs::set_permissions(program, Permissions::from_mode(0o755)).unwrap();
        assert!(check(tool).is_damage());
    }
    // Where nothing can be written, nothing is said about the tools.
    std::fs::create_dir(set.home.join("probe")).unwrap();
    for tool in Tool::ALL {
        let e = check(tool);
        assert!(matches!(e, ToolError::Io(_)) && !e.is_damage(), "{e:?}");
    }
    assert!(!ToolError::TimedOut.is_damage() && !ToolError::NotExecutable.is_damage());
}

#[test]
fn one_version_is_deleted_and_room_is_looked_for() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let old = install(&t, Tool::YtDlp);
    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    let new = install(&t, Tool::YtDlp);
    t.room_for(Tool::YtDlp, &new, &|| false).unwrap();
    t.delete(Tool::YtDlp, &old.version).unwrap();
    t.delete(Tool::YtDlp, &old.version).unwrap();
    assert!(t.delete(Tool::YtDlp, "..").is_err());
    assert_eq!(inside(&dir.path().join("tools/yt_dlp")), ["2026.12.20"]);
    fake.set(|b| b.huge = true);
    let huge = t.latest(Tool::YtDlp, Channel::Stable, &|| false).unwrap();
    let e = t.room_for(Tool::YtDlp, &huge, &|| false).unwrap_err();
    assert!(matches!(e, ToolError::NoRoom { needed, free } if needed > free), "{e:?}");
}

#[test]
fn asking_for_a_release_can_be_cancelled() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", silent.local_addr().unwrap());
    let t = Tools::new("unused".into(), url, Some("".into()), None);
    let start = Instant::now();
    let cancelled = || start.elapsed() > Duration::from_millis(300);
    let e = t.latest(Tool::YtDlp, Channel::Stable, &cancelled).unwrap_err();
    assert!(matches!(e, ToolError::Cancelled));
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(matches!(t.latest(Tool::YtDlp, Channel::Stable, &|| true), Err(ToolError::Cancelled)));
}

/// What a full disk does to the trash: it cannot be made. A file in its place has the same effect.
fn block_trash(root: &Path) {
    std::fs::write(root.join("trash"), "").unwrap();
}

#[test]
fn versions_are_deleted_without_a_trash() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let root = dir.path().join("tools");
    install(&t, Tool::YtDlp);
    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    install(&t, Tool::YtDlp);
    block_trash(&root);
    t.keep(Tool::YtDlp, &["2026.12.20"]);
    assert_eq!(inside(&root.join("yt_dlp")), ["2026.12.20"]);
    install(&t, Tool::Quickjs);
    block_trash(&root);
    t.remove().unwrap();
    assert!(!root.exists());
}

#[test]
fn programs_go_first_when_deleting_in_place() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let root = dir.path().join("tools");
    let yt_dlp = root.join("yt_dlp").join(install(&t, Tool::YtDlp).version);
    let quickjs = root.join("quickjs").join(install(&t, Tool::Quickjs).version);
    let ffmpeg = root.join("ffmpeg/2026-12-12");
    std::fs::create_dir_all(ffmpeg.join("_internal")).unwrap();
    for file in ["ffmpeg", "ffprobe", "_internal/x"] {
        std::fs::write(ffmpeg.join(file), "").unwrap();
    }
    // Deleting stops at these folders, as it could stop anywhere.
    lock(&yt_dlp);
    lock(&ffmpeg);
    block_trash(&root);
    t.keep(Tool::Ffmpeg, &[]);
    assert!(!ffmpeg.join("ffmpeg").exists() && !ffmpeg.join("ffprobe").exists());
    block_trash(&root);
    // It may fail, but it goes on with the other tools.
    let _ = t.remove();
    assert!(!yt_dlp.join(program()).exists());
    assert!(!quickjs.exists());
    unlock(dir.path());
    t.remove().unwrap();
    assert!(!root.exists());
}

#[test]
fn nothing_is_deleted_through_a_link_without_a_trash() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(outside.join("version")).unwrap();
    for file in [program(), "qjs", "version/qjs"] {
        std::fs::write(outside.join(file), "").unwrap();
    }
    let root = dir.path().join("tools");
    std::fs::create_dir_all(root.join("yt_dlp")).unwrap();
    // A link among the versions, and a link instead of the folder of a tool.
    symlink(&outside, root.join("yt_dlp/link")).unwrap();
    symlink(&outside, root.join("quickjs")).unwrap();
    block_trash(&root);
    t.keep(Tool::YtDlp, &[]);
    assert_eq!(inside(&root.join("yt_dlp")), [""; 0]);
    block_trash(&root);
    t.remove().unwrap();
    assert!(!root.exists());
    assert_eq!(inside(&outside), ["qjs", "version", program()]);
    assert_eq!(inside(&outside.join("version")), ["qjs"]);
}

#[test]
fn a_trash_that_cannot_be_emptied_does_not_stop_an_installation() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let version = dir.path().join("tools/yt_dlp").join(install(&t, Tool::YtDlp).version);
    std::fs::remove_file(version.join(program())).unwrap();
    lock(&version);
    install(&t, Tool::YtDlp);
    assert!(version.join(program()).is_file());
    unlock(dir.path());
}
