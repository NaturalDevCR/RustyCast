//! Reading, downloading and converting songs with a fake yt-dlp and the FFmpeg of the system.

use std::path::{Path, PathBuf};

use rustycast_downloads::check;
use rustycast_downloads::convert::{Format, Piece, chapters, convert, cut, part_extension, probe};
use rustycast_downloads::cookies::{Cookies, Site};
use rustycast_downloads::failure::FailureKind;
use rustycast_downloads::fake::{Fake, Found, set_memory};
use rustycast_downloads::link::Source;
use rustycast_downloads::memory::Memory;
use rustycast_downloads::tools::{Channel, Tool, Toolbox, Tools};
use rustycast_downloads::web::{Sites, picture};
use rustycast_downloads::ytdlp::{Session, download, read, search};
use rustycast_downloads::ytmusic;

fn never() -> bool {
    false
}

fn install(dir: &Path) -> (Fake, Toolbox) {
    let fake = Fake::start("127.0.0.1:0");
    let tools = Tools::new(dir.join("tools"), fake.url(), None, None);
    let mut versions = std::collections::BTreeMap::new();
    for tool in tools.needed() {
        let release = tools.latest(tool, Channel::Stable, &never).unwrap();
        tools.install(tool, &release, &never, &mut |_, _| {}).unwrap();
        versions.insert(tool, release.version);
    }
    let set = tools.toolbox(&|tool: Tool| versions.get(&tool).cloned()).unwrap();
    (fake, Toolbox { memory: Memory::at(dir), ..set })
}

fn session(tools: &Toolbox) -> Session<'_> {
    Session { tools, cookies: None, cancelled: &never }
}

fn video(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

#[test]
fn lists_and_searches_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let (fake, tools) = install(dir.path());
    check::youtube(&tools, None, &never).unwrap();
    let list =
        read(&session(&tools), Source::Youtube, "https://www.youtube.com/playlist?list=PLmixed");
    let list = list.unwrap();
    assert_eq!((&list.title[..], list.left_out, list.total), ("Mixed", 1, Some(4)));
    let titles: Vec<_> = list.songs.iter().map(|s| (&s.artist[..], &s.title[..])).collect();
    assert_eq!(titles, [("Band 1, Guest", "Song 1"), ("Band 3", "Song 3"), ("Band 4", "Song 4")]);
    // No option and no address, whatever it looks like.
    let found = search(&session(&tools), "--exec x", 3).unwrap();
    assert_eq!((found.songs.len(), &found.songs[2].url), (3, &video("song0000003")));

    // More than that is not taken.
    let list =
        read(&session(&tools), Source::Youtube, "https://www.youtube.com/playlist?list=PLfake2001");
    let list = list.unwrap();
    assert_eq!((list.songs.len(), list.total, list.cut), (2000, Some(2001), true));

    fake.set(|b| {
        b.picture = b"picture".to_vec();
        b.music = vec![Found {
            id: "song0000007".into(),
            title: "Song 7".into(),
            artist: "Band 7".into(),
            album: "Album".into(),
            duration: "0:03".into(),
        }];
    });
    let sites = Sites::at(&fake.url());
    let songs = ytmusic::search(&sites, "song 7", &never).unwrap();
    assert_eq!((songs.len(), songs[0].duration, &songs[0].album[..]), (1, Some(3.0), "Album"));
    let address = format!("{}/pictures/1.jpg", fake.url());
    assert_eq!(picture(&sites, &address, false, &never).unwrap(), b"picture");
    let broken = Sites::at(&format!("{}/nowhere", fake.url()));
    let e = ytmusic::search(&broken, "song 7", &never).unwrap_err();
    assert_eq!(e.kind, FailureKind::Unavailable);
}

#[test]
fn songs_are_downloaded_and_converted() {
    let dir = tempfile::tempdir().unwrap();
    let (_fake, tools) = install(dir.path());
    // Its name has a meaning for yt-dlp.
    let folder = dir.path().join("100%(id)s");
    std::fs::create_dir(&folder).unwrap();
    let mut seen = Vec::new();
    let got = download(
        &session(&tools),
        Source::Youtube,
        &video("track000012"),
        &folder,
        false,
        &mut |done| seen.push(done),
    )
    .unwrap();
    assert_eq!(seen, [0.25, 1.0]);
    assert_eq!(got.file, folder.join("audio.webm"));
    let song = &got.song;
    assert_eq!((&song.title[..], &song.album[..], song.year), ("Song 12", "Album 12", Some(1999)));
    assert_eq!(probe(&tools.sound(), &got.file, &never).unwrap().codec, "opus");

    let mut encoders = std::process::Command::new(&tools.ffmpeg);
    let encoders = encoders.args(["-hide_banner", "-encoders"]).output().unwrap().stdout;
    let has = |name: &str| String::from_utf8_lossy(&encoders).contains(name);
    for (format, codec) in [
        (Format::Original, "opus"),
        (Format::Mp3, "mp3"),
        (Format::M4a, "aac"),
        (Format::Opus, "opus"),
        (Format::Ogg, "vorbis"),
        (Format::Flac, "flac"),
    ] {
        // Homebrew leaves this one out.
        if format == Format::Ogg && !has("libvorbis") {
            continue;
        }
        let extension =
            convert(&tools.sound(), &got.file, &folder, format, 128, Some(3.0), &never).unwrap();
        let sound =
            probe(&tools.sound(), &folder.join(format!("song.{extension}")), &never).unwrap();
        assert_eq!((&sound.codec[..], sound.channels), (codec, 2), "{format:?}");
        assert!((sound.duration.unwrap() - 3.0).abs() < 0.2, "{format:?}: {sound:?}");
    }
    let half =
        convert(&tools.sound(), &got.file, &folder, Format::Original, 128, Some(60.0), &never);
    assert_eq!(half.unwrap_err().kind, FailureKind::Damaged);
    std::fs::write(folder.join("audio.webm"), "no sound").unwrap();
    let e = convert(&tools.sound(), &got.file, &folder, Format::Original, 128, None, &never)
        .unwrap_err();
    assert_eq!(e.kind, FailureKind::Damaged);
    assert!(!e.message.contains(&*folder.to_string_lossy()), "{e}");
}

#[test]
fn failures_are_told_apart() {
    use FailureKind::*;
    let dir = tempfile::tempdir().unwrap();
    let (_fake, tools) = install(dir.path());
    let get = |session: &Session, id: &str| {
        let folder = tempfile::tempdir().unwrap();
        let get = download(session, Source::Youtube, &video(id), folder.path(), false, &mut |_| {});
        get.map(|d| d.song.title).map_err(|e| {
            assert!(!e.message.contains(&*folder.path().to_string_lossy()), "{e}");
            e.kind
        })
    };
    let plain = session(&tools);
    for (id, kind) in [
        ("blocked0001", Blocked),
        ("account0001", Blocked),
        ("private0001", Unavailable),
        ("changed0001", Extractor),
        ("full0000001", DiskFull),
        ("stream00001", TooLong),
        ("flaky000001", Network),
    ] {
        assert_eq!(get(&plain, id), Err(kind), "{id}");
    }
    assert_eq!(get(&plain, "flaky000001"), Ok("Song 1".into()));

    let cookies = Cookies::new(dir.path().join("cookies.txt"));
    let line =
        "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tsecretsecret\n";
    cookies.save(line).unwrap();
    let copy = cookies.copy_for(Site::Youtube, &tools.home).unwrap().unwrap();
    let with = Session { cookies: Some(&copy), ..plain };
    assert_eq!(get(&with, "account0001"), Ok("Song 1".into()));

    let start = std::time::Instant::now();
    let later = move || start.elapsed().as_millis() > 500;
    let ended = Session { cancelled: &later, ..plain };
    assert_eq!(get(&ended, "slow0000001"), Err(Cancelled));

    set_memory(dir.path(), 200);
    assert_eq!(get(&plain, "song0000001"), Err(Memory));
    // SoundCloud needs no QuickJS.
    let folder = tempfile::tempdir().unwrap();
    let url = "https://soundcloud.com/band/song0000001";
    let got = download(&plain, Source::Soundcloud, url, folder.path(), false, &mut |_| {}).unwrap();
    assert_eq!(got.song.url, url);
}

#[test]
fn catalogues_are_read() {
    use rustycast_downloads::link::{self, Link, Target};
    use rustycast_downloads::{deezer, spotify, web::Sites};
    let fake = Fake::start("127.0.0.1:0");
    let sites = Sites::at(&fake.url());
    let link = |text: &str| -> Link {
        match link::read(text) {
            Ok(Target::Link(link)) => link,
            other => panic!("{text}: {other:?}"),
        }
    };
    let id = |n: u32| format!("Fake{n:018}");
    let read = |text: &str| spotify::read(&sites, &link(text), &never);

    let song = read(&format!("https://open.spotify.com/track/{}", id(2))).unwrap().songs.remove(0);
    assert_eq!((&song.title[..], &song.artist[..], song.year), ("Song 2", "Band 2", Some(1999)));
    let list = read(&format!("spotify:playlist:{}", id(3))).unwrap();
    assert_eq!((&list.title[..], list.songs.len(), list.total), ("Catalogue of 3", 3, Some(3)));
    assert_eq!(list.songs[0].artwork, None);
    let full = spotify::complete(&sites, &list.songs[0], &never).unwrap();
    assert!(full.artwork.is_some() && full.id == list.songs[0].id);
    // The page shows only some of a long one.
    let list = read(&format!("spotify:playlist:{}", id(100))).unwrap();
    assert_eq!((list.songs.len(), list.total, list.cut), (100, Some(340), true));
    let gone = read(&format!("spotify:playlist:{}", id(404))).unwrap_err();
    assert_eq!(gone.kind, FailureKind::Unavailable);

    let read = |text: &str| deezer::read(&sites, &link(text), &never);
    let list = read("https://www.deezer.com/en/playlist/250").unwrap();
    assert_eq!((list.songs.len(), list.total, list.cut), (250, Some(250), false));
    assert_eq!(list.songs[249].title, "Song 250");
    assert_eq!(read("https://www.deezer.com/track/2").unwrap().songs[0].album, "Album 2");
    let gone = read("https://www.deezer.com/playlist/404").unwrap_err();
    assert_eq!(gone.kind, FailureKind::Unavailable);
    assert_eq!(deezer::complete(&sites, &list.songs[1], &never).unwrap().title, "Song 2");
}

/// A recording with a tone of its own for each of these lengths, in seconds.
fn recording(tools: &Toolbox, dir: &Path, name: &str, codec: &[&str], lengths: &[f64]) -> PathBuf {
    let file = dir.join(name);
    let mut c = std::process::Command::new(&tools.ffmpeg);
    c.args(["-nostdin", "-v", "error", "-y"]);
    for (i, length) in lengths.iter().enumerate() {
        let tone = format!("sine=frequency={}:duration={length}:sample_rate=48000", 300 * (i + 1));
        c.args(["-f", "lavfi", "-i", &tone]);
    }
    let concat = format!("concat=n={}:v=0:a=1", lengths.len());
    c.args(["-filter_complex", &concat, "-ac", "2"]).args(codec).arg(&file);
    assert!(c.status().unwrap().success(), "{name}");
    file
}

/// The tone of a file near a moment, by its zero crossings.
fn tone(file: &Path, at: f64) -> f64 {
    let mut decoder = rustycast_media::Decoder::open(file).unwrap();
    let mut audio = Vec::new();
    while decoder.read(&mut audio).unwrap() {}
    let start = (at * 48_000.0) as usize;
    let left: Vec<f32> = audio.chunks_exact(2).map(|f| f[0]).skip(start).take(4800).collect();
    left.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64 * 10.0
}

#[test]
fn recordings_are_cut_in_every_format() {
    let dir = tempfile::tempdir().unwrap();
    let (_fake, tools) = install(dir.path());
    let ffmpeg = tools.sound();
    let lengths = [4.0, 3.0, 5.0];
    for (name, codec) in [
        ("a.opus", &["-c:a", "libopus", "-b:a", "96k"][..]),
        ("a.webm", &["-c:a", "libopus", "-b:a", "96k"]),
        ("a.mp3", &["-c:a", "libmp3lame", "-b:a", "128k"]),
        ("a.m4a", &["-c:a", "aac", "-b:a", "128k"]),
        ("alac.m4a", &["-c:a", "alac"]),
        ("a.ogg", &["-c:a", "vorbis", "-strict", "-2"]),
        ("a.flac", &["-c:a", "flac"]),
        ("a.wav", &["-c:a", "pcm_s16le"]),
    ] {
        let file = recording(&tools, dir.path(), name, codec, &lengths);
        let sound = probe(&ffmpeg, &file, &never).unwrap();
        for format in [Format::Original, Format::Mp3, Format::M4a, Format::Opus, Format::Flac] {
            let what = format!("{name} as {format:?}");
            let (mut start, mut sum) = (0.0, 0.0);
            for (i, length) in lengths.into_iter().enumerate() {
                let piece = Piece { start, length };
                let out = dir.path().join(format!("1.5 part {i}"));
                let extension =
                    cut(&ffmpeg, &file, &sound, &out, (format, 192), piece, &never).unwrap();
                assert_eq!(extension, part_extension(&sound, format, 192));
                if name == "a.wav" && format == Format::Original {
                    assert_eq!(extension, "flac", "nothing is lost");
                }
                let part = dir.path().join(format!("1.5 part {i}.{extension}"));
                let seconds = rustycast_media::Tags::read(&part).unwrap().duration_secs.unwrap();
                assert!((seconds - length).abs() < 0.15, "{what}, part {i}: {seconds}");
                sum += seconds;
                // What belongs there, from near the start to near the end.
                for at in [0.2, length - 0.4] {
                    let (heard, expected) = (tone(&part, at), 300.0 * (i + 1) as f64);
                    assert!((heard - expected).abs() <= 20.0, "{what}, part {i} at {at}: {heard}");
                }
                start += length;
            }
            assert!((sum - 12.0).abs() < 0.3, "{what}: {sum}");
        }
    }
    let file = dir.path().join("a.opus");
    let sound = probe(&ffmpeg, &file, &never).unwrap();
    let late = Piece { start: 11.0, length: 3.0 };
    let e = cut(&ffmpeg, &file, &sound, &dir.path().join("x"), (Format::Mp3, 192), late, &never);
    assert_eq!(e.unwrap_err().kind, FailureKind::Damaged);
}

#[test]
fn chapters_of_files_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let (_fake, tools) = install(dir.path());
    let file = recording(&tools, dir.path(), "a.m4a", &["-c:a", "aac"], &[6.0, 6.0]);
    assert_eq!(chapters(&tools.sound(), &file, &never).unwrap(), []);
    let list = dir.path().join("list.txt");
    let text = ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=6000\ntitle=One\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=6000\nEND=12000\ntitle=Band - Two\n";
    std::fs::write(&list, text).unwrap();
    let with = dir.path().join("b.m4a");
    let mut c = std::process::Command::new(&tools.ffmpeg);
    c.args(["-nostdin", "-v", "error", "-i"]).arg(&file).arg("-i").arg(&list);
    c.args(["-map_metadata", "1", "-map_chapters", "1", "-c", "copy"]).arg(&with);
    assert!(c.status().unwrap().success());
    let found = chapters(&tools.sound(), &with, &never).unwrap();
    let found: Vec<_> = found.iter().map(|c| (c.start, &c.title[..])).collect();
    assert_eq!(found, [(0.0, "One"), (6.0, "Band - Two")]);
}
