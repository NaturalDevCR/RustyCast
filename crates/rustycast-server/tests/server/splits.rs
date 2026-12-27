//! Long recordings that become several songs. FFmpeg comes from the system.

use rustycast_downloads::split::level;
use rustycast_store::{SplitState, now};

use super::*;

const GAP: f32 = 2.5;
/// Seconds of each song. The first cut is at 62 + 2.5 / 2.
const SONGS: [f32; 3] = [62.0, 64.0, 61.0];

/// Tones with silence between them.
fn recording(dir: &std::path::Path, name: &str, songs: &[f32]) -> PathBuf {
    const RATE: usize = 16_000;
    let mut samples: Vec<u8> = Vec::new();
    for (i, secs) in songs.iter().enumerate() {
        if i > 0 {
            samples.resize(samples.len() + (GAP * RATE as f32) as usize * 2, 0);
        }
        let hz = 300.0 * (i + 1) as f32;
        samples.extend((0..(secs * RATE as f32) as usize).flat_map(|n| {
            let t = n as f32 / RATE as f32;
            (((t * hz * std::f32::consts::TAU).sin() * 8000.0) as i16).to_le_bytes()
        }));
    }
    let (rate, size) = (RATE as u32, samples.len() as u32);
    let mut wav = Vec::from(*b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(samples);
    let path = dir.join("media").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, wav).unwrap();
    path
}

/// A server with one recording, and its track.
fn with_recording() -> (Server, Client, i64) {
    let dir = tempfile::tempdir().unwrap();
    recording(dir.path(), "Live/Band - Concert.wav", &SONGS);
    let s = Server::open(dir);
    let admin = s.admin();
    let track = s.track(&admin, "Live/Band - Concert.wav");
    (s, admin, track)
}

impl Server {
    fn tracks(&self, client: &Client) -> Vec<Value> {
        let all = self.api(client, "GET", "/tracks?limit=100&sort=path", Value::Null).ok();
        all["tracks"].as_array().unwrap().clone()
    }

    /// Waits until a file has been analyzed.
    fn track(&self, client: &Client, path: &str) -> i64 {
        let mut id = None;
        self.wait(path, || {
            let tracks = self.tracks(client);
            let track = tracks.iter().find(|t| t["path"] == path && t["analysis"] == "done");
            id = track.and_then(|t| t["id"].as_i64());
            id.is_some()
        });
        id.unwrap()
    }

    fn split(&self, client: &Client, track: i64) -> i64 {
        let answer = self.api(client, "POST", &format!("/tracks/{track}/split"), json!({}));
        assert_eq!(answer.status, 201, "{}", String::from_utf8_lossy(&answer.body));
        answer.json()["id"].as_i64().unwrap()
    }

    fn see(&self, client: &Client, id: i64) -> Value {
        self.api(client, "GET", &format!("/splits/{id}"), Value::Null).ok()
    }

    /// Waits until a split is in a state.
    fn reach(&self, client: &Client, id: i64, state: &str) -> Value {
        self.wait(state, || {
            let now = self.see(client, id);
            assert!(now["state"] == state || now["state"] != "failed", "{now}");
            now["state"] == state
        });
        self.see(client, id)
    }

    fn change(&self, client: &Client, split: &Value, mut body: Value) -> Answer {
        body["version"] = split["version"].clone();
        self.api(client, "PATCH", &format!("/splits/{}", split["id"]), body)
    }

    fn apply(&self, client: &Client, split: &Value) -> Answer {
        let body = json!({ "version": split["version"] });
        self.api(client, "POST", &format!("/splits/{}/apply", split["id"]), body)
    }

    fn person(&self, admin: &Client, name: &str, role: &str, stations: Value) -> Client {
        let user = json!({ "name": name, "password": PASSWORD, "role": role,
            "stations": stations });
        self.api(admin, "POST", "/users", user).ok();
        let login = json!({ "name": name, "password": PASSWORD });
        self.session(&self.api(&Client::default(), "POST", "/login", login))
    }
}

/// The parts as they are sent back.
fn parts(split: &Value) -> Vec<Value> {
    let part = |p: &Value| {
        json!({ "start": p["start"], "title": p["title"], "artist": p["artist"],
            "selected": p["selected"] })
    };
    split["parts"].as_array().unwrap().iter().map(part).collect()
}

fn with(options: &Value, key: &str, value: Value) -> Value {
    let mut options = options.clone();
    options[key] = value;
    options
}

fn near(value: &Value, expected: f64) {
    assert!((value.as_f64().unwrap() - expected).abs() < 0.2, "{value} instead of {expected}");
}

#[test]
fn a_file_of_the_library_becomes_several_songs() {
    let (s, admin, track) = with_recording();
    let id = s.split(&admin, track);
    let split = s.reach(&admin, id, "review");
    assert_eq!(split["method"]["kind"], "silence");
    assert_eq!((&split["error"], &split["editable"]), (&Value::Null, &json!(true)));
    let found = split["parts"].as_array().unwrap();
    assert_eq!(found.len(), 3, "{split}");
    near(&found[1]["start"], 63.25);
    near(&found[2]["start"], 129.75);
    assert_eq!((&found[0]["title"], &found[0]["artist"]), (&json!("Concert 1"), &json!("Band")));
    assert_eq!(found[2]["file"], "03 - Band - Concert 3.flac");
    assert_eq!(split["options"]["folder"], "Live");
    // Again, it is the same one.
    let again = s.api(&admin, "POST", &format!("/tracks/{track}/split"), json!({}));
    assert_eq!((again.status, again.json()["id"].as_i64()), (200, Some(id)));

    // The curve and the sound for the panel.
    let levels = s.api(&admin, "GET", &format!("/splits/{id}/levels"), Value::Null);
    assert_eq!(levels.body.len(), 1920);
    assert!(level(levels.body[100]) > -30.0 && level(levels.body[632]) < -80.0);
    let range = admin.clone().with("range", "bytes=0-3");
    let sound = s.api(&range, "GET", &format!("/splits/{id}/audio"), Value::Null);
    assert_eq!((sound.status, &sound.body[..]), (206, &b"RIFF"[..]));

    // Two parts are joined, one is left out, and the first has a name of its own.
    let list = parts(&split);
    let mut mine = vec![list[0].clone(), list[1].clone()];
    mine[0]["title"] = json!(" Hello: World? ");
    mine.push(json!({ "start": 150.0, "title": "Rest", "artist": "", "selected": false }));
    let mut options = with(&split["options"], "first", json!(7));
    options["format"] = json!("flac");
    options["album"] = json!("Live at Home");
    options["year"] = json!(1999);
    let changed = s.change(&admin, &split, json!({ "parts": mine, "options": options })).ok();
    let files: Vec<_> = changed["parts"].as_array().unwrap().iter().map(|p| &p["file"]).collect();
    assert_eq!(
        files,
        [
            &json!("07 - Band - Hello_ World_.flac"),
            &json!("08 - Band - Concert 2.flac"),
            &Value::Null
        ]
    );
    // Whoever still has the version before changes nothing.
    let late = s.change(&admin, &split, json!({ "parts": parts(&split) }));
    assert_eq!(late.code(), (409, "split_changed".into()));
    assert_eq!(s.apply(&admin, &split).code(), (409, "split_changed".into()));

    s.apply(&admin, &changed).ok();
    let done = s.reach(&admin, id, "done");
    assert!(done["parts"][0]["track"].is_i64() && done["parts"][2]["track"].is_null());
    let file = s.dir.path().join("media/Live/07 - Band - Hello_ World_.flac");
    let tags = Tags::read(&file).unwrap();
    assert_eq!((tags.title.as_deref(), tags.year), (Some("Hello: World?"), Some(1999)));
    assert_eq!(tags.album.as_deref(), Some("Live at Home"));
    let tracks = s.tracks(&admin);
    let paths: Vec<_> = tracks.iter().map(|t| t["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        [
            "Live/07 - Band - Hello_ World_.flac",
            "Live/08 - Band - Concert 2.flac",
            "Live/Band - Concert.wav"
        ]
    );
    let left = std::fs::read_dir(s.dir.path().join("cache/splits")).unwrap().count();
    assert_eq!(left, 0);
    assert_eq!(s.apply(&admin, &done).status, 409);
    let list = s.api(&admin, "GET", "/splits", Value::Null).ok();
    assert_eq!((&list["waiting"], &list["splits"][0]["state"]), (&json!(0), &json!("done")));
    s.shut_down();
}

#[test]
fn other_ways_find_other_parts() {
    let (s, admin, track) = with_recording();
    let id = s.split(&admin, track);
    let split = s.reach(&admin, id, "review");
    let detect = |split: &Value, method: Value| {
        let body = json!({ "version": split["version"], "method": method });
        s.api(&admin, "POST", &format!("/splits/{id}/detect"), body)
    };
    let text = "Setlist\n0:00 Opener\n1:03 Guest - Middle\n2:10 Last";
    let listed = detect(&split, json!({ "kind": "tracklist", "text": text })).ok();
    let names: Vec<_> = listed["parts"].as_array().unwrap().iter().map(|p| &p["file"]).collect();
    assert_eq!(
        names,
        ["01 - Band - Opener.flac", "02 - Guest - Middle.flac", "03 - Band - Last.flac"]
            .map(|n| json!(n))
            .iter()
            .collect::<Vec<_>>()
    );
    for (method, why) in [
        (json!({ "kind": "tracklist", "text": "0:00 A\n9:00 B" }), "the time in line 2"),
        (json!({ "kind": "chapters" }), "fewer than two parts"),
        (json!({ "kind": "interval", "seconds": 1 }), "a number is outside"),
    ] {
        let answer = detect(&listed, method);
        let message = answer.json()["message"].as_str().unwrap().to_owned();
        assert!(answer.status == 422 && message.starts_with(why), "{message}");
    }
    // Nothing of that changed anything.
    assert_eq!(s.see(&admin, id)["version"], listed["version"]);
    let by_time = detect(&listed, json!({ "kind": "interval", "seconds": 50 })).ok();
    assert_eq!(by_time["parts"].as_array().unwrap().len(), 4);
    near(&by_time["parts"][3]["start"], 150.0);

    // What cannot work is refused.
    let options = &by_time["options"];
    for (body, why) in [
        (json!({ "options": with(options, "quality", json!(5)) }), "the quality"),
        (json!({ "options": with(options, "folder", json!("../x")) }), "`..`"),
        (json!({ "options": with(options, "name", json!("{artist}")) }), "the format of names"),
        (json!({ "options": with(options, "first", json!(100_000)) }), "the first number"),
        (json!({ "parts": [] }), "there can be up to 300 parts"),
    ] {
        let answer = s.change(&admin, &by_time, body);
        let message = answer.json()["message"].as_str().unwrap().to_owned();
        assert!(answer.status == 422 && message.starts_with(why), "{message}");
    }
    let none: Vec<Value> = parts(&by_time)
        .into_iter()
        .map(|mut p| {
            p["selected"] = json!(false);
            p
        })
        .collect();
    let none = s.change(&admin, &by_time, json!({ "parts": none })).ok();
    assert_eq!(s.apply(&admin, &none).status, 422);

    // Given up: the file stays.
    let path = format!("/splits/{id}");
    assert_eq!(s.api(&admin, "DELETE", &path, Value::Null).status, 204);
    assert_eq!(s.api(&admin, "DELETE", &path, Value::Null).status, 409);
    assert_eq!(s.see(&admin, id)["state"], "discarded");
    assert_eq!(s.tracks(&admin).len(), 1);
    s.shut_down();
}

#[test]
fn songs_replace_their_recording_everywhere() {
    let (s, admin, track) = with_recording();
    let station = s.api(&admin, "POST", "/stations", json!({ "name": "Lobby" })).ok()["id"].clone();
    let base = format!("/stations/{station}/playlists");
    let playlist = s.api(&admin, "POST", &base, json!({ "name": "All" })).ok()["id"].clone();
    let tracks = format!("{base}/{playlist}/tracks");
    s.api(&admin, "POST", &tracks, json!({ "tracks": [track] })).ok();
    let id = s.split(&admin, track);
    let split = s.reach(&admin, id, "review");
    let mut options = with(&split["options"], "replace", json!(true));
    // The songs have to be where the original was.
    options["folder"] = json!("Elsewhere");
    let split = s.change(&admin, &split, json!({ "options": options })).ok();
    s.apply(&admin, &split).ok();
    let done = s.reach(&admin, id, "done");
    let songs: Vec<i64> =
        done["parts"].as_array().unwrap().iter().map(|p| p["track"].as_i64().unwrap()).collect();
    let entries = s.app.store.playlist_entries(playlist.as_i64().unwrap()).unwrap();
    assert_eq!(entries.iter().map(|e| e.track).collect::<Vec<_>>(), songs);
    assert!(s.app.store.track(track).unwrap().trashed_at.is_some());
    assert!(!s.dir.path().join("media/Elsewhere").exists());
    assert!(s.dir.path().join("media/Live/01 - Band - Concert 1.flac").is_file());
    s.shut_down();
}

#[test]
fn an_interruption_neither_loses_nor_repeats_songs() {
    let (s, admin, track) = with_recording();
    let id = s.split(&admin, track);
    s.reach(&admin, id, "review");
    // As if the server had ended after the first song.
    let first = s.dir.path().join("media/Live/01 - Band - Concert 1.flac");
    std::fs::copy(s.dir.path().join("media/Live/Band - Concert.wav"), &first).unwrap();
    let song =
        rustycast_server::library::import(&s.app, "Live/01 - Band - Concert 1.flac").unwrap();
    let mut split = s.app.store.split(id).unwrap();
    split.parts[0].track = Some(song);
    split.state = SplitState::Cutting;
    assert!(s.app.store.save_split(&mut split, None).unwrap());
    let dir = s.shut_down();
    std::fs::create_dir_all(dir.path().join("cache/splits/9")).unwrap();
    std::fs::create_dir_all(dir.path().join("recordings/9")).unwrap();
    let s = Server::open(dir);
    let done = s.reach(&admin, id, "done");
    assert_eq!(done["parts"][0]["track"], song);
    assert_eq!(s.tracks(&admin).len(), 4);
    assert!(!s.dir.path().join("cache/splits/9").exists());
    assert!(!s.dir.path().join("recordings/9").exists());
    s.shut_down();
}

#[test]
fn a_file_that_has_changed_is_measured_again() {
    let (s, admin, track) = with_recording();
    let id = s.split(&admin, track);
    let split = s.reach(&admin, id, "review");
    let mut mine = parts(&split);
    mine[0]["title"] = json!("Mine");
    let split = s.change(&admin, &split, json!({ "parts": mine })).ok();
    // Only the tags: the cuts are still right, and nobody has to look again.
    let tags = json!({ "genre": "Rock" });
    s.api(&admin, "PUT", &format!("/tracks/{track}/tags"), tags).ok();
    s.apply(&admin, &split).ok();
    assert_eq!(s.reach(&admin, id, "done")["parts"][0]["title"], "Mine");

    // Another recording.
    let id = s.split(&admin, track);
    let split = s.reach(&admin, id, "review");
    recording(s.dir.path(), "Live/Band - Concert.wav", &[70.0, 80.0]);
    // What is there already is not selected.
    let mut mine = parts(&split);
    mine.iter_mut().for_each(|p| p["selected"] = json!(true));
    let split = s.change(&admin, &split, json!({ "parts": mine })).ok();
    s.apply(&admin, &split).ok();
    let mut again = Value::Null;
    s.wait("another look", || {
        again = s.see(&admin, id);
        again["state"] == "review"
    });
    assert_eq!(
        (&again["error"], again["parts"].as_array().unwrap().len()),
        (&json!("source_changed"), 2)
    );

    // And one that is gone.
    std::fs::remove_file(s.dir.path().join("media/Live/Band - Concert.wav")).unwrap();
    s.apply(&admin, &again).ok();
    s.wait("the failure", || s.see(&admin, id)["state"] == "failed");
    assert_eq!(s.see(&admin, id)["error"], "source_gone");
    recording(s.dir.path(), "Live/Band - Concert.wav", &[70.0, 80.0]);
    let retry = s.api(&admin, "POST", &format!("/splits/{id}/retry"), Value::Null);
    assert_eq!(retry.status, 200);
    s.wait("another attempt", || matches!(s.see(&admin, id)["state"].as_str(), Some("done")));
    s.shut_down();
}

#[test]
fn everybody_splits_only_what_they_may_use() {
    let (s, admin, track) = with_recording();
    let station = |name: &str| {
        s.api(&admin, "POST", "/stations", json!({ "name": name })).ok()["id"].as_i64().unwrap()
    };
    let (lobby, pool) = (station("Lobby"), station("Pool"));
    s.app.store.set_folder_stations("Live", Some(&[lobby])).unwrap();
    let mia = s.person(&admin, "Mia", "manager", json!([lobby]));
    let ben = s.person(&admin, "Ben", "manager", json!([pool]));
    let tom = s.person(&admin, "Tom", "operator", json!([lobby]));
    let start = format!("/tracks/{track}/split");
    assert_eq!(s.api(&ben, "POST", &start, json!({})).status, 404);
    assert_eq!(s.api(&tom, "POST", &start, json!({})).status, 403);
    let id = s.split(&mia, track);
    let split = s.reach(&mia, id, "review");
    for (method, path, body) in [
        ("GET", "", Value::Null),
        ("PATCH", "", json!({ "version": split["version"] })),
        ("DELETE", "", Value::Null),
        ("POST", "/detect", json!({ "version": 1, "method": { "kind": "auto" } })),
        ("POST", "/apply", json!({ "version": split["version"] })),
        ("POST", "/retry", Value::Null),
        ("GET", "/levels", Value::Null),
        ("GET", "/audio", Value::Null),
    ] {
        let path = format!("/splits/{id}{path}");
        assert_eq!(s.api(&ben, method, &path, body.clone()).status, 404, "{method} {path}");
        assert_eq!(s.api(&tom, method, &path, body).status, 403, "{method} {path}");
    }
    let count = |client: &Client| {
        let list = s.api(client, "GET", "/splits", Value::Null).ok();
        (list["splits"].as_array().unwrap().len(), list["waiting"].as_i64().unwrap())
    };
    assert_eq!((count(&mia), count(&ben)), ((1, 1), (0, 0)));

    // A folder and a playlist of somebody else.
    s.app.store.set_folder_stations("Pool", Some(&[pool])).unwrap();
    let theirs =
        s.api(&admin, "POST", &format!("/stations/{pool}/playlists"), json!({ "name": "P" }));
    let theirs = theirs.ok()["id"].clone();
    let options = with(&split["options"], "folder", json!("Pool/New"));
    let split = s.change(&mia, &split, json!({ "options": options })).ok();
    assert_eq!(s.apply(&mia, &split).status, 404);
    let mut options = with(&split["options"], "folder", json!("Live"));
    options["playlist"] = theirs;
    let split = s.change(&mia, &split, json!({ "options": options })).ok();
    assert_eq!(s.apply(&mia, &split).status, 404);

    // A new folder belongs to whoever makes it.
    let mut options = with(&split["options"], "folder", json!("Mine"));
    options["playlist"] = Value::Null;
    let split = s.change(&mia, &split, json!({ "options": options })).ok();
    s.apply(&mia, &split).ok();
    s.reach(&mia, id, "done");
    assert_eq!(s.app.store.folder_rules().unwrap().stations("Mine"), Some(vec![lobby]));
    let log = s.api(&admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(log.contains("split.apply"), "{log}");
    s.shut_down();
}

#[test]
fn nobody_waits_forever() {
    let (s, admin, track) = with_recording();
    let id = s.split(&admin, track);
    s.reach(&admin, id, "review");
    let c = rusqlite::Connection::open(s.dir.path().join("rustycast.db")).unwrap();
    c.execute("UPDATE split SET expires_at = ?1", [now() - 1]).unwrap();
    rustycast_server::splits::daily(&s.app);
    assert_eq!(s.see(&admin, id)["state"], "discarded");
    assert_eq!(s.tracks(&admin).len(), 1);
    s.shut_down();
}
