use std::io::{Cursor, Read};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use rustycast_downloads::ToolError;
use rustycast_downloads::fake::Fake;
use rustycast_downloads::release::{Asset, Release, fetch, latest};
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
    assert!(sh(&program, &["--cookies", "file", ":ytwatchlater"]).0);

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
