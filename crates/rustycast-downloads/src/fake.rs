//! Releases like those on GitHub, for tests that need no Internet. They hold harmless shell scripts
//! under the names of the real tools. Only for tests: mistakes end in a panic.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

use crate::memory::Memory;

const STABLE: &str = "2026.12.12";
const NIGHTLY: &str = "2026.12.22.232701";
/// The newest build of FFmpeg that has a date in its name.
const DATED: &str = "autobuild-2026-12-12-18-48";
const QUICKJS: &str = "v0.11.0";

/// What yt-dlp warned when the kernel had ended QuickJS, on 2026-12-26.
pub const QUICKJS_KILLED: &str = "[youtube] [jsc] Error solving n challenge request using \"quickjs\" provider: Error running QuickJS process (returncode: -9).";

/// A machine that has this many megabytes left. A script can change `proc/meminfo` in this folder.
pub fn set_memory(root: &Path, left: u64) -> Memory {
    std::fs::create_dir_all(root.join("proc")).unwrap();
    let text = format!("MemAvailable: {} kB\n", left << 10);
    std::fs::write(root.join("proc/meminfo"), text).unwrap();
    Memory::at(root)
}

/// How the releases and the programs inside them behave. Applies to each request as it arrives.
#[derive(Clone, Debug)]
pub struct Behavior {
    /// Version of the stable channel of yt-dlp.
    pub yt_dlp: String,
    /// `false`: yt-dlp fails at once.
    pub starts: bool,
    /// `false`: yt-dlp fails for YouTube.
    pub youtube: bool,
    /// Files differ in their last byte from what their checksums say.
    pub corrupt: bool,
    /// Releases say that their files are larger than any disk.
    pub huge: bool,
    /// yt-dlp warns like this about YouTube, and goes on all the same.
    pub warning: Option<String>,
}

impl Default for Behavior {
    fn default() -> Self {
        let (yt_dlp, starts, youtube) = (STABLE.into(), true, true);
        Self { yt_dlp, starts, youtube, corrupt: false, huge: false, warning: None }
    }
}

#[derive(Default)]
struct State {
    behavior: Mutex<Behavior>,
    requests: AtomicUsize,
}

/// A server on this computer. It runs until the process ends.
pub struct Fake {
    url: String,
    state: Arc<State>,
}

impl Fake {
    pub fn start(address: &str) -> Self {
        let listener = TcpListener::bind(address).expect("the fake cannot listen");
        let url = format!("http://{}", listener.local_addr().expect("the fake has no address"));
        let state = Arc::new(State::default());
        let (shared, origin) = (state.clone(), url.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (state, origin) = (shared.clone(), origin.clone());
                std::thread::spawn(move || serve(stream, &state, &origin));
            }
        });
        Self { url, state }
    }

    /// Like `http://127.0.0.1:1234`.
    pub fn url(&self) -> String {
        self.url.clone()
    }

    /// Set how yt-dlp behaves before its release is read: a later change gives another checksum.
    pub fn set(&self, change: impl FnOnce(&mut Behavior)) {
        change(&mut self.state.behavior.lock().unwrap());
    }

    pub fn requests(&self) -> usize {
        self.state.requests.load(Ordering::SeqCst)
    }
}

/// Answers one request and closes the connection. A client that goes away is not a mistake.
fn serve(mut stream: TcpStream, state: &State, origin: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    // All of the head has to be read, or closing can lose the answer.
    let (mut head, mut buffer) = (Vec::new(), [0; 1024]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(n) if n > 0 && head.len() < 64 << 10 => head.extend_from_slice(&buffer[..n]),
            _ => return,
        }
    }
    state.requests.fetch_add(1, Ordering::SeqCst);
    let head = String::from_utf8_lossy(&head);
    let mut words = head.split_whitespace();
    let path = match (words.next(), words.next()) {
        (Some("GET"), Some(path)) => path,
        _ => "",
    };
    let behavior = state.behavior.lock().unwrap().clone();
    // Like GitHub, the address of a file leads to another one that serves it.
    let (status, location, body) =
        match (answer(path, &behavior, origin), path.strip_prefix("/files/")) {
            (Some(_), Some(file)) => {
                ("302 Found", format!("location: {origin}/served/{file}\r\n"), Vec::new())
            }
            (Some(body), None) => ("200 OK", String::new(), body),
            (None, _) => ("404 Not Found", String::new(), Vec::new()),
        };
    let length = body.len();
    let head = format!(
        "HTTP/1.1 {status}\r\n{location}content-length: {length}\r\nconnection: close\r\n\r\n"
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
}

fn answer(path: &str, behavior: &Behavior, origin: &str) -> Option<Vec<u8>> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts[..] {
        ["", "repos", owner, repo, "releases", ref which @ ..] => {
            let (tag, published, version) = match (owner, repo, which) {
                ("yt-dlp", "yt-dlp", ["latest"]) => {
                    let v = behavior.yt_dlp.as_str();
                    (v, day(v), v)
                }
                ("yt-dlp", "yt-dlp-nightly-builds", ["latest"]) => (NIGHTLY, day(NIGHTLY), NIGHTLY),
                ("yt-dlp", "FFmpeg-Builds", ["tags", "latest"]) => {
                    ("latest", day(STABLE), "latest")
                }
                ("yt-dlp", "FFmpeg-Builds", ["latest"]) => (DATED, day(STABLE), DATED),
                ("quickjs-ng", "quickjs", ["latest"]) => (QUICKJS, day(STABLE), QUICKJS),
                _ => return None,
            };
            let assets: Vec<_> = files(repo, version)
                .iter()
                .map(|name| {
                    let content = file(repo, version, name, behavior);
                    let sum: String =
                        Sha256::digest(&content).iter().map(|b| format!("{b:02x}")).collect();
                    serde_json::json!({
                        "name": name,
                        "size": if behavior.huge { u64::MAX } else { content.len() as u64 },
                        "digest": format!("sha256:{sum}"),
                        "browser_download_url": format!("{origin}/files/{repo}/{version}/{name}"),
                    })
                })
                .collect();
            let release =
                serde_json::json!({ "tag_name": tag, "published_at": published, "assets": assets });
            Some(release.to_string().into_bytes())
        }
        ["", "files" | "served", repo, version, name] if files(repo, version).contains(&name) => {
            let mut content = file(repo, version, name, behavior);
            if behavior.corrupt
                && let Some(last) = content.last_mut()
            {
                *last ^= 1;
            }
            Some(content)
        }
        _ => None,
    }
}

/// `2026.12.12` was published on `2026-12-12T00:00:00Z`.
fn day(version: &str) -> String {
    let parts: Vec<&str> = version.split('.').collect();
    let [year, month, day, ..] = parts[..] else { panic!("a version has to start with a date") };
    format!("{year}-{month}-{day}T00:00:00Z")
}

/// The files of a release. None if there is no such release. Old versions of yt-dlp stay, so that
/// a release can still be fetched after the version has changed.
fn files(repo: &str, version: &str) -> &'static [&'static str] {
    match (repo, version) {
        ("yt-dlp", _) | ("yt-dlp-nightly-builds", NIGHTLY) => {
            &["yt-dlp_linux.zip", "yt-dlp_linux_aarch64.zip", "yt-dlp_macos.zip"]
        }
        ("FFmpeg-Builds", "latest") => &[
            "ffmpeg-master-latest-linux64-gpl.tar.xz",
            "ffmpeg-master-latest-linuxarm64-gpl.tar.xz",
        ],
        ("FFmpeg-Builds", DATED) => {
            &["ffmpeg-N-1-gabc-linux64-gpl.tar.xz", "ffmpeg-N-1-gabc-linuxarm64-gpl.tar.xz"]
        }
        ("quickjs", QUICKJS) => {
            &["qjs-linux-x86_64", "qjs-linux-aarch64", "qjs-darwin-arm64", "qjs-darwin-x86_64"]
        }
        _ => &[],
    }
}

/// The content of a file, the same every time for the same behavior.
fn file(repo: &str, version: &str, name: &str, behavior: &Behavior) -> Vec<u8> {
    if let Some(program) = name.strip_suffix(".zip") {
        zipped(program, &yt_dlp(version, behavior))
    } else if let Some(folder) = name.strip_suffix(".tar.xz") {
        packed(folder)
    } else {
        debug_assert_eq!(repo, "quickjs");
        b"#!/bin/sh\necho 42\n".to_vec()
    }
}

fn yt_dlp(version: &str, b: &Behavior) -> String {
    format!(
        r#"#!/bin/sh
{starts}
cookies= next=
for a in "$@"; do
  if [ "$next" = cookies ]; then
    next=
    if [ -f "$a" ] && [ -r "$a" ] && grep -q LOGIN_INFO "$a"; then cookies=1; fi
    continue
  fi
  case $a in
    --version) echo "{version}"; exit 0 ;;
    --cookies) next=cookies ;;
    :ytwatchlater) if [ "$cookies" = 1 ]; then exit 0; fi; echo "ERROR: login required" >&2; exit 1 ;;
    https://www.youtube.com/*) {youtube} ;;
  esac
done
exit 2
"#,
        starts = if b.starts { "" } else { "echo 'cannot start' >&2; exit 1" },
        youtube = if b.youtube {
            let warning = b.warning.as_ref().map(|w| format!("echo 'WARNING: {w}' >&2; "));
            format!("{}echo opus; exit 0", warning.unwrap_or_default())
        } else {
            "echo 'ERROR: page changed' >&2; exit 1".into()
        },
    )
}

/// The ZIP looks like the original: a program and a folder that it needs.
fn zipped(name: &str, script: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // A fixed time, or the checksum would change from one request to the next.
    let plain = SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    zip.start_file(name, plain.unix_permissions(0o755)).unwrap();
    zip.write_all(script.as_bytes()).unwrap();
    zip.start_file("_internal/base_library.txt", plain).unwrap();
    zip.write_all(b"needed").unwrap();
    zip.finish().unwrap().into_inner()
}

/// Like the archive of FFmpeg, with everything in one folder.
fn packed(folder: &str) -> Vec<u8> {
    const PROGRAM: &str = r#"#!/bin/sh
for a in "$@"; do
  if [ "$a" = -version ]; then echo "ffmpeg version fake"; exit 0; fi
  last=$a
done
printf x > "$last"
"#;
    let options = lzma_rust2::XzOptions::with_preset(1);
    let mut tar = tar::Builder::new(lzma_rust2::XzWriter::new(Vec::new(), options).unwrap());
    for (name, content, mode) in [
        ("bin/ffmpeg", PROGRAM, 0o755),
        ("bin/ffprobe", PROGRAM, 0o755),
        ("bin/ffplay", "#!/bin/sh\n", 0o755),
        ("LICENSE.txt", "Not FFmpeg.\n", 0o644),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(mode);
        tar.append_data(&mut header, format!("{folder}/{name}"), content.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}
