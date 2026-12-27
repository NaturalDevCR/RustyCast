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
    /// What YouTube Music finds, whatever somebody looks for.
    pub music: Vec<Found>,
    /// YouTube Music has trouble.
    pub music_fails: bool,
    /// Every picture.
    pub picture: Vec<u8>,
    /// How many songs every list of Spotify and Deezer has. Otherwise, their addresses say it.
    pub list: Option<u64>,
    /// How many more songs lists of Deezer say they have, without showing them.
    pub hidden: u64,
}

/// A song that YouTube Music finds.
#[derive(Clone, Debug)]
pub struct Found {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Like `3:07`.
    pub duration: String,
}

impl Default for Behavior {
    fn default() -> Self {
        let (yt_dlp, starts, youtube) = (STABLE.into(), true, true);
        Self {
            yt_dlp,
            starts,
            youtube,
            corrupt: false,
            huge: false,
            warning: None,
            music: Vec::new(),
            music_fails: false,
            picture: Vec::new(),
            list: None,
            hidden: 0,
        }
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
        (Some("POST"), Some(path)) => {
            // Or closing would lose the answer here too.
            let head = head.to_ascii_lowercase();
            let (head, body) = head.split_once("\r\n\r\n").expect("read until there");
            let length = head.lines().find_map(|l| l.strip_prefix("content-length: "));
            let mut left = length.and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            left = left.saturating_sub(body.len());
            while left > 0 {
                match stream.read(&mut buffer) {
                    Ok(n) if n > 0 => left = left.saturating_sub(n),
                    _ => return,
                }
            }
            path
        }
        _ => "",
    };
    let behavior = state.behavior.lock().unwrap().clone();
    // Like GitHub, the address of a file leads to another one that serves it.
    let (status, location, body) =
        match (answer(path, &behavior, origin), path.strip_prefix("/files/")) {
            _ if behavior.music_fails && path.starts_with("/youtube-music/") => {
                ("503 Service Unavailable", String::new(), Vec::new())
            }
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
                    let content = file(repo, version, name, behavior, origin);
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
            let mut content = file(repo, version, name, behavior, origin);
            if behavior.corrupt
                && let Some(last) = content.last_mut()
            {
                *last ^= 1;
            }
            Some(content)
        }
        ["", "youtube-music", "youtubei", "v1", "search?prettyPrint=false"] => {
            let rows: Vec<_> = behavior.music.iter().map(row).collect();
            Some(serde_json::json!({ "contents": rows }).to_string().into_bytes())
        }
        ["", "spotify", "embed", "track", id] => spotify("track", number(id), origin),
        ["", "spotify", "embed", kind, id] => {
            spotify(kind, behavior.list.unwrap_or(number(id)), origin)
        }
        ["", "spotify", "playlist", _] => {
            Some(b"<meta name=\"music:song_count\" content=\"340\"/>".to_vec())
        }
        ["", "deezer", kind, id] => {
            let id = id.split('?').next()?;
            let n = number(id);
            let answer = if n == PRIVATE {
                serde_json::json!({ "error": { "message": "no data", "code": 800 } })
            } else if kind == "track" {
                deezer(n, origin)
            } else {
                let songs = behavior.list.unwrap_or(n) + behavior.hidden;
                serde_json::json!({ "title": format!("Catalogue of {n}"), "nb_tracks": songs })
            };
            Some(answer.to_string().into_bytes())
        }
        ["", "deezer", "album" | "playlist", id, tracks] => {
            let (limit, index) = tracks.strip_prefix("tracks?limit=")?.split_once("&index=")?;
            let (limit, index): (u64, u64) = (limit.parse().ok()?, index.parse().ok()?);
            let (n, end) = (behavior.list.unwrap_or(number(id)), index + limit);
            let rows: Vec<_> = (index + 1..=end.min(n)).map(|i| deezer(i, origin)).collect();
            let next = (end < n).then_some("more");
            Some(serde_json::json!({ "data": rows, "next": next }).to_string().into_bytes())
        }
        ["", "pictures", _] if !behavior.picture.is_empty() => Some(behavior.picture.clone()),
        _ => None,
    }
}

const PRIVATE: u64 = 404;

fn number(id: &str) -> u64 {
    let digits: String = id.chars().filter(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0)
}

/// Title and artist of song `n` in a catalogue. The songs 1 to 3 are on YouTube, `9` is there only as
/// another recording, and the others are not there.
fn catalogue(n: u64) -> (String, String) {
    match n {
        9 => ("Song 1 (Live)".into(), "Band 1".into()),
        n => (format!("Song {n}"), format!("Band {n}")),
    }
}

/// The page of a song, or of a list with the songs 1 to `n`.
fn spotify(kind: &str, n: u64, origin: &str) -> Option<Vec<u8>> {
    if n == PRIVATE {
        return None;
    }
    let id = |n: u64| format!("Fake{n:018}");
    let entity = if kind == "track" {
        let (title, artist) = catalogue(n);
        serde_json::json!({ "title": title, "artists": [{ "name": artist }], "duration": 3000,
            "releaseDate": { "isoString": "1999-01-01T00:00:00Z" },
            "visualIdentity": { "image": [
                { "url": format!("{origin}/pictures/{n}.jpg"), "maxHeight": 640 }] } })
    } else {
        let row = |n: u64| {
            let (title, artist) = catalogue(n);
            serde_json::json!({ "uri": format!("spotify:track:{}", id(n)), "title": title,
                "subtitle": artist, "duration": 3000 })
        };
        let rows: Vec<_> = (1..=n).map(row).collect();
        serde_json::json!({ "title": format!("Catalogue of {n}"), "trackList": rows })
    };
    let data = serde_json::json!({ "props": { "pageProps": { "state": { "data": {
        "entity": entity } } } } });
    Some(format!("<script id=\"__NEXT_DATA__\" type=\"x\">{data}</script>").into_bytes())
}

fn deezer(n: u64, origin: &str) -> serde_json::Value {
    let (title, artist) = catalogue(n);
    serde_json::json!({ "id": n, "title": title, "duration": 3, "artist": { "name": artist },
        "album": { "id": n, "title": format!("Album {n}"),
            "cover_xl": format!("{origin}/pictures/{n}.jpg") } })
}

/// One song in an answer of YouTube Music.
fn row(song: &Found) -> serde_json::Value {
    let run = |text: &str, page: &str| {
        serde_json::json!({ "text": text, "navigationEndpoint": { "browseEndpoint": {
            "browseEndpointContextSupportedConfigs": {
                "browseEndpointContextMusicConfig": { "pageType": page } } } } })
    };
    let dot = || run(" • ", "");
    let second = [
        run(&song.artist, "MUSIC_PAGE_TYPE_ARTIST"),
        dot(),
        run(&song.album, "MUSIC_PAGE_TYPE_ALBUM"),
        dot(),
        run(&song.duration, ""),
    ];
    let column = |runs: &[serde_json::Value]| {
        serde_json::json!({
            "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } })
    };
    serde_json::json!({ "musicResponsiveListItemRenderer": {
        "playlistItemData": { "videoId": song.id },
        "flexColumns": [column(&[run(&song.title, "")]), column(&second)] } })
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
fn file(repo: &str, version: &str, name: &str, behavior: &Behavior, origin: &str) -> Vec<u8> {
    if let Some(program) = name.strip_suffix(".zip") {
        zipped(program, &yt_dlp(version, behavior, origin))
    } else if let Some(folder) = name.strip_suffix(".tar.xz") {
        packed(folder)
    } else {
        debug_assert_eq!(repo, "quickjs");
        b"#!/bin/sh\necho 42\n".to_vec()
    }
}

/// Behaves like yt-dlp for the few addresses that the tests use.
///
/// Most songs last 3 seconds. They are made with the FFmpeg that yt-dlp is told to use. The song `N`
/// is called `Band N - Song N (Official Video)`. The first letters of its identifier say more:
///
/// | Identifier | What happens |
/// |---|---|
/// | `song000000N` | It works |
/// | `track00000N` | It works, and there are title, artists, album and year |
/// | `sound00000N` | The same, as M4A |
/// | `blocked000N`, `private000N`, `changed000N`, `full000000N` | It always fails like this |
/// | `flaky00000N` | It works the second time |
/// | `account000N` | It only works with cookies of an account |
/// | `short00000N` | Half of it is missing |
/// | `stream0000N` | It is a live stream |
/// | `slow000000N` | It never ends |
/// | `album00000N` | 36 seconds with three chapters, and another name in the description |
/// | `times00000N` | The same without chapters, but with their times in the description |
/// | `tape000000N` | 210 seconds, with 3 seconds of silence after 67 and after 137 |
///
/// The playlist `PLfakeN` has the songs 1 to `N`, and `PLmixed` one of several kinds.
fn yt_dlp(version: &str, b: &Behavior, origin: &str) -> String {
    const SCRIPT: &str = r#"#!/bin/sh
@STARTS@
cookies= next= out= print= ffmpeg= url= flat=
for a in "$@"; do
  case $next in
    cookies) if [ -f "$a" ] && [ -r "$a" ] && grep -q LOGIN_INFO "$a"; then cookies=1; fi; next=; continue ;;
    out) out=$a; next=; continue ;;
    print) print=$a; next=; continue ;;
    ffmpeg) ffmpeg=$a/ffmpeg; next=; continue ;;
    skip) next=; continue ;;
  esac
  case $a in
    --version) echo "@VERSION@"; exit 0 ;;
    --cookies) next=cookies ;;
    -o) next=out ;;
    --print) next=print ;;
    --ffmpeg-location) next=ffmpeg ;;
    --flat-playlist) flat=1 ;;
    -f|--match-filter|--progress-template|--extractor-args|--playlist-end|--playlist-items|--max-filesize|--fixup) next=skip ;;
    :ytwatchlater) if [ "$cookies" = 1 ]; then exit 0; fi; echo "ERROR: login required" >&2; exit 1 ;;
    http*|ytsearch*) url=$a ;;
  esac
done
fail() { echo "ERROR: [youtube] $1" >&2; exit 1; }
# Everything about a song in one line: its identifier, and what else to say.
tell() {
  n=$(printf %s "$1" | tr -dc 0-9); n=$(( 1$n - 1$(printf %s "$n" | tr 0-9 0) ))
  name="\"title\": \"Band $n - Song $n (Official Video)\", \"channel\": \"Band $n\", \"uploader\": \"Band $n\""
  length=3
  case $1 in
    track*|sound*) name="\"title\": \"Song $n\", \"track\": \"Song $n\", \"artists\": [\"Band $n\", \"Guest\"], \"album\": \"Album $n\", \"release_year\": 1999" ;;
    short*) length=60 ;;
    stream*) name="$name, \"live_status\": \"is_live\"" ;;
    album*) length=36; name="$name, \"chapters\": [{\"start_time\": 0.0, \"title\": \"01. First\"}, {\"start_time\": 12.0, \"title\": \"02. Guest - Second\"}, {\"start_time\": 24.0, \"title\": \"03. Third\"}], \"description\": \"An album\"" ;;
    times*) length=36; name="$name, \"chapters\": null, \"description\": \"Songs:\\n0:00 First\\n0:12 Second\\n0:24 Third\"" ;;
    tape*) length=210 ;;
  esac
  case $url in
    https://soundcloud.com/*) page=$url ;;
    https://www.youtube.com/*|ytsearch*) page="https://www.youtube.com/watch?v=$1" ;;
    *) page=$url ;;
  esac
  # Not with echo, which would make a new line of \n.
  printf '%s\n' "{\"id\": \"$1\", \"webpage_url\": \"$page\", \"duration\": $length, \"thumbnail\": \"@ORIGIN@/pictures/$n.jpg\", $name$2}"
}
id=
case $url in
  https://www.youtube.com/*|ytsearch*) @YOUTUBE@ ;;
esac
case $url in
  "") exit 2 ;;
  *list=PLfake*)
    count=${url##*PLfake}
    i=1
    while [ $i -le "$count" ]; do
      tell "$(printf 'song%07d' $i)" ", \"playlist_title\": \"List of $count\", \"playlist_count\": $count"
      i=$((i + 1))
    done
    exit 0 ;;
  *list=PLmixed)
    for i in track000001 stream00002 private0003 song0000004; do
      tell $i ", \"playlist_title\": \"Mixed\", \"playlist_count\": 4"
    done
    exit 0 ;;
  *list=*) fail "x: YouTube said: The playlist does not exist." ;;
  ytsearch*) for i in 1 2 3; do tell song000000$i; done; exit 0 ;;
  *watch\?v=*) id=${url##*v=} ;;
  *) id=${url##*/} ;;
esac
case $id in
  blocked*) fail "$id: Sign in to confirm you’re not a bot. Use --cookies for the authentication." ;;
  account*) if [ -z "$cookies" ]; then fail "$id: Sign in to confirm you’re not a bot. Use --cookies for the authentication."; fi ;;
  private*) if [ -z "$flat" ]; then fail "$id: Private video. Sign in if you have been granted access to this video"; fi ;;
  changed*) if [ -z "$flat" ]; then fail "$id: Unable to extract player version in $out"; fi ;;
  full*) if [ -z "$flat" ]; then echo "ERROR: unable to write data: [Errno 28] No space left on device" >&2; exit 1; fi ;;
  flaky*) if [ -z "$flat" ] && [ ! -f "$HOME/$id" ]; then : > "$HOME/$id"; fail "$id: Unable to download webpage: The read operation timed out"; fi ;;
esac
# The test of the tools only wants to know the codec.
if [ -z "$flat$out" ]; then echo opus; exit 0; fi
if [ -z "$out" ]; then tell "$id"; exit 0; fi
case $id in stream*) exit 0 ;; esac
printf '%s\n' "${print%%\%*}$(tell "$id")" | sed 's/^before_dl://'
folder=$(printf %s "${out%/*}" | sed 's/%%/%/g')
echo "rustycast-progress 10 100 NArustycast-progress 25 100 NA"
sound="sine=frequency=$((300 + n)):duration=3"
case $id in
  album*|times*) sound="sine=frequency=$((300 + n)):duration=36" ;;
  tape*) sound="aevalsrc=exprs='0.2*sin(880*PI*t)*lt(mod(t,70),67)':d=210" ;;
esac
case $id in
  slow*) : > "$folder/audio.webm"; while :; do echo "rustycast-progress 50 100 NA"; sleep 0.1; done ;;
  sound*) set -- aac "$folder/audio.m4a" ;;
  *) set -- libopus "$folder/audio.webm" ;;
esac
"$ffmpeg" -nostdin -v error -f lavfi -i "$sound" -ac 2 -c:a "$1" -b:a 96k "$2" >&2 || exit 1
echo "rustycast-progress 100 100 NA"
"#;
    let youtube = if b.youtube {
        let warning = b.warning.as_ref().map(|w| format!("echo 'WARNING: {w}' >&2"));
        warning.unwrap_or_else(|| ":".into())
    } else {
        "echo 'ERROR: page changed' >&2; exit 1".into()
    };
    SCRIPT
        .replace("@STARTS@", if b.starts { "" } else { "echo 'cannot start' >&2; exit 1" })
        .replace("@VERSION@", version)
        .replace("@ORIGIN@", origin)
        .replace("@YOUTUBE@", &youtube)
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
