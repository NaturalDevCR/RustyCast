//! Reading, downloading and converting songs with a fake yt-dlp and the FFmpeg of the system.

use std::path::Path;

use rustycast_downloads::check;
use rustycast_downloads::convert::{Format, convert, probe};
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
    assert_eq!(probe(&tools, &got.file, &never).unwrap().codec, "opus");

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
            convert(&tools, &got.file, &folder, format, 128, Some(3.0), &never).unwrap();
        let sound = probe(&tools, &folder.join(format!("song.{extension}")), &never).unwrap();
        assert_eq!((&sound.codec[..], sound.channels), (codec, 2), "{format:?}");
        assert!((sound.duration.unwrap() - 3.0).abs() < 0.2, "{format:?}: {sound:?}");
    }
    let half = convert(&tools, &got.file, &folder, Format::Original, 128, Some(60.0), &never);
    assert_eq!(half.unwrap_err().kind, FailureKind::Damaged);
    std::fs::write(folder.join("audio.webm"), "no sound").unwrap();
    let e = convert(&tools, &got.file, &folder, Format::Original, 128, None, &never).unwrap_err();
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
