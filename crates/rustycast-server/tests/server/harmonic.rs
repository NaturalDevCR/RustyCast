//! Songs that fit the one before.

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
