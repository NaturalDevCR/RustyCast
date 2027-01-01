use super::*;

const URL: &str = "/modules/deep";
#[test]
fn settings_survive_and_queue_requires_an_explicit_scope() {
    let s = Server::new();
    let admin = s.admin();
    let mut settings = s.api(&admin, "GET", URL, Value::Null).ok()["settings"].clone();
    assert_eq!(settings["automatic"], false);
    assert_eq!(settings["separator"], "demucs");
    assert_eq!(settings["stems"], false);
    let mut pending = settings.clone();
    pending["separator"] = json!("small");
    assert_eq!(s.api(&admin, "PATCH", URL, pending).status, 409);
    // A 0.20 client omits exclusions and the new performance controls.
    let mut old = settings.clone();
    for key in ["parallel", "gpu", "exclusions", "separator", "stems"] {
        old.as_object_mut().unwrap().remove(key);
    }
    settings["parallel"] = json!(5);
    assert_eq!(s.api(&admin, "PATCH", URL, settings.clone()).status, 422);
    settings["parallel"] = json!(1);
    settings["gpu"] = json!(true);
    settings["stems"] = json!(true);
    settings["exclusions"]["artists"] = json!("Local FM");
    s.api(&admin, "PATCH", URL, settings.clone()).ok();
    assert_eq!(s.api(&admin, "PATCH", URL, old).ok()["settings"], settings);
    for rules in [
        json!({"min_seconds":29}),
        json!({"max_seconds":601}),
        json!({"min_seconds":90,"max_seconds":65}),
        json!({"folders":"../outside"}),
    ] {
        let mut invalid = settings.clone();
        invalid["exclusions"] = rules;
        assert_eq!(s.api(&admin, "PATCH", URL, invalid).status, 422);
    }
    settings["threads"] = json!(0);
    assert_eq!(s.api(&admin, "PATCH", URL, settings.clone()).status, 422);
    settings["threads"] = json!(1);
    settings["start_hour"] = json!(23);
    s.api(&admin, "PATCH", URL, settings.clone()).ok();
    for body in [json!({}), json!({"all":true,"tracks":[1]})] {
        assert_eq!(s.api(&admin, "POST", "/modules/deep/queue", body).status, 422);
    }
    let s = Server::open(s.shut_down());
    assert_eq!(s.api(&admin, "GET", URL, Value::Null).ok()["settings"], settings);
    s.shut_down();
}

fn station_with_worker(dir: tempfile::TempDir, mb: u64) -> Server {
    let memory = rustycast_downloads::fake::set_memory(&dir.path().join("machine"), mb);
    Server::open_with(dir, |c| c.memory = memory)
}

#[test]
fn whole_library_queue_resumes_and_preserves_cached_results() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let module = dir.path().join("modules/deep");
    let bin = module.join("a/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(module.join("active"), "a").unwrap();
    fs::write(module.join("a/version.txt"), "test").unwrap();
    fs::write(bin.join("ffmpeg"), "").unwrap();
    fs::write(bin.join("ffprobe"), "").unwrap();
    fs::write(
        bin.join("python"),
        r#"#!/usr/bin/env python3
import json, os, sys, time
from pathlib import Path
assert os.environ["RUSTYCAST_DEEP_THREADS"] == "1"
if sys.argv[-1] == "--install-small":
    assert os.environ["RUSTYCAST_SEPARATOR"] == "small"
    Path(os.environ["RUSTYCAST_FISSION_DIR"]).mkdir()
    raise SystemExit(0)
assert sys.argv[-1] == "--serve"
with open(Path(__file__).with_name("starts"), "a") as f:
    print(os.getpid(), file=f)
for line in sys.stdin:
    path, root = json.loads(line)
    root = Path(root)
    if (root/"mix.f32").exists():
        assert (root/"mix.f32").stat().st_size == 31 * 48000 * 8
        (root/"tail.pcm").write_bytes((11 * 48000).to_bytes(8, "little") + bytes(7680000))
    (root/"progress.json").write_text('{"phase":"separating","device":"cpu","percent":42}')
    time.sleep(0.65)
    (root/"result.tmp").write_text('{"sections":[{"time":1,"kind":"intro"}],"vocals":[],"bars":[]}')
    (root/"result.tmp").rename(root/"result.json")
"#,
    )
    .unwrap();
    fs::set_permissions(bin.join("python"), fs::Permissions::from_mode(0o755)).unwrap();
    for (i, path) in ["a/first", "b/sub/second", "short"].into_iter().enumerate() {
        tone(
            dir.path().join(format!("media/{path}.wav")),
            220. + i as f32 * 50.,
            if i == 2 { 8. } else { 31. },
        );
    }
    let s = station_with_worker(dir, 512);
    let admin = s.admin();
    let queue = "/modules/deep/queue";
    let get = |s: &Server| s.api(&admin, "GET", URL, Value::Null).ok();
    s.wait("analysis", || {
        s.app.store.library_stats().is_ok_and(|v| v.tracks == 3 && v.pending == 0)
    });
    let mut settings = get(&s)["settings"].clone();
    settings["threads"] = json!(1);
    s.api(&admin, "PATCH", URL, settings.clone()).ok();
    let add = |s: &Server, body| s.api(&admin, "POST", queue, body).ok()["added"].clone();
    assert_eq!(add(&s, json!({"folder":"b"})), 1);
    assert_eq!(add(&s, json!({"all":true})), 1);
    assert_eq!(add(&s, json!({"all":true})), 0);
    assert_eq!(get(&s)["paused"], "memory");
    assert_eq!(get(&s)["queued"], 2);
    let browse = |s: &Server, filter: &str| {
        s.api(&admin, "GET", &format!("/tracks?filter=deep_{filter}"), Value::Null).ok()
    };
    assert_eq!(browse(&s, "queued")["total"], 2);
    assert_eq!(browse(&s, "running")["total"], 0);
    settings["exclusions"] = json!({"folders":"B/","files":"*IRST.wav"});
    assert_eq!(s.api(&admin, "PATCH", URL, settings.clone()).ok()["queued"], 0);
    assert_eq!(browse(&s, "excluded")["total"], 2);
    assert_eq!(add(&s, json!({"all":true})), 0);
    assert_eq!(add(&s, json!({"folder":"b"})), 0);
    let first = s.app.store.track_by_path("a/first.wav").unwrap().unwrap().id;
    assert_eq!(add(&s, json!({"tracks":[first]})), 0);
    assert_eq!(
        s.api(&admin, "POST", &format!("/tracks/{first}/structure"), json!({"deep":true})).status,
        409
    );
    settings["exclusions"] = json!({"files":"*skip*"});
    s.api(&admin, "PATCH", URL, settings.clone()).ok();
    assert_eq!(browse(&s, "eligible")["total"], 2);
    assert_eq!(add(&s, json!({"all":true})), 2);
    // An entry may become excluded without any change to the settings.
    let (next, _) = s.app.store.next_deep(&[]).unwrap().unwrap();
    let original = s.app.store.track(next).unwrap().path;
    s.app.store.move_track(next, "skip-this.wav").unwrap();
    assert_eq!(s.app.store.next_deep(&[]).unwrap(), Some((next, false)));
    s.app.store.move_track(next, &original).unwrap();
    assert_eq!(s.app.store.next_deep(&[]).unwrap(), Some((next, true)));
    settings["paused"] = json!(true);
    s.api(&admin, "PATCH", URL, settings.clone()).ok();
    let s = station_with_worker(s.shut_down(), 8192);
    assert_eq!(get(&s)["queued"], 2);
    assert_eq!(get(&s)["paused"], "manual");
    settings["paused"] = json!(false);
    settings["automatic"] = json!(true);
    s.api(&admin, "PATCH", URL, settings).ok();
    s.wait("current track", || {
        let q = s.api(&admin, "GET", queue, Value::Null).ok();
        if q["running"].is_null() {
            return false;
        }
        let job = &q["jobs"][0];
        assert_eq!(job["id"], q["running"]);
        if job["percent"] != 42 {
            return false;
        }
        assert_eq!(job["phase"], "separating");
        assert_eq!(browse(&s, "running")["total"], 1);
        assert_eq!(browse(&s, "queued")["total"], 1);
        assert!(!q["current"]["title"].as_str().unwrap().is_empty());
        assert!(q["current"]["path"].as_str().unwrap().ends_with(".wav"));
        true
    });
    s.wait("bulk analysis", || get(&s)["queued"] == 0 && get(&s)["running"].is_null());
    assert_eq!(add(&s, json!({"all":true})), 0, "{:?}", get(&s));
    let cached = |path: &str| {
        s.app
            .store
            .track_by_path(path)
            .unwrap()
            .is_some_and(|t| s.app.store.structure(t.id).unwrap().cached)
    };
    assert_eq!(fs::read_to_string(bin.join("starts")).unwrap().lines().count(), 1);
    assert!(cached("a/first.wav") && cached("b/sub/second.wav") && !cached("short.wav"));
    s.api(&admin, "POST", &format!("/tracks/{first}/structure"), json!({"deep":false})).ok();
    let done = browse(&s, "done");
    assert_eq!(done["total"], 2);
    assert_eq!(done["tracks"][0]["deep"], "done");
    let mut upgrade = get(&s)["settings"].clone();
    upgrade["stems"] = json!(true);
    s.api(&admin, "PATCH", URL, upgrade.clone()).ok();
    assert_eq!(add(&s, json!({"folder":"a"})), 1);
    s.wait("cached track upgraded", || get(&s)["running"].is_null() && get(&s)["queued"] == 0);
    assert!(!s.app.store.structure(first).unwrap().deep);
    let selection = format!("/tracks/{first}/structure");
    s.api(&admin, "POST", &selection, json!({"deep":true})).ok();
    let details = s.api(&admin, "GET", &selection, Value::Null).ok();
    assert_eq!(details["separator"], "demucs");
    assert_eq!(details["stems"], true);
    let cache = s.dir.path().join(format!("modules/stems-v1/{first}.pcm"));
    assert_eq!(fs::metadata(&cache).unwrap().len(), 7680008);
    assert_eq!(add(&s, json!({"folder":"a"})), 0);
    fs::remove_file(&cache).unwrap();
    assert_eq!(add(&s, json!({"tracks":[first]})), 1);
    s.wait("missing stems regenerated", || cache.exists() && get(&s)["running"].is_null());
    s.api(&admin, "POST", URL, json!({"action":"clear_stems"})).ok();
    s.wait("clear stems", || get(&s)["stage"].is_null());
    assert!(!cache.exists() && s.app.store.stem_identity(first).unwrap().is_none());
    assert!(s.app.store.structure(first).unwrap().deep);
    if get(&s)["disk"].as_u64().unwrap_or_default() >= 6 << 30 {
        s.api(&admin, "POST", URL, json!({"action":"install_small"})).ok();
        s.wait("optional model installed", || {
            get(&s)["small_installed"] == true && get(&s)["stage"].is_null()
        });
        assert_eq!(get(&s)["settings"]["separator"], "demucs");
        let mut small = upgrade.clone();
        small["separator"] = json!("small");
        small["parallel"] = json!(4);
        assert_eq!(s.api(&admin, "PATCH", URL, small).ok()["slots"], 1);
        assert_eq!(add(&s, json!({"folder":"b"})), 1);
        s.wait("different separator", || get(&s)["running"].is_null() && get(&s)["queued"] == 0);
        assert_eq!(add(&s, json!({"folder":"b"})), 0);
    }
    upgrade["stems"] = json!(false);
    s.api(&admin, "PATCH", URL, upgrade).ok();
    if get(&s)["small_installed"] == true {
        assert_eq!(add(&s, json!({"folder":"b"})), 1);
        s.wait("back to Demucs", || get(&s)["running"].is_null() && get(&s)["queued"] == 0);
        assert_eq!(add(&s, json!({"folder":"b"})), 0);
    }
    tone(s.dir.path().join("media/a/skip.wav"), 655., 31.);
    tone(s.dir.path().join("media/a/new.wav"), 600., 31.);
    s.app.scan.notify();
    s.wait("automatic analysis", || cached("a/new.wav"));
    s.wait("excluded file", || browse(&s, "excluded")["total"] == 1);
    assert!(!cached("a/skip.wav"));
    assert_eq!(get(&s)["queued"], 0);
    if get(&s)["cpus"].as_u64().unwrap() >= 2
        && get(&s)["disk"].as_u64().unwrap_or_default() >= 2 << 30
    {
        let mut pair = get(&s)["settings"].clone();
        pair["automatic"] = json!(false);
        pair["threads"] = json!(2);
        pair["parallel"] = json!(2);
        assert_eq!(s.api(&admin, "PATCH", URL, pair).ok()["slots"], 2);
        for (name, freq) in [("pair1", 490.), ("pair2", 730.)] {
            tone(s.dir.path().join(format!("media/a/{name}.wav")), freq, 31.);
        }
        s.app.scan.notify();
        s.wait("two eligible tracks", || browse(&s, "eligible")["total"] == 2);
        assert_eq!(add(&s, json!({"all":true})), 2);
        s.wait("simultaneous workers", || get(&s)["jobs"].as_array().unwrap().len() == 2);
        let active = get(&s);
        assert_eq!(active["queued"], 0);
        assert_ne!(active["jobs"][0]["id"], active["jobs"][1]["id"]);
        assert_eq!(active["jobs"][0]["threads"], 1);
        assert_eq!(browse(&s, "running")["total"], 2);
        assert_eq!(browse(&s, "queued")["total"], 0);
        assert_eq!(add(&s, json!({"all":true})), 0);
        s.api(&admin, "POST", URL, json!({"action":"clear"})).ok();
        s.wait("both jobs survived clear", || {
            cached("a/pair1.wav") && cached("a/pair2.wav") && get(&s)["running"].is_null()
        });
    }
    // A manual analysis may claim a waiting song while the queue is paused.
    let mut paused = get(&s)["settings"].clone();
    paused["automatic"] = json!(false);
    paused["paused"] = json!(true);
    paused["exclusions"] = json!({});
    s.api(&admin, "PATCH", URL, paused).ok();
    let id = s.app.store.track_by_path("a/skip.wav").unwrap().unwrap().id;
    assert_eq!(add(&s, json!({"tracks":[id]})), 1);
    s.api(&admin, "POST", &format!("/tracks/{id}/structure"), json!({"deep":true})).ok();
    s.wait("manual analysis", || cached("a/skip.wav") && get(&s)["running"].is_null());
    assert_eq!(get(&s)["queued"], 0);
    s.api(&admin, "POST", URL, json!({"action":"uninstall"})).ok();
    s.wait("uninstall", || !module.exists() && get(&s)["stage"].is_null());
    assert!(cached("a/new.wav"));
    s.shut_down();
}

#[test]
fn restricted_managers_cannot_install_or_queue_other_stations() {
    let s = Server::new();
    let admin = s.admin();
    let own = s.station(&admin);
    let other = s.api(&admin, "POST", "/stations", json!({"name":"Other"})).ok()["id"].clone();
    s.api(
        &admin,
        "POST",
        "/users",
        json!({"name":"mgr","password":PASSWORD,"role":"manager","stations":[own]}),
    )
    .ok();
    s.api(&admin, "PUT", "/folders/stations", json!({"path":"Songs","stations":[other]})).ok();
    let manager = s.session(&s.api(
        &Client::default(),
        "POST",
        "/login",
        json!({"name":"mgr","password":PASSWORD}),
    ));
    assert_eq!(s.api(&manager, "POST", URL, json!({"action":"install"})).status, 403);
    let queue = "/modules/deep/queue";
    assert_eq!(s.api(&manager, "POST", queue, json!({"all":true})).status, 403);
    assert_eq!(s.api(&manager, "POST", queue, json!({"folder":"Songs"})).status, 404);
    let id = s.app.store.tracks_inside("Songs").unwrap()[0];
    assert_eq!(s.api(&manager, "POST", queue, json!({"tracks":[id]})).status, 404);
    assert!(s.app.store.deep_track(Some(id), Some(&[own])).unwrap().is_none());
    assert!(s.app.store.deep_track(Some(id), None).unwrap().is_some());
    s.shut_down();
}

#[test]
fn preview_renders_only_the_selected_queue_pair_and_rechecks_its_audio() {
    use sha2::{Digest, Sha256};
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let mut settings = s.api(&admin, "GET", URL, Value::Null).ok()["settings"].clone();
    settings["stems"] = json!(true);
    s.api(&admin, "PATCH", URL, settings).ok();
    let path = format!("/stations/{id}/settings");
    let mut station = s.api(&admin, "GET", &path, Value::Null).ok();
    station["settings"]["auto_dj"]["entry"]["mode"] = json!("smart");
    station["settings"]["auto_dj"]["bass_swap"] = json!(true);
    station["settings"]["crossfade_secs"] = json!(2.);
    station["settings"]["beat_match"] = json!(false);
    s.api(&admin, "PUT", &path, station).ok();
    let songs = s.api(&admin, "GET", "/tracks", Value::Null).ok();
    let cache = s.dir.path().join("modules/stems-v1");
    std::fs::create_dir_all(&cache).unwrap();
    let mut pcm = vec![0; rustycast_engine::Outro::BYTES];
    for frame in pcm[8..].chunks_exact_mut(8) {
        frame[5] = 12;
    }
    for song in songs["tracks"].as_array().unwrap() {
        let track = song["id"].as_i64().unwrap();
        let cue = json!({"cue_in":1., "cue_out":7., "mix_at":5.});
        s.api(&admin, "PUT", &format!("/tracks/{track}/cue"), cue).ok();
        let hash = s.app.store.audio_identity(track).unwrap();
        let key = Sha256::new().chain_update(&hash).chain_update(&pcm).finalize();
        let model = rustycast_cues::Deep {
            separator: Default::default(),
            stem_digest: Some(rustycast_server::app::hex(&key)),
            vocals: vec![],
            sections: vec![],
            bars: vec![],
        };
        s.app.store.use_model(track, &hash, true, Some(&model)).unwrap();
        std::fs::write(cache.join(format!("{track}.pcm")), &pcm).unwrap();
    }
    let url = format!("/stations/{id}/queue/preview");
    let queue = format!("/stations/{id}/queue?count=4");
    let rows = s.api(&admin, "GET", &queue, Value::Null).ok();
    let row = &rows[3];
    assert_eq!(row["preview"]["stem_bass"], true, "{row}");
    let from = row["preview"]["from_track"].as_i64().unwrap();
    let mut body = json!({"from_track":from, "track":row["track"], "index":3});
    let post = |body| s.api(&admin, "POST", &url, body);
    let answer = post(body.clone());
    assert_eq!(answer.status, 200);
    assert_eq!(answer.header("cache-control"), "private, no-store");
    assert_eq!(answer.header("x-preview-stems"), "bass");
    // Three seconds before, two of fades and four after, in two versions.
    let frames = 9 * 48_000;
    assert_eq!(answer.body.len(), frames * 16, "{row}");
    assert!(answer.body.chunks_exact(8).any(|f| f[..4] != f[4..]));
    // As on air, damaged stems are left out and the filters take their place.
    pcm[100] = 1;
    std::fs::write(cache.join(format!("{from}.pcm")), &pcm).unwrap();
    let answer = post(body.clone());
    assert_eq!((answer.status, answer.header("x-preview-stems")), (200, "none"));
    body["track"] = json!(9999);
    assert_eq!(post(body).status, 404);
    s.shut_down();
}
