//! Songs that fit the one before.

use rustycast_media::{Anchor, Energy, Grid, MusicalKey, Rhythm};
use rustycast_store::{AnalysisResult, CuePoints};

use super::*;

#[test]
fn the_auto_dj_prefers_songs_that_fit() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    // Two groups of three songs that do not fit each other.
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    for (i, song) in songs.as_array().unwrap().iter().enumerate() {
        let (bpm, key) = if i < 3 { (120.0, "8A") } else { (95.0, "3B") };
        let path = format!("/tracks/{}/rhythm", song["id"]);
        s.api(&admin, "PUT", &path, json!({ "bpm": bpm, "key": key })).ok();
    }
    let playlists = format!("/stations/{id}/playlists");
    let list = s.api(&admin, "GET", &playlists, Value::Null).ok()[0].clone();
    let mut settings = list["settings"].clone();
    settings["order"] = json!("weighted");
    let body = json!({ "name": list["name"], "settings": settings });
    s.api(&admin, "PUT", &format!("{playlists}/{}", list["id"]), body).ok();

    let path = format!("/stations/{id}/settings");
    let save = |harmonic: Value| {
        let mut station = s.api(&admin, "GET", &path, Value::Null).ok();
        station["settings"]["harmonic"] = harmonic;
        station["settings"]["separation"] =
            json!({ "track_minutes": 0, "artist_minutes": 0, "title_minutes": 0 });
        s.api(&admin, "PUT", &path, station)
    };
    let queue = || {
        let path = format!("/stations/{id}/queue?count=40");
        s.api(&admin, "GET", &path, Value::Null).ok().as_array().unwrap().clone()
    };
    let changes = |songs: &[Value]| songs.windows(2).filter(|w| w[0]["bpm"] != w[1]["bpm"]).count();

    for percent in [1.9, 12.1, -6.0] {
        assert_eq!(save(json!({ "enabled": true, "tempo_percent": percent })).status, 422);
    }
    save(json!({ "enabled": false })).ok();
    let songs = queue();
    assert!(changes(&songs) > 3, "without the option, anything can follow");
    let expected = if songs[0]["bpm"] == 120.0 { "8A" } else { "3B" };
    assert_eq!(songs[0]["key"], expected);

    let saved = save(json!({ "enabled": true })).ok();
    let harmonic = json!({ "enabled": true, "tempo_percent": 6.0 });
    assert_eq!(saved["settings"]["harmonic"], harmonic);
    assert_eq!(changes(&queue()), 0);

    // A song chosen by hand comes in any case, and the next ones follow it.
    let other = if queue()[0]["bpm"] == 120.0 { 5 } else { 0 };
    let track =
        s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"][other].clone();
    s.api(&admin, "POST", &format!("/stations/{id}/queue"), json!({ "track": track["id"] })).ok();
    let songs = queue();
    let chosen = songs.iter().position(|x| x["source"]["type"] == "queue").expect("in the queue");
    assert_eq!(songs[chosen]["track"], track["id"]);
    assert_eq!(changes(&songs[chosen..]), 0);
}

#[test]
fn upcoming_times_include_each_overlap_but_keep_the_song_length() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let songs = s.api(&admin, "GET", "/tracks", Value::Null).ok();
    for song in songs["tracks"].as_array().unwrap() {
        let path = format!("/tracks/{}/cue", song["id"]);
        let cue = json!({ "cue_in": 1.0, "cue_out": 7.0, "mix_at": 5.0 });
        s.api(&admin, "PUT", &path, cue).ok();
    }
    let path = format!("/stations/{id}/settings");
    for (fade, step) in [(2.0, 4), (0.0, 6)] {
        let mut station = s.api(&admin, "GET", &path, Value::Null).ok();
        station["settings"]["beat_match"] = json!(false);
        station["settings"]["crossfade_secs"] = json!(fade);
        s.api(&admin, "PUT", &path, station).ok();
        let queue = format!("/stations/{id}/queue?count=16");
        let items = s.api(&admin, "GET", &queue, Value::Null).ok();
        let tracks = items.as_array().unwrap();
        assert_eq!(tracks.len(), 16);
        assert!(tracks.iter().all(|t| t["seconds"] == 6.0));
        assert_eq!(
            tracks[15]["at"].as_i64().unwrap() - tracks[0]["at"].as_i64().unwrap(),
            15 * step
        );
    }
}

#[test]
fn the_queue_says_where_beats_will_match() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    // All fit together except for three: one is too fast, one has a key that clashes, and one is
    // much calmer.
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    let odd = [1, 3, 4].map(|i| songs[i]["id"].clone());
    let before_calm = songs[2]["id"].clone();
    for (i, song) in songs.as_array().unwrap().iter().enumerate() {
        let bpm = if i == 1 { 150.0 } else { 120.0 + i as f32 * 0.5 };
        let secs = song["duration"].as_f64().unwrap();
        let result = AnalysisResult {
            duration: secs,
            lufs: Some(-14.0),
            true_peak: -1.0,
            cue: CuePoints { cue_in: Some(0.0), cue_out: Some(secs), mix_at: Some(secs - 0.3) },
            waveform: vec![0; 1000],
            fingerprint: vec![],
            content_hash: vec![i as u8; 32],
            rhythm: Rhythm {
                bpm: Some(bpm as f64),
                bpm_confidence: 0.9,
                key: MusicalKey::parse(if i == 4 { "2B" } else { "8A" }),
                key_confidence: 0.5,
                grid: Grid::new(vec![Anchor { time: 0.1, bpm }]),
                bar_confidence: 0.5,
                structure: Default::default(),
                energy: Some(if i == 3 {
                    Energy { whole: 3.0, start: 2.0, end: 2.5 }
                } else {
                    Energy { whole: 7.5, start: 7.0, end: 8.0 }
                }),
            },
            tag_bpm: None,
            tag_key: None,
        };
        let path = song["path"].as_str().unwrap();
        s.app.store.save_analysis(song["id"].as_i64().unwrap(), path, &result).unwrap();
    }
    // Always in the same order, so that chance does not decide which songs meet.
    let playlists = format!("/stations/{id}/playlists");
    let list = s.api(&admin, "GET", &playlists, Value::Null).ok()[0].clone();
    let mut settings = list["settings"].clone();
    settings["order"] = json!("sequential");
    let body = json!({ "name": list["name"], "settings": settings });
    s.api(&admin, "PUT", &format!("{playlists}/{}", list["id"]), body).ok();

    let path = format!("/stations/{id}/settings");
    let save = |on: bool, crossfade: f64| {
        let mut station = s.api(&admin, "GET", &path, Value::Null).ok();
        station["settings"]["beat_match"] = json!(on);
        station["settings"]["crossfade_secs"] = json!(crossfade);
        let saved = s.api(&admin, "PUT", &path, station).ok();
        assert_eq!(saved["settings"]["beat_match"], on);
    };
    let queue = || {
        let path = format!("/stations/{id}/queue?count=30");
        s.api(&admin, "GET", &path, Value::Null).ok().as_array().unwrap().clone()
    };
    let matched = |songs: &[Value]| songs.iter().filter(|x| x["beat_match"] == true).count();

    save(false, 3.0);
    assert_eq!(matched(&queue()), 0);
    save(true, 1.0);
    assert_eq!(matched(&queue()), 0, "too short for a bar");
    save(true, 3.0);
    let songs = queue();
    for pair in songs.windows(2) {
        let fits =
            !pair.iter().any(|x| odd.contains(&x["track"])) || pair[0]["track"] == pair[1]["track"];
        assert_eq!(pair[1]["beat_match"], fits, "{pair:?}");
        assert_eq!(pair[1]["beat_outcome"] == "aligned", fits);
    }
    // Only the last song and the first one fit, once in every round.
    assert!(matched(&songs) >= 4, "{songs:?}");

    // Somebody corrects the calm one.
    let calm = songs.iter().find(|x| x["track"] == odd[1]).expect("in the queue");
    assert_eq!(calm["energy"], 3.0);
    let path = format!("/tracks/{}/rhythm", odd[1]);
    let set = |energy: Value| s.api(&admin, "PUT", &path, json!({ "energy": energy }));
    for energy in [0.9, 10.1] {
        assert_eq!(set(json!(energy)).status, 422);
    }
    let saved = set(json!(7.5)).ok()["energy"].clone();
    let expected = json!({ "value": 7.5, "manual": 7.5, "auto": 3.0, "start": 6.5, "end": 7.0 });
    assert_eq!(saved, expected);
    let now = queue();
    let meet = |w: &&[Value]| w[0]["track"] == before_calm && w[1]["track"] == odd[1];
    let pairs: Vec<_> = now.windows(2).filter(meet).collect();
    assert!(pairs.len() >= 4 && pairs.iter().all(|w| w[1]["beat_match"] == true), "{pairs:?}");
}

#[test]
fn the_dj_checks_the_real_grid_before_choosing_a_shared_tempo() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let tracks = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    // Leave two viable tracks, since the last playlist draw cannot repeat.
    // The other four look ideal by BPM but have no beats in their openings.
    for (i, t) in tracks.as_array().unwrap().iter().enumerate() {
        let bpm = if matches!(i, 1 | 2) { 132. } else { 120. };
        let result = AnalysisResult {
            duration: 120.,
            lufs: Some(-14.),
            true_peak: -1.,
            cue: CuePoints { cue_in: Some(0.), cue_out: Some(120.), mix_at: Some(119.) },
            waveform: vec![0; 1000],
            fingerprint: vec![],
            content_hash: vec![i as u8; 32],
            rhythm: Rhythm {
                bpm: Some(bpm),
                bpm_confidence: 0.9,
                key: MusicalKey::parse("8A"),
                key_confidence: 0.8,
                grid: Grid::steady(bpm as f32, if matches!(i, 1 | 2) { 0.1 } else { 40.1 }),
                bar_confidence: 0.9,
                ..Default::default()
            },
            tag_bpm: None,
            tag_key: None,
        };
        s.app
            .store
            .save_analysis(t["id"].as_i64().unwrap(), t["path"].as_str().unwrap(), &result)
            .unwrap();
    }
    let lists = format!("/stations/{id}/playlists");
    let mut list = s.api(&admin, "GET", &lists, Value::Null).ok()[0].clone();
    list["settings"]["order"] = json!("weighted");
    s.api(&admin, "PUT", &format!("{lists}/{}", list["id"]), list).ok();
    let path = format!("/stations/{id}/settings");
    let mut body = s.api(&admin, "GET", &path, Value::Null).ok();
    body["settings"]["beat_match"] = json!(true);
    body["settings"]["crossfade_secs"] = json!(8.);
    body["settings"]["separation"] =
        json!({"track_minutes":0,"artist_minutes":0,"title_minutes":0});
    body["settings"]["auto_dj"]["lookahead"] = json!(1);
    s.api(&admin, "PUT", &path, body).ok();
    let queue = format!("/stations/{id}/queue");
    s.api(&admin, "POST", &queue, json!({"track":tracks[0]["id"]})).ok();
    let q = s.api(&admin, "GET", &format!("{queue}?count=6"), Value::Null).ok();
    let index = q.as_array().unwrap().iter().position(|t| t["source"]["type"] == "queue").unwrap();
    let selected = &q[index + 1];
    assert_eq!(selected["bpm"], 132., "{q}");
    assert_eq!(selected["reason"], "beats");
    assert_eq!(selected["beat_outcome"], "shared_tempo");
    let preview = &selected["preview"];
    assert!(
        (preview["outgoing_speed"].as_f64().unwrap() * 120.
            - preview["speed"].as_f64().unwrap() * 132.)
            .abs()
            < 0.001
    );
    // Reading the forecast never records a live transition.
    assert_eq!(s.status(&admin, id)["beat_stats"], json!({}));
}

#[test]
fn the_song_on_air_shows_its_values() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let now = || {
        for _ in 0..200 {
            let all = s.api(&admin, "GET", "/stations", Value::Null).ok();
            let station = all.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
            if station["now"].is_object() {
                return station["now"].clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("nothing is on air");
    };
    // All songs, because the next one may begin at any time.
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    let correct = |body: Value| {
        for song in songs.as_array().unwrap() {
            let path = format!("/tracks/{}/rhythm", song["id"]);
            s.api(&admin, "PUT", &path, body.clone()).ok();
        }
    };
    let values = |x: Value| [x["bpm"].clone(), x["key"].clone(), x["energy"].clone()];
    now();
    correct(json!({ "bpm": 123.6, "key": "8A", "energy": 6.5 }));
    assert_eq!(values(now()), [json!(123.6), json!("8A"), json!(6.5)]);
    correct(json!({ "bpm": 61.8, "key": "8A", "energy": 6.5 }));
    assert_eq!(values(now())[0], 61.8, "a correction shows at once");
}

#[test]
fn planning_settings_are_checked_saved_and_explained() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let path = format!("/stations/{id}/settings");
    let mut station = s.api(&admin, "GET", &path, Value::Null).ok();
    let dj = &mut station["settings"]["auto_dj"];
    assert_eq!(dj["beat_mode"], "smart");
    assert_eq!(dj["use_votes"], false);
    assert_eq!(dj["lookahead"], 5);
    let mut body = station.clone();
    for (key, bad) in [("lookahead", 11), ("minimum_votes", 0), ("emergency_playlist", 9999)] {
        body["settings"]["auto_dj"][key] = json!(bad);
        assert_eq!(s.api(&admin, "PUT", &path, body).status, 422);
        body = station.clone();
    }
    let playlist =
        s.api(&admin, "GET", &format!("/stations/{id}/playlists"), Value::Null).ok()[0].clone();
    let list_id = &playlist["id"];
    let mut list = playlist.clone();
    list["settings"]["kind"] = json!({"type":"manual"});
    s.api(&admin, "PUT", &format!("/stations/{id}/playlists/{list_id}"), list).ok();
    body["settings"]["auto_dj"] = json!({
        "entry":station["settings"]["auto_dj"]["entry"],
        "beat_mode":"dj", "lookahead":8, "align_hour":true, "bass_swap":true,
        "use_votes":true,"minimum_votes":4, "emergency_playlist":list_id,
        "energy":[{"start":4.0,"end":11.0,"window":{"from":"20:00","to":"23:00","days":[]}}]
    });
    assert_eq!(s.api(&admin, "PUT", &path, body.clone()).status, 422);
    body["settings"]["auto_dj"]["energy"][0]["end"] = json!(8.0);
    s.api(&admin, "PUT", &path, body.clone()).ok();
    assert_eq!(
        s.api(&admin, "GET", &path, Value::Null).ok()["settings"]["auto_dj"],
        body["settings"]["auto_dj"]
    );
    let q = s.api(&admin, "GET", &format!("/stations/{id}/queue?count=3"), Value::Null).ok();
    assert_eq!(q[1]["reason"], "emergency", "{q}");
    assert_eq!(q[1]["source"]["type"], "emergency");
}

#[test]
fn the_forecast_uses_the_verse_length_and_exposes_the_transition_for_preview() {
    use rustycast_cues::{Section, SectionKind, Structure};
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let songs = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"].clone();
    for (i, t) in songs.as_array().unwrap().iter().enumerate() {
        let track = t["id"].as_i64().unwrap();
        let section = Section {
            time: 32.,
            kind: SectionKind::Verse,
            energy: 8.,
            pulse: true,
            phrase: true,
            confidence: 1.,
            soft_intro: true,
            vocal_in: Some(0.),
            ..Default::default()
        };
        let structure = Structure {
            sections: vec![section],
            phrases: vec![32., 108.],
            vocals: vec![[32., 55.]],
            energy: vec![2., 2., 2.],
            ..Default::default()
        };
        let a = AnalysisResult {
            duration: 120.,
            lufs: Some(-14.),
            true_peak: -1.,
            cue: CuePoints { cue_in: Some(0.), cue_out: Some(120.), mix_at: Some(116.) },
            waveform: vec![],
            fingerprint: vec![],
            content_hash: vec![i as u8; 32],
            rhythm: Rhythm {
                bpm: Some(120.),
                bpm_confidence: 0.9,
                grid: Grid::steady(120., 0.),
                key: MusicalKey::parse("8A"),
                bar_confidence: 0.6,
                energy: Some(Energy { whole: 7., start: 2., end: 8. }),
                structure,
                ..Default::default()
            },
            tag_bpm: None,
            tag_key: None,
        };
        s.app.store.save_analysis(track, t["path"].as_str().unwrap(), &a).unwrap();
        let url = format!("/tracks/{track}/structure");
        assert_eq!(s.api(&admin, "GET", &url, Value::Null).ok()["sections"][0]["kind"], "verse");
    }
    let path = format!("/stations/{id}/settings");
    let mut body = s.api(&admin, "GET", &path, Value::Null).ok();
    body["settings"]["auto_dj"]["entry"] = json!({"mode":"smart","max_skip":91});
    assert_eq!(s.api(&admin, "PUT", &path, body.clone()).status, 422);
    body["settings"]["auto_dj"]["entry"]["max_skip"] = json!(45);
    body["settings"]["crossfade_secs"] = json!(8.0);
    body["settings"]["beat_match"] = json!(true);
    s.api(&admin, "PUT", &path, body).ok();
    let q = s.api(&admin, "GET", &format!("/stations/{id}/queue?count=6"), Value::Null).ok();
    let next = &q[4];
    assert_eq!(next["entry"], "verse", "{q}");
    assert_eq!(next["cue_in"], 32.);
    assert_eq!(next["seconds"], 88.);
    assert_eq!(next["beat_match"], true);
    assert_eq!(next["preview"]["from_track"], q[3]["track"]);
    assert_eq!(next["preview"]["from_time"], 108.);
    // The verse starts immediately. The speed match lasts eight seconds
    // but a full eight-second fade would bury the first line.
    assert_eq!(next["preview"]["overlap"], 8.);
    assert_eq!(next["preview"]["fade_in"], 0.25);
    assert_eq!(next["preview"]["fade_out"], 0.25);
    assert_eq!(next["preview"]["kind"], "blend");
    assert_eq!(next["selection"]["tempo"], true);
    assert_eq!(next["at"].as_i64().unwrap() - q[3]["at"].as_i64().unwrap(), 76);
}

#[test]
fn corrected_sections_are_validated_and_can_be_undone() {
    let s = Server::new();
    let admin = s.admin();
    s.wait("analysis", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });
    let songs = s.api(&admin, "GET", "/tracks", Value::Null).ok();
    let id = songs["tracks"][0]["id"].as_i64().unwrap();
    let path = format!("/tracks/{id}/structure");
    let put = |marks: Value| s.api(&admin, "PUT", &path, json!({"marks":marks}));
    assert_eq!(put(json!([{"time":-2,"kind":"verse"}])).status, 422);
    assert_eq!(put(json!([{"time":90000,"kind":"rhythm"}])).status, 422);
    let data = put(json!([{"time":0.2,"kind":"rhythm"}])).ok();
    assert_eq!(data["sections"][0]["manual"], true);
    assert_eq!(s.api(&admin, "GET", &path, Value::Null).ok()["marks"][0]["time"], json!(0.2));
    assert_eq!(put(json!([])).ok()["marks"], json!([]));
}

#[test]
fn deep_analysis_declines_short_files_and_standard_still_works() {
    let s = Server::new();
    let admin = s.admin();
    s.wait("analysis", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });
    let id = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0]["id"].as_i64().unwrap();
    let path = format!("/tracks/{id}/structure");
    assert_eq!(s.api(&admin, "POST", &path, json!({"deep":true})).status, 422);
    assert_eq!(s.api(&admin, "POST", &path, json!({"deep":false})).ok()["deep"], false);
}

#[test]
#[ignore = "requires local model caches and a controlled WAV with speech at 20 seconds"]
fn separate_and_compare_local_models() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("media")).unwrap();
    let path = dir.path().join("media/probe.wav");
    std::fs::copy(std::env::var("RUSTYCAST_TEST_DEEP_WAV").unwrap(), &path).unwrap();
    let s = Server::open(dir);
    let admin = s.admin();
    let start = Instant::now();
    let id = loop {
        let song = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0].clone();
        if song["analysis"] == "done" {
            break song["id"].as_i64().unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(120));
        std::thread::sleep(Duration::from_millis(200));
    };
    let url = format!("/tracks/{id}/structure");
    let fast = s.api(&admin, "GET", &url, Value::Null).ok();
    println!("standard voice {} sections {}", fast["vocals"], fast["sections"]);
    let select = |deep| s.api(&admin, "POST", &url, json!({"deep":deep})).ok();
    let mut result = select(true);
    assert_eq!(result["processing"], true);
    while result["processing"] == true {
        assert!(start.elapsed() < Duration::from_secs(600));
        std::thread::sleep(Duration::from_millis(500));
        result = s.api(&admin, "GET", &url, Value::Null).ok();
    }
    assert_eq!(result["deep"], true);
    println!("deep voice {} sections {}", result["vocals"], result["sections"]);
    assert!((result["vocals"][0][0].as_f64().unwrap() - 20.).abs() < 0.6);
    assert_eq!(select(false)["sections"], fast["sections"]);
    assert_eq!(select(true)["sections"], result["sections"]);
}

#[test]
fn station_restores_all_modes_and_switching_keeps_each_count() {
    use rustycast_engine::{BeatMode::*, BeatOutcome::*};
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    s.app.store.count_beat(id, Smart, SharedTempo).unwrap();
    s.app.store.count_beat(id, Conservative, Tempo).unwrap();
    s.app.store.count_beat(id, Dj, Aligned).unwrap();
    let s = Server::open(s.shut_down());
    let path = format!("/stations/{id}/settings");
    for mode in ["conservative", "smart", "dj"] {
        let mut body = s.api(&admin, "GET", &path, Value::Null).ok();
        body["settings"]["beat_match"] = json!(true);
        body["settings"]["auto_dj"]["beat_mode"] = json!(mode);
        s.api(&admin, "PUT", &path, body).ok();
        let status = s.status(&admin, id);
        assert_eq!(status["beat_mode"], mode);
        assert_eq!(
            status["beat_stats_by_mode"],
            json!({
                "conservative":{"tempo":1},"smart":{"shared_tempo":1},"dj":{"aligned":1}
            })
        );
        assert_eq!(status["beat_stats"], json!({"tempo":1,"shared_tempo":1,"aligned":1}));
    }
}
