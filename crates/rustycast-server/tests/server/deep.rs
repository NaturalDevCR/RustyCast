use super::*;

const URL: &str = "/modules/deep";
#[test]
fn settings_survive_and_queue_requires_an_explicit_scope() {
    let s = Server::new();
    let admin = s.admin();
    let mut settings = s.api(&admin, "GET", URL, Value::Null).ok()["settings"].clone();
    assert_eq!(settings["automatic"], false);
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
        r#"#!/bin/sh
test "$RUSTYCAST_DEEP_THREADS" = 1 || exit 1
echo '{"sections":[{"time":1,"kind":"intro"}],"vocals":[],"bars":[]}'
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
    settings["paused"] = json!(true);
    s.api(&admin, "PATCH", URL, settings.clone()).ok();
    let s = station_with_worker(s.shut_down(), 8192);
    assert_eq!(get(&s)["queued"], 2);
    assert_eq!(get(&s)["paused"], "manual");
    settings["paused"] = json!(false);
    settings["automatic"] = json!(true);
    s.api(&admin, "PATCH", URL, settings).ok();
    s.wait("bulk analysis", || get(&s)["queued"] == 0 && get(&s)["running"].is_null());
    assert_eq!(add(&s, json!({"all":true})), 0, "{:?}", get(&s));
    let cached = |path: &str| {
        s.app
            .store
            .track_by_path(path)
            .unwrap()
            .is_some_and(|t| s.app.store.structure(t.id).unwrap().cached)
    };
    assert!(cached("a/first.wav") && cached("b/sub/second.wav") && !cached("short.wav"));
    tone(s.dir.path().join("media/a/new.wav"), 600., 31.);
    s.app.scan.notify();
    s.wait("automatic analysis", || cached("a/new.wav"));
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
    s.shut_down();
}
