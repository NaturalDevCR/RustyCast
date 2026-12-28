//! The queue of downloads, with a yt-dlp that makes its songs with the FFmpeg of the system.

use rustycast_downloads::fake::{Found, set_memory};
use rustycast_downloads::link::Source;
use rustycast_downloads::web::Sites;
use rustycast_media::Tags;

use super::*;

const D: &str = "/downloads";

/// A server with the module, and songs that come without a break.
fn installed() -> (Server, Fake, Client) {
    let (fake, dir) = (Fake::start("127.0.0.1:0"), tempfile::tempdir().unwrap());
    let s = open(dir, &fake);
    let admin = s.admin();
    s.api(&admin, "POST", MODULE, Value::Null).ok();
    assert_eq!(s.module_idle(&admin, "the installation")["state"], "ready");
    s.api(&admin, "PATCH", MODULE, json!({ "settings": { "wait": 0 } })).ok();
    (s, fake, admin)
}

fn open(dir: tempfile::TempDir, fake: &Fake) -> Server {
    let memory = set_memory(&dir.path().join("machine"), 1000);
    Server::open_with(dir, |c| {
        c.releases = fake.url();
        c.sites = Sites::at(&fake.url());
        c.memory = memory;
    })
}

fn video(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

fn options(folder: &str) -> Value {
    json!({ "format": "original", "quality": 192, "folder": folder, "subfolder": false,
        "playlist": null })
}

impl Server {
    fn preview(&self, client: &Client, text: &str) -> Answer {
        self.api(client, "POST", "/downloads/preview", json!({ "text": text }))
    }

    /// Downloads some of what a link leads to.
    fn get(&self, client: &Client, link: &str, songs: &[usize], options: Value) -> Answer {
        let preview = self.preview(client, link).ok()["id"].clone();
        let body = json!({ "preview": preview, "songs": songs, "options": options });
        self.api(client, "POST", D, body)
    }

    fn list(&self, client: &Client, view: &str) -> Value {
        self.api(client, "GET", &format!("{D}?view={view}"), Value::Null).ok()
    }

    /// Waits until nothing is left to do.
    fn downloaded(&self, client: &Client) -> Value {
        self.wait("the downloads", || self.list(client, "queue")["total"] == 0);
        self.list(client, "history")
    }
}

/// One field of all downloads.
fn all(list: &Value, field: &str) -> Vec<Value> {
    list["downloads"].as_array().unwrap().iter().map(|d| d[field].clone()).collect()
}

#[test]
fn a_playlist_arrives_in_the_library() {
    let (s, fake, admin) = installed();
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(320, 180, image::Rgb([200, 30, 30]))
        .write_to(&mut picture, image::ImageFormat::Jpeg)
        .unwrap();
    fake.set(|b| b.picture = picture.into_inner());
    let station = s.api(&admin, "POST", "/stations", json!({ "name": "Lobby" })).ok()["id"].clone();
    let playlist = s
        .api(&admin, "POST", &format!("/stations/{station}/playlists"), json!({ "name": "New" }))
        .ok()["id"]
        .clone();

    let link = "https://www.youtube.com/playlist?list=PLmixed";
    let preview = s.preview(&admin, link).ok();
    assert_eq!((&preview["title"], &preview["kind"]), (&json!("Mixed"), &json!("playlist")));
    assert_eq!((&preview["left_out"], &preview["total"]), (&json!(1), &Value::Null));
    let songs = preview["songs"].as_array().unwrap();
    assert_eq!(songs.len(), 3, "the live stream cannot be downloaded");
    assert!(songs.iter().all(|s| s["track"].is_null()));
    assert_eq!(
        (&songs[0]["title"], &songs[0]["artist"]),
        (&json!("Song 1"), &json!("Band 1, Guest"))
    );

    let body = json!({ "preview": preview["id"], "songs": [0, 2, 2], "options": {
        "format": "mp3", "quality": 128, "folder": "Fresh", "subfolder": true,
        "playlist": playlist } });
    let batch = s.api(&admin, "POST", D, body);
    assert_eq!(batch.status, 201);
    let batch = batch.ok();
    assert_eq!((&batch["folder"], &batch["total"]), (&json!("Fresh/Mixed"), &json!(2)));
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["done", "done"], "{history}");
    assert_eq!(history["batches"][0]["finished"], 2);

    let folder = s.dir.path().join("media/Fresh/Mixed");
    let file = folder.join("Band 1, Guest - Song 1.mp3");
    let tags = Tags::read(&file).unwrap();
    assert_eq!((tags.title.as_deref(), tags.album.as_deref()), (Some("Song 1"), Some("Album 1")));
    let track = &all(&history, "track")[1];
    let sound = s.api(&admin, "GET", &format!("/tracks/{track}/sound"), Value::Null).ok();
    assert_eq!((&sound["format"], &sound["lossless"]), (&json!("MP3"), &json!(false)));
    let gone = s.api(&admin, "GET", "/tracks/999/sound", Value::Null);
    assert_eq!(gone.status, 404);
    let cover = s.api(&admin, "GET", &format!("/tracks/{track}/artwork"), Value::Null);
    let cover = image::load_from_memory(&cover.body).unwrap();
    assert_eq!((cover.width(), cover.height()), (180, 180), "without what is beside the cover");
    assert!(folder.join("Band 4 - Song 4.mp3").exists());
    let path = format!("/stations/{station}/playlists");
    assert_eq!(s.api(&admin, "GET", &path, Value::Null).ok()[0]["tracks"], 2);
    assert!(
        !s.dir.path().join("cache/downloads").exists() || {
            let left = std::fs::read_dir(s.dir.path().join("cache/downloads")).unwrap();
            left.count() == 0
        }
    );

    // They are known now, from every link.
    let again = s.preview(&admin, link).ok();
    assert_eq!((&again["songs"][0]["track"], &again["songs"][1]["track"]), (track, &Value::Null));
    // The options are remembered, but not the playlist.
    let options = s.list(&admin, "queue")["options"].clone();
    let expected = json!({ "format": "mp3", "quality": 128, "folder": "Fresh", "subfolder": true,
        "playlist": null, "name": "{artist} - {title}", "split": null });
    assert_eq!(options, expected);
    // Whoever chooses a known song wants it again.
    let body = json!({ "preview": again["id"], "songs": [0] });
    s.api(&admin, "POST", D, body).ok();
    assert_eq!(s.downloaded(&admin)["downloads"][0]["state"], "done");
    assert!(folder.join("Band 1, Guest - Song 1 (2).mp3").exists());
    s.shut_down();
}

#[test]
fn a_song_that_arrives_meanwhile_is_not_downloaded_twice() {
    let (s, _fake, admin) = installed();
    s.api(&admin, "POST", &format!("{D}/pause"), Value::Null).ok();
    for _ in 0..2 {
        s.get(&admin, &video("song0000007"), &[0], options("")).ok();
    }
    assert_eq!(all(&s.list(&admin, "queue"), "state"), ["queued", "queued"]);
    assert_eq!(s.list(&admin, "queue")["paused"], "person");
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["skipped", "done"]);
    assert_eq!(all(&history, "track")[0], all(&history, "track")[1]);
    s.shut_down();
}

#[test]
fn a_search_shows_songs_before_videos() {
    let (s, fake, admin) = installed();
    let found = Found {
        id: "track000009".into(),
        title: "Song 9".into(),
        artist: "Band 9".into(),
        album: "Album 9".into(),
        duration: "0:03".into(),
    };
    fake.set(|b| b.music = vec![found]);
    let preview = s.preview(&admin, "band 9 song 9").ok();
    let songs = preview["songs"].as_array().unwrap();
    assert_eq!(
        (songs.len(), &songs[0]["exact"], &songs[1]["exact"]),
        (4, &json!(true), &json!(false))
    );
    assert_eq!(preview["kind"], Value::Null);
    // One of the two places is enough.
    fake.set(|b| b.music.clear());
    assert_eq!(s.preview(&admin, "band 9").ok()["songs"].as_array().unwrap().len(), 3);
    s.shut_down();
}

#[test]
fn failures_are_told_apart() {
    let (s, _fake, admin) = installed();
    let get = |id: &str| s.get(&admin, &video(id), &[0], options("")).ok();
    let last = || s.downloaded(&admin)["downloads"][0].clone();
    let alerts = || s.api(&admin, "GET", "/alerts", Value::Null).ok().to_string();

    for (id, status, code) in
        [("blocked0001", 502, "download_blocked"), ("stream00001", 422, "download_too_long")]
    {
        assert_eq!(s.preview(&admin, &video(id)).code(), (status, code.into()), "{id}");
    }
    get("private0001");
    let private = last();
    assert_eq!((&private["state"], &private["error"]), (&json!("failed"), &json!("unavailable")));
    assert!(private["message"].as_str().unwrap().contains("Private video"));

    // The third time in a row, it is worth a warning. A success ends it.
    for i in 1..=3 {
        assert!(!alerts().contains("downloads_failing"));
        get(&format!("changed000{i}"));
        assert_eq!(last()["error"], "extractor");
    }
    assert!(alerts().contains("downloads_failing"));
    get("song0000001");
    assert_eq!(last()["state"], "done");
    assert!(!alerts().contains("downloads_failing"));

    // A bad connection is tried again, later or when somebody wants it.
    get("flaky000002");
    s.wait("the first attempt", || s.list(&admin, "queue")["downloads"][0]["retry_at"].is_i64());
    let waits = s.list(&admin, "queue")["downloads"][0].clone();
    assert_eq!((&waits["state"], &waits["error"]), (&json!("queued"), &json!("network")));
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    assert_eq!(last()["state"], "done");

    // Without space, nothing goes on.
    get("full0000001");
    assert_eq!(last()["error"], "disk_full");
    assert_eq!(s.list(&admin, "queue")["paused"], "disk_full");
    get("song0000002");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(all(&s.list(&admin, "queue"), "state"), ["queued"]);
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    assert_eq!(last()["state"], "done");
    s.shut_down();
}

/// Something that no preview has seen, as if it had changed since then.
fn add(s: &Server, folder: &str, id: &str) -> i64 {
    add_from(s, folder, id, Source::Youtube, video(id))
}

fn other_site(s: &Server, folder: &str) -> i64 {
    let url = "https://example.com/song0000003".to_owned();
    add_from(s, folder, &url.clone(), Source::Other, url)
}

fn add_from(s: &Server, folder: &str, id: &str, source: Source, url: String) -> i64 {
    let song = rustycast_downloads::song::Song {
        source,
        id: id.into(),
        url,
        title: id.into(),
        artist: String::new(),
        album: String::new(),
        genre: String::new(),
        year: None,
        duration: None,
        artwork: None,
        exact: false,
        parts: 0,
    };
    let batch = rustycast_store::NewBatch {
        title: id,
        link: &song.url,
        source: song.source,
        options: &Default::default(),
        folder,
        created_by: "Boss",
        watch: None,
    };
    let new = rustycast_store::NewSong { song: song.clone(), again: false, names: None };
    s.app.store.add_downloads(&batch, &[new]).unwrap()
}

#[test]
fn a_site_that_has_had_enough_is_left_alone() {
    let (s, _fake, admin) = installed();
    let resume = || s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    let batches = [add(&s, "", "blocked0001"), add(&s, "", "blocked0002")];
    let blocked = || s.list(&admin, "queue")["blocked"][0]["source"] == "youtube";
    let refused = |attempt: usize| {
        resume();
        s.wait("the refusal", blocked);
        let waiting = || all(&s.list(&admin, "queue"), "state") == ["queued", "queued"];
        s.wait("the queue", waiting);
        let alerts = s.api(&admin, "GET", "/alerts", Value::Null).ok().to_string();
        assert_eq!(alerts.contains("downloads_failing"), attempt == 3, "{attempt}");
        s.list(&admin, "queue")
    };
    let first = refused(1);
    assert_eq!(all(&first, "error"), [json!("blocked"), Value::Null], "the other one waits too");
    assert_eq!(all(&first, "attempts"), [0, 0]);
    // The next one gets its turn.
    assert_eq!(all(&refused(2), "error"), ["blocked", "blocked"]);
    refused(3);
    add(&s, "", "song0000001");
    resume();
    s.wait("the good one", || all(&s.list(&admin, "history"), "state") == ["done"]);

    // With an account, it works. From then on, that is the first choice.
    for batch in batches {
        s.api(&admin, "POST", &format!("{D}/batches/{batch}/cancel"), Value::Null).ok();
    }
    s.put_cookies(&admin, COOKIES).ok();
    s.module_idle(&admin, "the test of the cookies");
    resume();
    s.get(&admin, &video("account0002"), &[0], options("")).ok();
    let history = s.downloaded(&admin);
    assert_eq!(history["downloads"][0]["state"], "done");
    assert!(!history.to_string().contains("top-secret"));
    // Of a group, only what failed is tried again.
    s.api(&admin, "POST", &format!("{D}/batches/{}/retry", batches[0]), Value::Null).ok();
    assert_eq!(s.list(&admin, "queue")["total"], 0);
    s.shut_down();
}

#[test]
fn a_site_gives_only_so_many_songs_in_an_hour() {
    let (s, _fake, admin) = installed();
    let set = |settings: Value| {
        s.api(&admin, "PATCH", MODULE, json!({ "settings": settings })).ok();
    };
    let get = |link: &str| s.get(&admin, link, &[0], options("")).ok();
    let history = |n: usize| {
        s.wait("the downloads", || s.list(&admin, "history")["total"] == n);
        s.list(&admin, "history")
    };
    set(json!({ "hourly": 2 }));
    get(&video("song0000001"));
    // This one is there already, so nobody is asked for it.
    add(&s, "", "song0000001");
    get(&video("song0000002"));
    assert_eq!(all(&history(3), "state"), ["done", "skipped", "done"]);

    // The songs of catalogues come from YouTube too. Other sites go on.
    get(&video("song0000003"));
    get("https://www.deezer.com/track/5");
    get("https://soundcloud.com/band/song0000006");
    assert_eq!(history(4)["downloads"][0]["song"]["source"], "soundcloud");
    let list = s.list(&admin, "queue");
    assert_eq!(all(&list, "state"), ["queued", "queued"]);
    assert_eq!((&list["blocked"], &list["limited"][0]["source"]), (&json!([]), &json!("youtube")));
    let left = list["limited"][0]["until"].as_i64().unwrap() - now();
    assert!((3500..=3601).contains(&left), "{left}");
    // Nobody gets around it by trying again.
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(s.list(&admin, "queue")["queued"], 2);

    set(json!({ "hourly": 3 }));
    history(5);
    assert_eq!(s.list(&admin, "queue")["queued"], 1);
    set(json!({ "hourly": 0 }));
    s.wait("the last one", || s.list(&admin, "queue")["queued"] == 0);
    assert_eq!(s.list(&admin, "queue")["limited"], json!([]));
    s.shut_down();
}

#[test]
fn there_is_a_break_between_looking_for_a_song_and_downloading_it() {
    let (s, _fake, admin) = installed();
    let wait = |seconds: u32| {
        s.api(&admin, "PATCH", MODULE, json!({ "settings": { "wait": seconds } })).ok();
    };
    // It keeps nobody from cancelling.
    wait(300);
    s.get(&admin, "https://www.deezer.com/track/2", &[0], options("")).ok();
    s.wait("the search", || all(&s.list(&admin, "queue"), "state") == ["matching"]);
    std::thread::sleep(Duration::from_millis(500));
    let id = s.list(&admin, "queue")["downloads"][0]["id"].clone();
    let cancelled = std::time::Instant::now();
    s.api(&admin, "POST", &format!("{D}/{id}/cancel"), Value::Null).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["cancelled"]);
    assert!(cancelled.elapsed() < Duration::from_secs(4), "{:?}", cancelled.elapsed());

    // One before the search for videos, and one before the download.
    wait(1);
    let began = std::time::Instant::now();
    s.api(&admin, "POST", &format!("{D}/{id}/retry"), Value::Null).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["done"]);
    assert!(began.elapsed() >= Duration::from_secs(2), "{:?}", began.elapsed());
    s.shut_down();
}

#[test]
fn an_outage_costs_no_song_its_attempts() {
    let (s, _fake, admin) = installed();
    for i in 1..=5 {
        add(&s, "", &format!("flaky00000{i}"));
    }
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    let errors = || all(&s.list(&admin, "queue"), "error").iter().filter(|e| !e.is_null()).count();
    s.wait("three failures", || errors() == 3);
    std::thread::sleep(Duration::from_millis(300));
    let list = s.list(&admin, "queue");
    assert_eq!(all(&list, "attempts"), [1, 1, 0, 0, 0], "the queue rests: {list}");
    s.shut_down();
}

#[test]
fn songs_wait_for_tools_that_are_missing() {
    let (s, fake, admin) = installed();
    s.api(&admin, "POST", &format!("{D}/pause"), Value::Null).ok();
    s.get(&admin, &video("song0000001"), &[0], options("")).ok();
    let dir = s.shut_down();
    // As after restoring a backup on another machine.
    std::fs::remove_dir_all(dir.path().join("modules/downloader/tools")).unwrap();
    let s = open(dir, &fake);
    let status = || s.api(&admin, "GET", MODULE, Value::Null).ok();
    s.wait("the checks", || status()["state"] == "broken");
    s.app.store.set_setting("downloads_paused", &Value::Null).unwrap();
    assert_eq!(s.api(&admin, "GET", "/status", Value::Null).ok()["downloads"], false);
    s.api(&admin, "POST", MODULE, Value::Null).ok();
    assert_eq!(s.module_idle(&admin, "the repair")["state"], "ready");
    assert_eq!(all(&s.list(&admin, "queue"), "state"), ["queued"]);
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["done"]);
    s.shut_down();
}

#[test]
fn a_download_ends_when_somebody_wants_it() {
    let (s, fake, admin) = installed();
    let running = |s: &Server, client: &Client| {
        s.wait("the progress", || {
            let list = s.list(client, "queue");
            list["progress"][0]["done"].as_f64().is_some_and(|d| d > 0.4)
        });
        s.list(client, "queue")["downloads"][0]["id"].clone()
    };
    let slow = |s: &Server| s.get(&admin, &video("slow0000001"), &[0], options("")).ok();
    slow(&s);
    let id = running(&s, &admin);
    // An update waits for nobody, and a download ends with the version that it began with.
    let versions = || {
        let folder = s.dir.path().join("modules/downloader/tools/yt_dlp");
        std::fs::read_dir(folder).unwrap().count()
    };
    for version in ["2026.12.20", "2026.12.21"] {
        fake.set(|b| b.yt_dlp = version.into());
        s.api(&admin, "POST", &format!("{MODULE}/tools/yt_dlp/update"), Value::Null).ok();
        let status = s.module_idle(&admin, "the update");
        assert_eq!(yt_dlp(&status)["active"]["name"], version);
    }
    assert_eq!(versions(), 3, "in use, before, and the one that is still running");
    assert_eq!(s.list(&admin, "queue")["downloads"][0]["state"], "downloading");
    s.api(&admin, "POST", &format!("{D}/{id}/cancel"), Value::Null).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["cancelled"]);
    s.api(&admin, "POST", &format!("{D}/{id}/retry"), Value::Null).ok();
    running(&s, &admin);

    // An end of the server does not cancel it.
    let dir = s.shut_down();
    let s = open(dir, &fake);
    running(&s, &admin);

    // The module goes with everything but the history and the music.
    let media = s.dir.path().join("media");
    std::fs::write(media.join("mine.txt"), "").unwrap();
    s.api(&admin, "DELETE", MODULE, Value::Null).ok();
    assert_eq!(s.module_idle(&admin, "the removal")["state"], "not_installed");
    assert!(!s.dir.path().join("cache/downloads").exists());
    assert!(media.join("mine.txt").exists());
    let closed = s.api(&admin, "GET", D, Value::Null);
    assert_eq!(closed.code(), (409, "module_not_installed".into()));
    s.api(&admin, "POST", MODULE, Value::Null).ok();
    s.module_idle(&admin, "the installation");
    let list = s.list(&admin, "history");
    assert_eq!((all(&list, "state"), &list["queued"]), (vec![json!("cancelled")], &json!(0)));
    s.shut_down();
}

#[test]
fn managers_download_into_their_folders() {
    let (s, _fake, admin) = installed();
    let station =
        |name: &str| s.api(&admin, "POST", "/stations", json!({ "name": name })).ok()["id"].clone();
    let (lobby, pool) = (station("Lobby"), station("Pool"));
    let playlist = |station: &Value| {
        let path = format!("/stations/{station}/playlists");
        s.api(&admin, "POST", &path, json!({ "name": "New" })).ok()["id"].clone()
    };
    let (mine, other) = (playlist(&lobby), playlist(&pool));
    for (folder, station) in [("Lobby", &lobby), ("Pool", &pool)] {
        std::fs::create_dir_all(s.dir.path().join("media").join(folder)).unwrap();
        let body = json!({ "path": folder, "stations": [station] });
        s.api(&admin, "PUT", "/folders/stations", body).ok();
    }
    let person = |name: &str, role: &str| {
        let user = json!({ "name": name, "password": PASSWORD, "role": role,
            "stations": [lobby] });
        s.api(&admin, "POST", "/users", user).ok();
        let login = json!({ "name": name, "password": PASSWORD });
        s.session(&s.api(&Client::default(), "POST", "/login", login))
    };
    let (mia, tom) = (person("Mia", "manager"), person("Tom", "operator"));
    for (method, path) in [
        ("GET", ""),
        ("POST", ""),
        ("POST", "/preview"),
        ("POST", "/pause"),
        ("POST", "/resume"),
        ("POST", "/1/cancel"),
        ("POST", "/1/retry"),
        ("POST", "/batches/1/cancel"),
        ("POST", "/batches/1/retry"),
        ("POST", "/batches/1/move"),
        ("POST", "/1/move"),
    ] {
        let body = match path {
            "/preview" => json!({ "text": "x" }),
            _ if path.ends_with("/move") => json!({ "to": "first" }),
            "" if method == "POST" => json!({ "preview": "x", "songs": [0] }),
            _ => Value::Null,
        };
        let path = format!("{D}{path}");
        assert_eq!(s.api(&tom, method, &path, body.clone()).status, 403, "{method} {path}");
        assert_eq!(s.api(&Client::default(), method, &path, body).status, 401, "{method} {path}");
    }

    s.api(&admin, "POST", &format!("{D}/pause"), Value::Null).ok();
    let link = video("song0000001");
    assert_eq!(s.get(&mia, &link, &[0], options("Pool")).status, 404);
    let with = |playlist: &Value| {
        let mut options = options("Lobby");
        options["playlist"] = playlist.clone();
        s.get(&mia, &link, &[0], options)
    };
    assert_eq!(with(&other).status, 404);
    let batch = with(&mine).ok()["id"].clone();
    let hidden = s.get(&admin, &link, &[0], options("Pool")).ok()["id"].clone();
    let list = s.list(&mia, "queue");
    assert_eq!((all(&list, "batch"), &list["queued"]), (vec![batch], &json!(1)));
    let cancel = s.api(&mia, "POST", &format!("{D}/batches/{hidden}/cancel"), Value::Null);
    assert_eq!(cancel.status, 404);
    let batch = all(&s.list(&mia, "queue"), "batch")[0].clone();
    let place = |who: &Client, batch: &Value, to: Value| {
        s.api(who, "POST", &format!("{D}/batches/{batch}/move"), json!({ "to": to })).status
    };
    assert_eq!(place(&mia, &hidden, json!("first")), 404);
    assert_eq!(place(&mia, &batch, json!({ "after": hidden })), 404);
    assert_eq!(place(&mia, &batch, json!("last")), 204);
    assert_eq!(all(&s.list(&admin, "queue"), "batch"), [batch.clone(), hidden.clone()]);
    assert_eq!(place(&admin, &batch, json!({ "after": hidden })), 204);
    assert_eq!(all(&s.list(&admin, "queue"), "batch"), [hidden.clone(), batch.clone()]);
    let rest = s.list(&admin, &format!("queue&collapsed={hidden}"));
    assert_eq!((all(&rest, "batch"), rest["batches"][0]["id"].clone()), (vec![batch], hidden));
    // A preview belongs to whoever asked for it.
    let preview = s.preview(&admin, &link).ok()["id"].clone();
    let body = json!({ "preview": preview, "songs": [0], "options": options("Lobby") });
    assert_eq!(s.api(&mia, "POST", D, body).code(), (410, "preview_expired".into()));

    // Other sites: only administrators, and only if they are turned on.
    let site = "https://example.com/song0000003";
    assert_eq!(s.preview(&mia, site).code(), (403, "other_sites_admin".into()));
    assert_eq!(s.preview(&admin, site).code(), (403, "other_sites_off".into()));
    let settings = json!({ "settings": { "wait": 0, "parallel": 2, "other_sites": true } });
    s.api(&admin, "PATCH", MODULE, settings).ok();
    assert_eq!(s.preview(&mia, site).code(), (403, "other_sites_admin".into()));
    let private = s.preview(&admin, "http://127.0.0.1:1/song0000003");
    assert_eq!(private.code(), (422, "link_private".into()));
    for wrong in [json!({ "parallel": 5 }), json!({ "wait": 301 }), json!({ "hourly": 2001 })] {
        let wrong = json!({ "channel": "nightly", "settings": wrong });
        assert_eq!(s.api(&admin, "PATCH", MODULE, wrong).status, 422);
    }
    assert_eq!(s.api(&admin, "GET", MODULE, Value::Null).ok()["channel"], "stable");
    // What is left out stays as it is.
    let one = s.api(&admin, "PATCH", MODULE, json!({ "settings": { "parallel": 1 } })).ok();
    let expected = json!({ "parallel": 1, "wait": 0, "hourly": 150, "other_sites": true });
    assert_eq!(one["settings"], expected);
    // Trying again contacts the site too.
    let batch = other_site(&s, "Lobby");
    s.api(&admin, "POST", &format!("{D}/batches/{batch}/cancel"), Value::Null).ok();
    let id = s.list(&admin, "history")["downloads"][0]["id"].clone();
    let retry = |client: &Client| s.api(client, "POST", &format!("{D}/{id}/retry"), Value::Null);
    assert_eq!(retry(&mia).code(), (403, "other_sites_admin".into()));
    s.api(&admin, "PATCH", MODULE, json!({ "settings": { "other_sites": false } })).ok();
    assert_eq!(retry(&admin).code(), (403, "other_sites_off".into()));

    // An API key has no options of its own.
    let key = json!({ "name": "Script", "role": "manager", "stations": null });
    let key = s.api(&admin, "POST", "/api-keys", key).ok()["key"].as_str().unwrap().to_owned();
    let key = Client::default().with("authorization", &format!("Bearer {key}"));
    let preview = s.preview(&key, &link).ok()["id"].clone();
    let body = json!({ "preview": preview, "songs": [0] });
    assert_eq!(s.api(&key, "POST", D, body).status, 422);
    s.shut_down();
}

#[test]
fn somebody_who_watches_is_told() {
    let (s, _fake, admin) = installed();
    let key = |role: &str| {
        let body = json!({ "name": role, "role": role });
        s.api(&admin, "POST", "/api-keys", body).ok()["key"].as_str().unwrap().to_owned()
    };
    let mut next = events(&s, &key("manager"));
    let status = |client: &Client| s.api(client, "GET", "/status", Value::Null).ok();
    assert_eq!(status(&admin)["downloads"], true);
    assert_eq!(status(&Client::default())["downloads"], false);
    s.get(&admin, &video("song0000001"), &[0], options("")).ok();
    assert_eq!(next("downloads")["list"], true);
    s.wait("the progress", || next("downloads")["list"] == false);
    s.downloaded(&admin);
    s.api(&admin, "DELETE", MODULE, Value::Null).ok();
    s.wait("the end of the module", || next("downloads")["ready"] == false);
    assert_eq!(status(&admin)["downloads"], false);
    s.shut_down();
}

#[test]
fn songs_of_catalogues_are_found_on_youtube() {
    let (s, fake, admin) = installed();
    let choose = |client: &Client, id: &Value, body: Value| {
        s.api(client, "POST", &format!("{D}/{id}/choose"), body)
    };
    let spotify = |kind: &str, n: u32| format!("https://open.spotify.com/{kind}/Fake{n:018}");
    let long = s.preview(&admin, &spotify("playlist", 100)).ok();
    assert_eq!((&long["source"], &long["total"]), (&json!("spotify"), &json!(340)));
    assert_eq!(s.preview(&admin, &spotify("playlist", 404)).status, 422);

    // The names are those of the catalogue, and the sound comes from YouTube.
    let mp3 = json!({ "format": "mp3", "folder": "New" });
    s.get(&admin, "https://www.deezer.com/playlist/4", &[1, 3], mp3.clone()).ok();
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["failed", "done"], "{history}");
    let (lost, good) = (&history["downloads"][0], &history["downloads"][1]);
    assert_eq!(lost["error"], "no_match");
    assert_eq!(
        (&good["song"]["source"], &good["choice"]["id"]),
        (&json!("deezer"), &json!("song0000002"))
    );
    let tags = Tags::read(&s.dir.path().join("media/New/Band 2 - Song 2.mp3")).unwrap();
    assert_eq!(tags.album.as_deref(), Some("Album 2"));
    // It is known by both names.
    for link in ["https://www.deezer.com/track/2", &video("song0000002")] {
        assert_eq!(s.preview(&admin, link).ok()["songs"][0]["track"], good["track"], "{link}");
    }
    assert_eq!(choose(&admin, &good["id"], json!({ "link": video("song0000001") })).status, 409);

    // Under another name, the same video is found again.
    let found = |id: &str, title: &str| Found {
        id: id.into(),
        title: title.into(),
        artist: "Band 1".into(),
        album: "Hits".into(),
        duration: "0:03".into(),
    };
    fake.set(|b| b.music = vec![found("song0000002", "Song 1")]);
    s.get(&admin, "https://www.deezer.com/track/1", &[0], mp3.clone()).ok();
    let again = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!((&again["state"], &again["track"]), (&json!("skipped"), &good["track"]));
    fake.set(|b| b.music.clear());

    // Somebody knows better where it is.
    let id = &lost["id"];
    for link in ["Song 4", "https://www.youtube.com/playlist?list=PLfake3", "https://example.com/x"]
    {
        let answer = choose(&admin, id, json!({ "link": link }));
        assert_eq!(answer.code(), (422, "choice_link".into()), "{link}");
    }
    choose(&admin, id, json!({ "link": "https://youtu.be/song0000005" })).ok();
    assert!(all(&s.downloaded(&admin), "state").iter().all(|state| state != "failed"));
    assert!(s.dir.path().join("media/New/Band 4 - Song 4.mp3").exists());

    // Only another recording was found.
    s.get(&admin, &spotify("track", 9), &[0], mp3).ok();
    s.wait("the question", || s.list(&admin, "queue")["choices"] == 1);
    let list = s.list(&admin, "choice");
    let asks = &list["downloads"][0];
    assert_eq!((&asks["state"], &list["queued"]), (&json!("needs_choice"), &json!(0)));
    assert_eq!(asks["candidates"][0]["title"], "Song 1");
    assert_eq!(asks["retry_at"], Value::Null);
    let other_tab = format!("{D}/batches/{}/cancel?view=queue", asks["batch"]);
    s.api(&admin, "POST", &other_tab, Value::Null).ok();
    let id = &asks["id"];
    assert_eq!(choose(&admin, id, json!({ "candidate": 7 })).status, 404);
    assert_eq!(choose(&Client::default(), id, json!({ "candidate": 0 })).status, 401);
    choose(&admin, id, json!({ "candidate": 0 })).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!((&done["state"], &done["song"]["title"]), (&json!("done"), &json!("Song 1 (Live)")));
    // YouTube Music has it now, so no video is looked at.
    let found = |title: &str| Found {
        id: "track000004".into(),
        title: title.into(),
        artist: "Band 4".into(),
        album: "Hits".into(),
        duration: "0:03".into(),
    };
    fake.set(|b| b.music = vec![found("Song 4 (Karaoke)"), found("Song 4")]);
    let body = json!({ "format": "original", "folder": "Again" });
    s.get(&admin, &spotify("track", 4), &[0], body).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!((&done["state"], &done["choice"]["title"]), (&json!("done"), &json!("Song 4")));
    s.shut_down();
}

#[test]
fn doubts_do_not_stop_the_queue_while_youtube_music_fails() {
    let (s, fake, admin) = installed();
    fake.set(|b| b.music_fails = true);
    let songs: Vec<usize> = (0..5).collect();
    // YouTube only has other recordings of songs like 9.
    for n in [9, 19, 29, 39] {
        let link = format!("https://open.spotify.com/track/Fake{n:018}");
        s.get(&admin, &link, &[0], options("Doubts")).ok();
    }
    let tried = || {
        let list = s.list(&admin, "queue");
        list["queued"] == 4 && all(&list, "error").iter().all(|e| *e == "network")
    };
    s.wait("one attempt for each", tried);
    // Direct links go on.
    let list = "https://www.youtube.com/playlist?list=PLfake5";
    s.get(&admin, list, &songs, options("Sure")).ok();
    s.wait("the others", || s.list(&admin, "history")["total"] == 5);
    assert_eq!(s.list(&admin, "queue")["queued"], 4);
    s.shut_down();
}

const W: &str = "/downloads/watches";

impl Server {
    fn watch(&self, client: &Client, link: &str, all: bool, options: Value) -> Answer {
        let preview = self.preview(client, link).ok()["id"].clone();
        let body = json!({ "preview": preview, "all": all, "options": options });
        self.api(client, "POST", W, body)
    }

    fn watched(&self, client: &Client, id: &Value) -> Value {
        let all = self.api(client, "GET", W, Value::Null).ok();
        all.as_array().unwrap().iter().find(|w| w["id"] == *id).cloned().unwrap_or(Value::Null)
    }

    /// Looks at a playlist now, and waits for the answer.
    fn look(&self, client: &Client, id: &Value) -> Value {
        self.api(client, "POST", &format!("{W}/{id}/check"), Value::Null).ok();
        self.looked(client, id)
    }

    fn looked(&self, client: &Client, id: &Value) -> Value {
        self.wait("a look at the playlist", || {
            let w = self.watched(client, id);
            let due = w["paused"].is_null() && w["next_at"].as_i64() <= Some(now());
            w["checking"] == false && !due
        });
        self.watched(client, id)
    }
}

fn now() -> i64 {
    rustycast_store::now()
}

#[test]
fn songs_added_to_a_playlist_arrive_at_the_station() {
    let (s, fake, admin) = installed();
    let station = s.api(&admin, "POST", "/stations", json!({ "name": "Lobby" })).ok()["id"].clone();
    let lists = format!("/stations/{station}/playlists");
    let playlist = s.api(&admin, "POST", &lists, json!({ "name": "New" })).ok()["id"].clone();
    let tracks = || s.api(&admin, "GET", &lists, Value::Null).ok()[0]["tracks"].clone();
    let mut to = options("Hits");
    to["subfolder"] = json!(true);
    to["playlist"] = playlist.clone();

    // It says that it has more songs than it shows, as some do.
    fake.set(|b| (b.list, b.hidden) = (Some(1), 1));
    let list = "https://www.deezer.com/playlist/7";
    let w = s.watch(&admin, list, false, to.clone());
    assert_eq!(w.status, 201);
    let w = w.ok();
    let id = &w["id"];
    assert_eq!((&w["options"]["folder"], &w["every"]), (&json!("Hits/Catalogue of 7"), &json!(24)));
    assert_eq!((&w["owner"], &w["songs"]), (&json!("Boss"), &json!(1)));
    assert_eq!(w["incomplete"], false);
    assert_eq!(s.list(&admin, "queue")["total"], 0, "only what is added later");
    assert_eq!(s.look(&admin, id)["songs"], 1);
    assert_eq!(s.downloaded(&admin)["total"], 0);

    fake.set(|b| b.list = Some(2));
    assert_eq!(s.look(&admin, id)["songs"], 2);
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["done"], "{history}");
    assert_eq!(&history["batches"][0]["watch"], id);
    let folder = s.dir.path().join("media/Hits/Catalogue of 7");
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
    assert_eq!(tracks(), 1);

    // Nothing is taken away, and an empty answer is a mistake.
    fake.set(|b| b.list = Some(0));
    let w = s.look(&admin, id);
    assert_eq!((&w["error"], &w["songs"]), (&json!("unavailable"), &json!(2)));
    assert_eq!(tracks(), 1);
    // What was deleted does not come back.
    let track = &history["downloads"][0]["track"];
    s.api(&admin, "POST", "/tracks/trash", json!({ "tracks": [track] })).ok();
    fake.set(|b| b.list = Some(2));
    let w = s.look(&admin, id);
    assert_eq!((&w["error"], &w["songs"]), (&Value::Null, &json!(2)));
    assert_eq!(s.downloaded(&admin)["total"], 1);

    // A song that is there already only goes into the station playlist.
    fake.set(|b| b.list = None);
    s.get(&admin, "https://www.deezer.com/track/3", &[0], options("Else")).ok();
    s.downloaded(&admin);
    let before = tracks();
    fake.set(|b| b.list = Some(3));
    s.look(&admin, id);
    let history = s.downloaded(&admin);
    assert_eq!(history["downloads"][0]["state"], "skipped", "{history}");
    assert_eq!(tracks().as_i64(), before.as_i64().map(|n| n + 1));

    // All of it from the start, and only a part of a long one of Spotify.
    fake.set(|b| b.list = Some(100));
    let long = format!("https://open.spotify.com/playlist/Fake{:018}", 1);
    s.api(&admin, "POST", &format!("{D}/pause"), Value::Null).ok();
    let w = s.watch(&admin, &long, true, options("Long")).ok();
    assert_eq!((&w["incomplete"], &w["songs"]), (&json!(true), &json!(100)));
    assert_eq!(s.list(&admin, "queue")["queued"], 100);

    // The module can go and come back.
    s.api(&admin, "DELETE", MODULE, Value::Null).ok();
    s.module_idle(&admin, "the removal");
    assert_eq!(s.api(&admin, "GET", W, Value::Null).code().1, "module_not_installed");
    s.api(&admin, "POST", MODULE, Value::Null).ok();
    s.module_idle(&admin, "the installation");
    let again = s.watched(&admin, &w["id"]);
    assert_eq!((&again["songs"], &again["paused"]), (&json!(0), &Value::Null), "none arrived");
    s.shut_down();
}

#[test]
fn a_watched_playlist_acts_for_its_owner() {
    let (s, fake, admin) = installed();
    fake.set(|b| b.list = Some(1));
    let station =
        |name: &str| s.api(&admin, "POST", "/stations", json!({ "name": name })).ok()["id"].clone();
    let (lobby, pool) = (station("Lobby"), station("Pool"));
    let path = format!("/stations/{lobby}/playlists");
    let playlist = s.api(&admin, "POST", &path, json!({ "name": "New" })).ok()["id"].clone();
    std::fs::create_dir_all(s.dir.path().join("media/Lobby")).unwrap();
    let rule = |stations: Value| {
        let body = json!({ "path": "Lobby", "stations": stations });
        s.api(&admin, "PUT", "/folders/stations", body).ok()
    };
    rule(json!([lobby]));
    let person = |name: &str, role: &str, stations: Value| {
        let user = json!({ "name": name, "password": PASSWORD, "role": role,
            "stations": stations });
        let id = s.api(&admin, "POST", "/users", user).ok()["id"].clone();
        let login = json!({ "name": name, "password": PASSWORD });
        (id, s.session(&s.api(&Client::default(), "POST", "/login", login)))
    };
    let (mia_id, mia) = person("Mia", "manager", json!([lobby]));
    let (_, ben) = person("Ben", "manager", json!([pool]));
    let (_, tom) = person("Tom", "operator", json!([lobby]));
    let link = "https://www.deezer.com/playlist/7";
    let to = |folder: &str| {
        let mut options = options(folder);
        options["playlist"] = playlist.clone();
        options
    };
    let w = s.watch(&mia, link, false, to("Lobby")).ok();
    let id = &w["id"];
    let one = format!("{W}/{id}");
    let edit = |client: &Client, body: Value| s.api(client, "PATCH", &one, body);

    assert_eq!(s.watched(&ben, id), Value::Null);
    for (method, path) in
        [("PATCH", one.clone()), ("DELETE", one.clone()), ("POST", format!("{one}/check"))]
    {
        assert_eq!(s.api(&ben, method, &path, json!({})).status, 404, "{method}");
        assert_eq!(s.api(&tom, method, &path, json!({})).status, 403, "{method}");
        assert_eq!(s.api(&Client::default(), method, &path, json!({})).status, 401, "{method}");
    }
    assert_eq!(s.api(&tom, "GET", W, Value::Null).status, 403);
    assert_eq!(s.watch(&mia, link, false, options("Else")).status, 201, "a new folder");
    assert_eq!(s.watch(&ben, link, false, to("Lobby")).status, 404);
    let song = s.watch(&mia, "https://www.deezer.com/track/1", false, options("Lobby"));
    assert_eq!(song.status, 422, "a song is no playlist");
    assert_eq!(edit(&mia, json!({ "every": 5 })).status, 422);
    assert_eq!(edit(&mia, json!({ "take_over": true })).status, 403);
    assert_eq!(edit(&mia, json!({ "every": 6 })).ok()["every"], 6);
    let key = json!({ "name": "Tool", "role": "admin", "stations": null });
    let key = s.api(&admin, "POST", "/api-keys", key).ok()["key"].as_str().unwrap().to_owned();
    let tool = Client::default().with("authorization", &format!("Bearer {key}"));
    assert_eq!(s.watch(&tool, link, false, options("Lobby")).status, 409);

    // Paused by a person, and looked at again.
    assert_eq!(edit(&mia, json!({ "paused": true })).ok()["paused"], "person");
    assert_eq!(s.api(&mia, "POST", &format!("{one}/check"), Value::Null).status, 409);
    edit(&mia, json!({ "paused": false })).ok();
    assert_eq!(s.looked(&mia, id)["paused"], Value::Null);

    // What Mia may not do any more does not happen.
    rule(json!([pool]));
    assert_eq!(s.look(&admin, id)["paused"], "folder");
    rule(json!([lobby]));
    let role = |role: &str| {
        let user = json!({ "name": "Mia", "role": role, "stations": [lobby] });
        s.api(&admin, "PUT", &format!("/users/{mia_id}"), user).ok();
    };
    role("operator");
    fake.set(|b| b.list = Some(2));
    edit(&admin, json!({ "paused": false })).ok();
    assert_eq!(s.looked(&admin, id)["paused"], "owner_role");
    role("manager");
    s.api(&admin, "DELETE", &format!("{path}/{playlist}"), Value::Null).ok();
    edit(&admin, json!({ "paused": false })).ok();
    assert_eq!(s.looked(&admin, id)["paused"], "playlist");
    edit(&admin, json!({ "options": options("Lobby") })).ok();
    s.api(&admin, "DELETE", &format!("/users/{mia_id}"), Value::Null).ok();
    edit(&admin, json!({ "paused": false })).ok();
    let w = s.looked(&admin, id);
    assert_eq!((&w["paused"], &w["owner"]), (&json!("owner_gone"), &Value::Null));
    assert_eq!(s.list(&admin, "history")["total"], 0, "nothing was downloaded meanwhile");

    let w = edit(&admin, json!({ "take_over": true, "paused": false })).ok();
    assert_eq!(w["owner"], "Boss");
    assert_eq!(s.looked(&admin, id)["paused"], Value::Null);
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["done"]);
    assert_eq!(history["batches"][0]["created_by"], "Boss");
    s.api(&admin, "DELETE", &one, Value::Null).ok();
    assert_eq!(s.watched(&admin, id), Value::Null);
    assert_eq!(s.list(&admin, "history")["total"], 1);
    let audit = s.api(&admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(["watch.create", "watch.take_over", "watch.delete"].iter().all(|a| audit.contains(a)));
    s.shut_down();
}

#[test]
fn a_watched_playlist_gives_nobody_more_rights() {
    let (s, _fake, admin) = installed();
    let station =
        |name: &str| s.api(&admin, "POST", "/stations", json!({ "name": name })).ok()["id"].clone();
    let (lobby, pool) = (station("Lobby"), station("Pool"));
    let mia = json!({ "name": "Mia", "password": PASSWORD, "role": "manager",
        "stations": [lobby] });
    s.api(&admin, "POST", "/users", mia).ok();
    let login = json!({ "name": "Mia", "password": PASSWORD });
    let mia = s.session(&s.api(&Client::default(), "POST", "/login", login));
    let edit = |client: &Client, id: &Value, body: Value| {
        s.api(client, "PATCH", &format!("{W}/{id}"), body)
    };
    let rules = || s.app.store.folder_rules().unwrap().0;

    // Other sites are only for administrators, also through what one of them watches.
    let settings = json!({ "settings": { "other_sites": true } });
    s.api(&admin, "PATCH", MODULE, settings).ok();
    let preferences = options("Shared");
    let store = &s.app.store;
    let boss = store.users().unwrap()[0].id;
    let other = store
        .create_watch(
            &rustycast_store::NewWatch {
                title: "Elsewhere",
                link: "https://example.com/list",
                source: Source::Other,
                options: &serde_json::from_value(preferences).unwrap(),
                every: 24,
                owner: boss,
                incomplete: false,
            },
            &[],
            false,
        )
        .unwrap();
    let other = json!(other);
    let refused = (403, "other_sites_admin".into());
    for body in
        [json!({ "options": options("Lobby") }), json!({ "every": 6 }), json!({ "paused": false })]
    {
        assert_eq!(edit(&mia, &other, body.clone()).code(), refused, "{body}");
    }
    let check = |client: &Client, id: &Value| {
        s.api(client, "POST", &format!("{W}/{id}/check"), Value::Null)
    };
    assert_eq!(check(&mia, &other).code(), refused);
    assert_eq!(edit(&mia, &other, json!({ "paused": true })).ok()["paused"], "person");

    // A look, or a change that is refused, does not take a folder away from others.
    let link = "https://www.deezer.com/playlist/3";
    std::fs::create_dir_all(s.dir.path().join("media/Music/Pool")).unwrap();
    let mine = s.watch(&mia, link, false, options("Music")).ok();
    assert!(rules().is_empty());
    std::fs::remove_dir_all(s.dir.path().join("media/Music")).unwrap();
    s.look(&mia, &mine["id"]);
    let mut wrong = options("Fresh");
    wrong["playlist"] = json!(77);
    assert_eq!(edit(&mia, &mine["id"], json!({ "options": wrong })).status, 404);
    assert!(rules().is_empty());

    // It stays in the hands of its owner if something inside is limited.
    s.app.store.set_folder_stations("Music/Pool", Some(&[pool.as_i64().unwrap()])).unwrap();
    assert_eq!(edit(&mia, &mine["id"], json!({ "every": 6 })).ok()["every"], 6);
    assert_eq!(edit(&mia, &mine["id"], json!({ "options": options("Fresh") })).status, 200);
    assert_eq!(rules().len(), 2, "a new folder belongs to whoever makes it");
    s.shut_down();
}

#[test]
fn files_are_named_as_somebody_wants() {
    let (s, _fake, admin) = installed();
    let named =
        |name: &str| json!({ "format": "mp3", "quality": 128, "folder": "Numbered", "name": name });
    let list = "https://www.youtube.com/playlist?list=PLmixed";
    for wrong in ["{artist}", "{title}/x", "{title} {bpm}"] {
        assert_eq!(s.get(&admin, list, &[0], named(wrong)).status, 422, "{wrong}");
    }
    // The number is the place among the chosen ones. What is not known leaves no trace.
    s.get(&admin, list, &[0, 2], named("{n} {title} [{album}]")).ok();
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["done", "done"], "{history}");
    let folder = s.dir.path().join("media/Numbered");
    for name in ["01 Song 1 [Album 1].mp3", "02 Song 4.mp3"] {
        assert!(folder.join(name).exists(), "{name}");
    }

    // Songs that are added later have no place.
    let list = "https://www.deezer.com/playlist/1";
    // Spaces make a format too long only until they are cut off.
    let padded = format!("{{n}} {{title}}{}", " ".repeat(200));
    for numbered in ["{n} {title}", &padded] {
        assert_eq!(s.watch(&admin, list, false, named(numbered)).status, 422, "{numbered}");
    }
    let mut options = named("{title}");
    options["folder"] = json!("Watched");
    let w = s.watch(&admin, list, false, options).ok();
    assert_eq!(w["options"]["name"], "{title}");
    for numbered in ["{title} ({n})", &padded] {
        let change = json!({ "options": named(numbered) });
        let path = format!("{W}/{}", w["id"]);
        assert_eq!(s.api(&admin, "PATCH", &path, change).status, 422, "{numbered}");
    }
    // The numbers for downloads are not lost to a list that cannot have them.
    let last = s.list(&admin, "queue")["options"].clone();
    assert_eq!(
        (&last["name"], &last["folder"]),
        (&json!("{n} {title} [{album}]"), &json!("Watched"))
    );
    s.shut_down();
}

#[test]
fn names_written_by_hand_count_more() {
    let (s, _fake, admin) = installed();
    let get = |link: &str, names: Value| {
        let preview = s.preview(&admin, link).ok()["id"].clone();
        let options = json!({ "format": "mp3", "quality": 128, "folder": "Mine" });
        let body = json!({ "preview": preview, "songs": [0], "names": names, "options": options });
        s.api(&admin, "POST", D, body)
    };
    let list = "https://www.youtube.com/playlist?list=PLmixed";
    assert_eq!(get(list, json!([{ "song": 0, "title": "  " }])).status, 422);
    // Names for a song that is not chosen do no harm.
    let names = json!([
        { "song": 0, "title": " Better\n", "artist": "Someone" },
        { "song": 1, "title": "Not chosen" }
    ]);
    get(list, names).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(
        (&done["song"]["title"], &done["names"]["title"]),
        (&json!("Song 1"), &json!("Better"))
    );
    let folder = s.dir.path().join("media/Mine");
    let tags = Tags::read(&folder.join("Someone - Better.mp3")).unwrap();
    assert_eq!(
        (tags.title.as_deref(), tags.artist.as_deref(), tags.album.as_deref()),
        (Some("Better"), Some("Someone"), Some("Album 1"))
    );
    assert_eq!(s.preview(&admin, list).ok()["songs"][0]["track"], done["track"], "still known");
    // Without an artist, that of the preview stays. An empty one, further down, means none.
    get(list, json!([{ "song": 0, "title": "Again" }])).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!(done["names"]["artist"], "Band 1, Guest", "{done}");
    assert!(folder.join("Band 1, Guest - Again.mp3").exists());

    // The song is looked for with the names of the catalogue.
    let names = json!([{ "song": 0, "title": "Otra", "artist": "" }]);
    get("https://www.deezer.com/track/2", names).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!((&done["state"], &done["choice"]["id"]), (&json!("done"), &json!("song0000002")));
    assert!(folder.join("Otra.mp3").exists());

    // They are still there when somebody has to say which video it is.
    let names = json!([{ "song": 0, "title": "Mine alone", "artist": "Me" }]);
    get(&format!("https://open.spotify.com/track/Fake{:018}", 9), names).ok();
    s.wait("the question", || s.list(&admin, "queue")["choices"] == 1);
    let asks = s.list(&admin, "choice")["downloads"][0].clone();
    assert_eq!(asks["names"]["title"], "Mine alone");
    let path = format!("{D}/{}/choose", asks["id"]);
    s.api(&admin, "POST", &path, json!({ "candidate": 0 })).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!(done["state"], "done", "{done}");
    let tags = Tags::read(&folder.join("Me - Mine alone.mp3")).unwrap();
    assert_eq!(tags.title.as_deref(), Some("Mine alone"));

    // And after another attempt.
    let names = json!([{ "song": 0, "title": "Kept", "artist": "Me" }]);
    get(&video("private0001"), names).ok();
    let failed = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!(failed["state"], "failed", "{failed}");
    s.api(&admin, "POST", &format!("{D}/{}/retry", failed["id"]), Value::Null).ok();
    let again = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!((&again["id"], &again["names"]["title"]), (&failed["id"], &json!("Kept")));
    s.shut_down();
}

/// Options that split what is longer than 10 seconds.
fn splitting(folder: &str, split: Value) -> Value {
    let (mut all, mut wanted) = (options(folder), json!({ "longer_than": 10 }));
    wanted.as_object_mut().unwrap().extend(split.as_object().unwrap().clone());
    all["split"] = wanted;
    all
}

impl Server {
    fn split_of(&self, client: &Client, state: &str) -> Value {
        let mut found = Value::Null;
        self.wait("the split", || {
            let list = self.api(client, "GET", "/splits", Value::Null).ok();
            let all = list["splits"].as_array().unwrap();
            found = all.iter().find(|s| s["state"] == state).cloned().unwrap_or_default();
            found != Value::Null
        });
        self.api(client, "GET", &format!("/splits/{}", found["id"]), Value::Null).ok()
    }

    fn recordings(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("recordings")).map_or(0, Iterator::count)
    }
}

#[test]
fn a_long_recording_arrives_as_songs() {
    let (s, fake, admin) = installed();
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(320, 180, image::Rgb([30, 200, 30]))
        .write_to(&mut picture, image::ImageFormat::Jpeg)
        .unwrap();
    fake.set(|b| b.picture = picture.into_inner());
    let station = s.api(&admin, "POST", "/stations", json!({ "name": "Lobby" })).ok()["id"].clone();
    let path = format!("/stations/{station}/playlists");
    let list =
        |name: &str| s.api(&admin, "POST", &path, json!({ "name": name })).ok()["id"].clone();
    let (first, second) = (list("First"), list("Second"));

    let preview = s.preview(&admin, &video("album000001")).ok();
    assert_eq!(preview["songs"][0]["parts"], 3);
    assert_eq!(s.preview(&admin, &video("times000001")).ok()["songs"][0]["parts"], 3);
    assert_eq!(s.preview(&admin, &video("song0000001")).ok()["songs"][0]["parts"], 0);

    let mut wanted = splitting("Albums", json!({ "review": false }));
    wanted["playlist"] = first.clone();
    wanted["format"] = json!("mp3");
    // A short one arrives as always.
    s.get(&admin, &video("song0000001"), &[0], wanted.clone()).ok();
    s.get(&admin, &video("album000001"), &[0], wanted.clone()).ok();
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["done", "done"], "{history}");
    let folder = s.dir.path().join("media/Albums");
    assert!(folder.join("Band 1 - Song 1.mp3").exists());
    let tags = Tags::read(&folder.join("Guest - Second.mp3")).unwrap();
    assert_eq!((tags.artist.as_deref(), tags.album.as_deref()), (Some("Guest"), Some("Song 1")));
    assert!(folder.join("Band 1 - First.mp3").exists());
    let track = &history["downloads"][0]["track"];
    let cover = s.api(&admin, "GET", &format!("/tracks/{track}/artwork"), Value::Null);
    let cover = image::load_from_memory(&cover.body).unwrap();
    assert_eq!((cover.width(), cover.height()), (180, 180));
    let tracks = |of: &Value| {
        let all = s.api(&admin, "GET", &path, Value::Null).ok();
        let all = all.as_array().unwrap().clone();
        all.iter().find(|p| p["id"] == *of).unwrap()["tracks"].clone()
    };
    assert_eq!(tracks(&first), 4);
    let done = s.split_of(&admin, "done");
    assert_eq!(done["id"], history["downloads"][0]["split"]);
    assert_eq!(s.recordings(), 0);

    // The recording is known, and all of its songs come into another playlist.
    assert!(s.preview(&admin, &video("album000001")).ok()["songs"][0]["track"].is_i64());
    let batch = s.app.store.download_batch(history["downloads"][0]["batch"].as_i64().unwrap());
    let mut options = batch.unwrap().options;
    options.playlist = second.as_i64();
    let song: rustycast_downloads::song::Song =
        serde_json::from_value(history["downloads"][0]["song"].clone()).unwrap();
    let batch = rustycast_store::NewBatch {
        title: "Again",
        link: &song.url,
        source: song.source,
        options: &options,
        folder: "Albums",
        created_by: "Boss",
        watch: None,
    };
    let new = rustycast_store::NewSong { song: song.clone(), again: false, names: None };
    // Also while nothing has been analyzed yet.
    let c = rusqlite::Connection::open(s.dir.path().join("rustycast.db")).unwrap();
    c.execute("UPDATE track SET duration = NULL", []).unwrap();
    s.app.store.add_downloads(&batch, &[new]).unwrap();
    s.api(&admin, "POST", &format!("{D}/resume"), Value::Null).ok();
    s.wait("the known one", || s.list(&admin, "history")["downloads"][0]["state"] == "skipped");
    assert_eq!(tracks(&second), 3);
    s.shut_down();
}

#[test]
fn a_recording_waits_for_somebody() {
    let (s, _fake, admin) = installed();
    s.get(
        &admin,
        &video("times000002"),
        &[0],
        splitting("New", json!({ "name": " {n}. {title}" })),
    )
    .ok();
    let split = s.split_of(&admin, "review");
    assert_eq!((&split["method"]["kind"], &split["songs"]), (&json!("tracklist"), &json!(3)));
    assert_eq!((&split["options"]["folder"], &split["track"]), (&json!("New"), &Value::Null));
    // It is not finished, but the queue goes on with others.
    s.get(&admin, &video("song0000001"), &[0], options("")).ok();
    s.wait("the next song", || s.list(&admin, "history")["total"] == 1);
    let waiting = s.list(&admin, "queue")["downloads"][0].clone();
    assert_eq!((&waiting["state"], &waiting["split"]), (&json!("splitting"), &split["id"]));
    assert_eq!(s.recordings(), 1);
    let audio = s.api(&admin, "GET", &format!("/splits/{}/audio", split["id"]), Value::Null);
    assert_eq!(audio.status, 200);

    // The module can go. FFmpeg of the system finishes it.
    s.api(&admin, "DELETE", MODULE, Value::Null).ok();
    s.module_idle(&admin, "the removal");
    assert_eq!(s.recordings(), 1);
    let path = format!("/splits/{}/apply", split["id"]);
    s.api(&admin, "POST", &path, json!({ "version": split["version"] })).ok();
    s.split_of(&admin, "done");
    assert!(s.dir.path().join("media/New/03. Third.opus").exists());
    let download = s.app.store.download(waiting["id"].as_i64().unwrap()).unwrap();
    assert_eq!(download.state, rustycast_store::DownloadState::Done);
    assert_eq!(s.recordings(), 0);
    s.shut_down();
}

#[test]
fn nobody_has_to_keep_a_recording() {
    let (s, _fake, admin) = installed();
    let get =
        |id: &str| s.get(&admin, &video(id), &[0], splitting("", json!({}))).ok()["id"].clone();
    // Given up where the parts are, and where the downloads are.
    get("album000003");
    let split = s.split_of(&admin, "review");
    s.api(&admin, "DELETE", &format!("/splits/{}", split["id"]), Value::Null).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["cancelled"]);
    assert_eq!(s.recordings(), 0);
    let batch = get("album000004");
    let split = s.split_of(&admin, "review");
    // What has to be chosen is something else.
    s.api(&admin, "POST", &format!("{D}/batches/{batch}/cancel?view=choice"), Value::Null).ok();
    assert_eq!(s.recordings(), 1);
    s.api(&admin, "POST", &format!("{D}/batches/{batch}/cancel"), Value::Null).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["cancelled", "cancelled"]);
    let path = format!("/splits/{}", split["id"]);
    assert_eq!(s.api(&admin, "GET", &path, Value::Null).ok()["state"], "discarded");
    assert_eq!(s.recordings(), 0);

    for (split, field) in [
        (json!({ "longer_than": 5 }), "10 seconds"),
        (json!({ "name": "{artist}" }), "the number or the title"),
        (json!({ "method": { "kind": "interval", "seconds": 1 } }), "limits"),
    ] {
        let refused = s.get(&admin, &video("album000005"), &[0], splitting("", split));
        assert_eq!(refused.status, 422);
        assert!(String::from_utf8_lossy(&refused.body).contains(field), "{field}");
    }
    s.shut_down();
}

#[test]
fn silence_between_songs_is_enough() {
    let (s, _fake, admin) = installed();
    s.get(&admin, &video("tape0000001"), &[0], splitting("", json!({ "review": false }))).ok();
    assert_eq!(all(&s.downloaded(&admin), "state"), ["done"]);
    assert!(s.dir.path().join("media/Band 1 - Song 1 3.opus").exists());
    // Where nothing is clear, somebody has to look all the same.
    s.get(&admin, &video("tape0000002"), &[0], {
        splitting("", json!({ "review": false, "method": { "kind": "chapters" } }))
    })
    .ok();
    assert_eq!(s.split_of(&admin, "review")["error"], "nothing_found");
    s.shut_down();
}
