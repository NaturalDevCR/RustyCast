//! Releases on GitHub.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::ToolError;
use crate::process::Cancelled;

const MAX_SIZE: u64 = 400 << 20;
/// Longest time without data.
const SILENCE: Duration = Duration::from_secs(60);
/// How often a request asks whether it is cancelled.
const STEP: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// In hexadecimal, lower case.
    pub sha256: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub published_at: i64,
    pub assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    published_at: jiff::Timestamp,
    assets: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

fn is_safe(url: &str) -> bool {
    url.starts_with("https://")
}

/// A request that starts with HTTPS is never redirected to anything else.
fn agent(url: &str, seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(is_safe(url))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_redirects(3)
        .build()
        .new_agent()
}

fn failed(e: impl std::fmt::Display) -> ToolError {
    ToolError::Download(e.to_string())
}

/// The host of an address, with its port if it has one.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// What went wrong with a request, in words that help. `file` is the name of the file that was
/// asked for, if it was one.
fn refused(url: &str, file: Option<&str>, e: ureq::Error) -> ToolError {
    let host = host(url);
    failed(match (e, file) {
        // GitHub answers both when an address has asked too often.
        (ureq::Error::StatusCode(403 | 429), _) => {
            format!("{host} limits the number of requests, try again later")
        }
        // The `latest` build of FFmpeg is replaced every day and is gone meanwhile.
        (ureq::Error::StatusCode(404), Some(name)) => {
            format!("{name} is missing at the moment, try again in a few minutes")
        }
        (ureq::Error::StatusCode(code), _) => format!("{host} answered with status {code}"),
        (e, _) => format!("{host}: {e}"),
    })
}

/// Versions become names of folders.
pub(crate) fn is_version(v: &str) -> bool {
    (1..=40).contains(&v.len())
        && !v.starts_with('.')
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

/// `release` is a path like `yt-dlp/yt-dlp/releases/latest`.
pub fn latest(origin: &str, release: &str) -> Result<Release, ToolError> {
    let url = format!("{origin}/repos/{release}");
    let mut response = agent(&url, 30)
        .get(&url)
        .header("accept", "application/vnd.github+json")
        .call()
        .map_err(|e| refused(&url, None, e))?;
    let body = response.body_mut().with_config().limit(8 << 20);
    let text = body.read_to_string().map_err(|e| refused(&url, None, e))?;
    parse(origin, &text)
}

/// [`latest`] that can be given up: a server that does not answer must not hold up the caller. The
/// request ends on a thread of its own, at the latest with its time limit.
pub(crate) fn latest_unless(
    cancelled: Cancelled,
    origin: &str,
    release: &'static str,
) -> Result<Release, ToolError> {
    if cancelled() {
        return Err(ToolError::Cancelled);
    }
    let (to, answer) = sync_channel(1);
    let origin = origin.to_owned();
    std::thread::Builder::new().spawn(move || {
        let _ = to.send(latest(&origin, release));
    })?;
    loop {
        match answer.recv_timeout(STEP) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) if cancelled() => return Err(ToolError::Cancelled),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(failed("the request stopped unexpectedly"));
            }
        }
    }
}

fn parse(origin: &str, text: &str) -> Result<Release, ToolError> {
    let answer: Answer = serde_json::from_str(text)
        .map_err(|e| failed(format!("{} did not answer with a release: {e}", host(origin))))?;
    // FFmpeg replaces the same release again and again.
    let version = if answer.tag_name == "latest" {
        answer.published_at.strftime("%Y-%m-%d").to_string()
    } else {
        answer.tag_name
    };
    if !is_version(&version) {
        return Err(failed("the version has an unusual name"));
    }
    let assets = answer
        .assets
        .into_iter()
        .filter_map(|f| {
            // Without a checksum, a file cannot be trusted.
            let sha256 = f.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
            if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            if is_safe(origin) && !is_safe(&f.browser_download_url) {
                return None;
            }
            Some(Asset { name: f.name, size: f.size, sha256, url: f.browser_download_url })
        })
        .collect();
    Ok(Release { version, published_at: answer.published_at.as_second(), assets })
}

/// Downloads a file and compares it with its checksum. `to` appears only when both agree; until
/// then the content is in a file beside it. Leaves nothing behind if that fails. Gives up when
/// nothing arrives for a minute.
pub fn fetch(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ToolError> {
    if asset.size > MAX_SIZE {
        return Err(failed("the file is too large"));
    }
    fetch_within(asset, to, cancelled, progress, SILENCE)
}

/// The portable CPU runtime is larger than an individual downloader tool.
pub fn fetch_runtime(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ToolError> {
    fetch_within(asset, to, cancelled, progress, SILENCE)
}

/// `fetch` that gives up after `silence` without data.
fn fetch_within(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
    silence: Duration,
) -> Result<(), ToolError> {
    // What an earlier attempt left must not be taken for the result of this one.
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_file(to);
    let result = fetch_inner(asset, &part, cancelled, progress, silence)
        .and_then(|()| Ok(std::fs::rename(&part, to)?));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Asks for the file and sends it in blocks, the last one empty. Runs on a thread of its own, since
/// reading blocks for as long as the server is silent. The thread ends when nobody listens any more,
/// or at the latest with the time limit of the request.
fn receive(asset: Asset, limit: u64, blocks: SyncSender<Result<Vec<u8>, ToolError>>) {
    let url = &asset.url;
    let result = (|| {
        let answer = agent(url, 3600).get(url).call();
        let mut response = answer.map_err(|e| refused(url, Some(&asset.name), e))?;
        let mut body = response.body_mut().as_reader().take(limit);
        let mut buffer = vec![0; 64 << 10];
        loop {
            let n = body.read(&mut buffer).map_err(|e| failed(format!("{}: {e}", host(url))))?;
            if blocks.send(Ok(buffer[..n].to_vec())).is_err() || n == 0 {
                return Ok(());
            }
        }
    })();
    if let Err(e) = result {
        let _ = blocks.send(Err(e));
    }
}

fn fetch_inner(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
    silence: Duration,
) -> Result<(), ToolError> {
    if asset.size > 2 << 30 {
        return Err(failed("the file is too large"));
    }
    if cancelled() {
        return Err(ToolError::Cancelled);
    }
    let mut file = std::fs::File::create(to)?;
    let (blocks, arriving) = sync_channel(4);
    // One byte more than announced shows that something is wrong.
    let (wanted, limit) = (asset.clone(), asset.size + 1);
    std::thread::Builder::new().spawn(move || receive(wanted, limit, blocks))?;
    let (mut hash, mut done, mut last) = (Sha256::new(), 0, Instant::now());
    loop {
        if cancelled() {
            return Err(ToolError::Cancelled);
        }
        let block = match arriving.recv_timeout(STEP) {
            Ok(block) => block?,
            Err(RecvTimeoutError::Timeout) if last.elapsed() < silence => continue,
            Err(RecvTimeoutError::Timeout) => {
                let (seconds, host) = (silence.as_secs(), host(&asset.url));
                return Err(failed(format!("nothing arrived for {seconds} seconds from {host}")));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(failed(format!("{} stopped unexpectedly", host(&asset.url))));
            }
        };
        if block.is_empty() {
            break;
        }
        done += block.len() as u64;
        if done > asset.size {
            return Err(ToolError::Checksum);
        }
        file.write_all(&block)?;
        hash.update(&block);
        progress(done, asset.size);
        // Only the time of waiting counts, not that of writing.
        last = Instant::now();
    }
    file.sync_all()?;
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if done == asset.size && sum == asset.sha256 { Ok(()) } else { Err(ToolError::Checksum) }
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;

    use super::*;

    const CONTENT: &[u8] = b"0123456789";

    /// Serves one request with `answer` and gives the address of a file there.
    fn server(answer: impl FnOnce(&mut TcpStream) + Send + 'static) -> Asset {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            answer(&mut stream);
            // Keeps the connection open until the client goes away.
            let _ = stream.read(&mut [0]);
        });
        let sha256 = Sha256::digest(CONTENT).iter().map(|b| format!("{b:02x}")).collect();
        Asset { name: "f".into(), size: CONTENT.len() as u64, sha256, url }
    }

    fn headers(stream: &mut TcpStream) {
        let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", CONTENT.len());
        stream.write_all(head.as_bytes()).unwrap();
    }

    fn half(stream: &mut TcpStream) {
        headers(stream);
        stream.write_all(&CONTENT[..CONTENT.len() / 2]).unwrap();
    }

    /// Downloads on another thread, so that a download that hangs fails the test and does not
    /// stop it. `cancel_after` cancels that long after the start. Nothing may be left behind.
    fn end_of(
        asset: Asset,
        cancel_after: Option<Duration>,
        silence: Duration,
    ) -> (Result<(), ToolError>, Duration) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let start = Instant::now();
            let cancelled = AtomicBool::new(false);
            let result = fetch_within(
                &asset,
                &dir.path().join("f"),
                &|| {
                    let now = cancel_after.is_some_and(|after| start.elapsed() >= after);
                    cancelled.fetch_or(now, Ordering::SeqCst) || now
                },
                &mut |_, _| {},
                silence,
            );
            let taken = start.elapsed();
            let left = std::fs::read_dir(dir.path()).unwrap().count();
            tx.send((result, taken, left)).unwrap();
        });
        let (result, taken, left) =
            rx.recv_timeout(Duration::from_secs(5)).expect("the download did not end");
        assert_eq!(left, usize::from(result.is_ok()));
        (result, taken)
    }

    const LONG: Duration = Duration::from_secs(60);
    const SOON: Duration = Duration::from_millis(300);

    /// GitHub leads to other addresses. `ureq` looks at each of them like at the first.
    #[test]
    fn https_never_becomes_http() {
        let plain = || {
            server(|stream| {
                headers(stream);
                stream.write_all(CONTENT).unwrap();
            })
            .url
        };
        let e = agent("https://github.test/f", 5).get(plain()).call().unwrap_err();
        assert!(matches!(e, ureq::Error::RequireHttpsOnly(_)), "{e:?}");
        // Only the fake releases are read without it.
        agent("http://github.test/f", 5).get(plain()).call().unwrap();
    }

    #[test]
    fn a_stalled_download_can_be_cancelled() {
        for answer in [half, |_: &mut TcpStream| {}] {
            let (result, taken) = end_of(server(answer), Some(SOON), LONG);
            assert!(matches!(result, Err(ToolError::Cancelled)), "{result:?}");
            assert!(taken < SOON + Duration::from_secs(1), "{taken:?}");
        }
    }

    #[test]
    fn a_stalled_download_ends_by_itself() {
        for answer in [half, |_: &mut TcpStream| {}] {
            let (result, taken) = end_of(server(answer), None, SOON);
            let Err(ToolError::Download(why)) = result else { panic!("{result:?}") };
            assert!(why.starts_with("nothing arrived for "), "{why}");
            assert!(taken >= SOON, "{taken:?}");
        }
    }

    #[test]
    fn a_slow_download_is_not_a_stalled_one() {
        let asset = server(|stream| {
            headers(stream);
            for byte in CONTENT {
                std::thread::sleep(Duration::from_millis(100));
                stream.write_all(&[*byte]).unwrap();
            }
        });
        let (result, taken) = end_of(asset, None, Duration::from_millis(600));
        result.unwrap();
        assert!(taken >= Duration::from_secs(1), "{taken:?}");
    }

    fn answering(status: &'static str) -> Asset {
        server(move |stream| {
            let head = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
            stream.write_all(head.as_bytes()).unwrap();
        })
    }

    fn host(url: &str) -> &str {
        url.split('/').nth(2).unwrap()
    }

    fn why(result: Result<impl std::fmt::Debug, ToolError>) -> String {
        let Err(ToolError::Download(why)) = result else { panic!("{result:?}") };
        why
    }

    /// The texts of a release and of a file that are answered with `status`.
    fn both(status: &'static str) -> [(String, String); 2] {
        let asset = answering(status);
        let origin = asset.url.trim_end_matches("/f");
        let release = (why(latest(origin, "a/b/releases/latest")), host(origin).to_owned());
        let asset = answering(status);
        let host = host(&asset.url).to_owned();
        [release, (why(end_of(asset, None, LONG).0), host)]
    }

    #[test]
    fn a_limit_of_requests_is_explained() {
        for status in ["403 Forbidden", "429 Too Many Requests"] {
            for (why, host) in both(status) {
                assert_eq!(why, format!("{host} limits the number of requests, try again later"));
            }
        }
    }

    #[test]
    fn a_missing_file_may_come_back() {
        let [(release, host), (file, _)] = both("404 Not Found");
        assert_eq!(release, format!("{host} answered with status 404"));
        assert_eq!(file, "f is missing at the moment, try again in a few minutes");
    }

    #[test]
    fn other_failures_name_the_host() {
        for (why, host) in both("500 Internal Server Error") {
            assert_eq!(why, format!("{host} answered with status 500"));
        }
        // Nobody listens there.
        let origin = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let why = why(latest(&origin, "a/b/releases/latest"));
        assert!(why.starts_with(&format!("{}: ", host(&origin))), "{why}");
    }

    fn release(files: &[(&str, Option<&str>, &str)]) -> String {
        let assets: Vec<_> = files
            .iter()
            .map(|(name, digest, url)| {
                serde_json::json!({
                    "name": name, "size": 1, "digest": digest, "browser_download_url": url,
                })
            })
            .collect();
        serde_json::json!({
            "tag_name": "1.0", "published_at": "2026-12-12T00:00:00Z", "assets": assets,
        })
        .to_string()
    }

    fn names(origin: &str, text: &str) -> Vec<String> {
        parse(origin, text).unwrap().assets.into_iter().map(|a| a.name).collect()
    }

    #[test]
    fn files_without_a_whole_checksum_are_left_out() {
        let good = format!("sha256:{}", "AB".repeat(32));
        let other = format!("sha512:{}", "ab".repeat(32));
        let short = format!("sha256:{}", "ab".repeat(31));
        let letters = format!("sha256:{}", "xy".repeat(32));
        let url = "https://example.invalid/f";
        let text = release(&[
            ("good", Some(&good), url),
            ("none", None, url),
            ("empty", Some("sha256:"), url),
            ("other", Some(&other), url),
            ("short", Some(&short), url),
            ("letters", Some(&letters), url),
        ]);
        let release = parse("https://api.github.com", &text).unwrap();
        assert_eq!(release.assets.len(), 1);
        assert_eq!(release.assets[0].sha256, "ab".repeat(32));
    }

    #[test]
    fn a_safe_origin_does_not_lead_to_unsafe_files() {
        let sum = format!("sha256:{}", "ab".repeat(32));
        let text = release(&[
            ("safe", Some(&sum), "https://example.invalid/safe"),
            ("open", Some(&sum), "http://example.invalid/open"),
        ]);
        assert_eq!(names("https://api.github.com", &text), ["safe"]);
        assert_eq!(names("http://127.0.0.1:1", &text), ["safe", "open"]);
    }
}
