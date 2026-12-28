//! Playlists that take songs by rules.

use super::*;

fn titles(s: &Server, client: &Client, playlist: &Value) -> Vec<String> {
    let page = s.api(client, "GET", &format!("/tracks?playlist={playlist}"), Value::Null).ok();
    page["tracks"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().into()).collect()
}

pub fn invite(s: &Server, admin: &Client, name: &str, role: &str, stations: Value) -> Client {
    let body = json!({ "name": name, "password": PASSWORD, "role": role, "stations": stations });
    s.api(admin, "POST", "/users", body).ok();
    let body = json!({ "name": name, "password": PASSWORD });
    s.session(&s.api(&Client::default(), "POST", "/login", body))
}

#[test]
fn playlists_take_songs_by_rules() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let base = format!("/stations/{station}/playlists");
    let list = s.api(&admin, "POST", &base, json!({ "name": "Fast" })).ok();
    assert_eq!(list["rules"], json!([]));
    let path = format!("{base}/{}/rules", list["id"]);
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();

    let rhythm = |i: usize, bpm: f64, key: &str| {
        let path = format!("/tracks/{}/rhythm", songs[i]["id"]);
        s.api(&admin, "PUT", &path, json!({ "bpm": bpm, "key": key })).ok();
    };
    rhythm(0, 122.0, "8A");
    rhythm(1, 126.0, "9A");
    rhythm(2, 122.0, "3B");
    let rules = json!({ "rules": [
        { "type": "tempo", "min": 120, "max": 126 },
        { "type": "key", "keys": ["8A"], "compatible": true },
        { "type": "artist", "values": [" Artist 5 "], "not": true },
        { "type": "added", "days": 30 },
    ] });
    let preview = s.api(&admin, "POST", &format!("{path}/preview"), rules.clone()).ok();
    assert_eq!((&preview["total"], &preview["waiting"]), (&json!(2), &json!(0)), "{preview}");
    assert!(titles(&s, &admin, &list["id"]).is_empty(), "a preview changes nothing");
    let saved = s.api(&admin, "PUT", &path, rules).ok();
    assert_eq!((&saved["tracks"], &saved["seconds"]), (&preview["total"], &preview["seconds"]));
    assert_eq!(saved["rules"][2]["values"], json!(["Artist 5"]));
    assert_eq!(titles(&s, &admin, &list["id"]), ["Song 0", "Song 1"]);
    // Somebody corrects a song.
    rhythm(1, 140.0, "9A");
    assert_eq!(titles(&s, &admin, &list["id"]), ["Song 0"]);

    let one = |rule: Value| json!({ "rules": [rule] });
    let many: Vec<String> = (0..51).map(|i| i.to_string()).collect();
    for wrong in [
        one(json!({ "type": "tempo" })),
        one(json!({ "type": "tempo", "min": 130, "max": 120 })),
        one(json!({ "type": "tempo", "min": 5 })),
        one(json!({ "type": "energy" })),
        one(json!({ "type": "energy", "min": 0 })),
        one(json!({ "type": "energy", "min": 8, "max": 4 })),
        one(json!({ "type": "year", "max": 10_000 })),
        one(json!({ "type": "key", "keys": [] })),
        one(json!({ "type": "key", "keys": ["13A"] })),
        one(json!({ "type": "genre", "values": [" - "] })),
        one(json!({ "type": "genre", "values": ["x".repeat(201)] })),
        one(json!({ "type": "genre", "values": many })),
        one(json!({ "type": "folder", "values": ["../x"] })),
        one(json!({ "type": "added", "days": 0 })),
        one(json!({ "type": "added", "days": 3, "from": "2026-01-01" })),
        one(json!({ "type": "added", "from": "2026-02-01", "to": "2026-01-01" })),
        one(json!({ "type": "mood" })),
        one(json!({ "type": "mood", "values": [] })),
        one(json!({ "type": "mood", "values": [1] })),
        json!({ "rules": vec![json!({ "type": "tempo", "min": 100 }); 21] }),
    ] {
        for (method, path) in [("PUT", path.clone()), ("POST", format!("{path}/preview"))] {
            assert_eq!(s.api(&admin, method, &path, wrong.clone()).status, 422, "{wrong}");
        }
    }
    assert_eq!(titles(&s, &admin, &list["id"]), ["Song 0"], "errors change nothing");

    let operator = invite(&s, &admin, "Op", "operator", Value::Null);
    let none = json!({ "rules": [] });
    assert_eq!(s.api(&operator, "PUT", &path, none.clone()).status, 403);
    assert_eq!(s.api(&operator, "POST", &format!("{path}/preview"), none.clone()).status, 403);

    // Where a playlist is only borrowed, its rules cannot change.
    let other = s.api(&admin, "POST", "/stations", json!({ "name": "Other" })).ok()["id"].clone();
    let base = format!("/stations/{other}/playlists");
    let body = json!({ "name": "Shared", "source": list["id"] });
    let shared = s.api(&admin, "POST", &base, body).ok();
    assert_eq!((&shared["tracks"], &shared["rules"]), (&json!(1), &saved["rules"]));
    let borrowed = format!("{base}/{}/rules", shared["id"]);
    assert_eq!(s.api(&admin, "PUT", &borrowed, none.clone()).status, 409);

    assert_eq!(s.api(&admin, "PUT", &path, none).ok()["tracks"], 0);
}

#[test]
fn playlists_take_songs_by_energy() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let base = format!("/stations/{station}/playlists");
    let list = s.api(&admin, "POST", &base, json!({ "name": "Party" })).ok();
    let path = format!("{base}/{}/rules", list["id"]);
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    let set = |i: usize, energy: f64| {
        let path = format!("/tracks/{}/rhythm", songs[i]["id"]);
        s.api(&admin, "PUT", &path, json!({ "energy": energy })).ok();
    };
    for (i, energy) in [8.0, 6.6, 3.0, 1.0, 6.4, 10.0].into_iter().enumerate() {
        set(i, energy);
    }
    let rules = json!({ "rules": [{ "type": "energy", "min": 7.0, "max": 9.0 }] });
    let preview = s.api(&admin, "POST", &format!("{path}/preview"), rules.clone()).ok();
    assert_eq!(preview["total"], 2, "{preview}");
    let saved = s.api(&admin, "PUT", &path, rules.clone()).ok();
    assert_eq!(saved["rules"], rules["rules"]);
    assert_eq!(titles(&s, &admin, &list["id"]), ["Song 0", "Song 1"]);
    // Somebody corrects two songs.
    set(1, 2.0);
    set(2, 7.0);
    assert_eq!(titles(&s, &admin, &list["id"]), ["Song 0", "Song 2"]);
}

#[test]
fn suggestions_and_rules_respect_folders_of_other_stations() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let other = s.api(&admin, "POST", "/stations", json!({ "name": "Other" })).ok()["id"].clone();
    let find = |client: &Client, search: &str| {
        s.api(client, "GET", &format!("/tracks/values?field=artist&search={search}"), Value::Null)
            .ok()
    };
    assert_eq!(find(&admin, "artist%203"), json!([{ "value": "Artist 3", "tracks": 1 }]));
    assert_eq!(find(&admin, "").as_array().unwrap().len(), 6);

    let limit = json!({ "path": "Songs", "stations": [station] });
    s.api(&admin, "PUT", "/folders/stations", limit).ok();
    let manager = invite(&s, &admin, "Mia", "manager", json!([other]));
    assert_eq!(find(&manager, ""), json!([]));
    let base = format!("/stations/{other}/playlists");
    let list = s.api(&manager, "POST", &base, json!({ "name": "All" })).ok();
    let path = format!("{base}/{}/rules", list["id"]);
    let folder = json!({ "rules": [{ "type": "folder", "values": ["Songs"] }] });
    assert_eq!(s.api(&manager, "PUT", &path, folder).status, 422);
    let all = json!({ "rules": [{ "type": "added", "days": 30 }] });
    assert_eq!(s.api(&manager, "PUT", &path, all).ok()["tracks"], 0);
}

#[test]
fn songs_and_folders_tell_their_playlists() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let other = s.api(&admin, "POST", "/stations", json!({ "slug": "bar", "name": "Bar" })).ok();
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    let song = songs[0]["id"].clone();
    let base = format!("/stations/{station}/playlists");
    let list = s.api(&admin, "POST", &base, json!({ "name": "Extra" })).ok();
    let path = format!("{base}/{}/tracks", list["id"]);
    s.api(&admin, "POST", &path, json!({ "tracks": [song] })).ok();

    let ask = |who: &Client| {
        let body = json!({ "tracks": [song, 9999], "folders": ["", "Nowhere"] });
        s.api(who, "POST", "/library/playlists", body).ok()
    };
    let found = ask(&admin);
    let named = |x: &Value| {
        let all = x["playlists"].as_array().unwrap().clone();
        all.into_iter().find(|p| p["name"] == "Extra")
    };
    let extra = named(&found["tracks"][0]).expect("a playlist of the song");
    assert_eq!((&extra["listed"], &extra["rules"]), (&json!(true), &json!(false)));
    assert_eq!((&extra["station"], &extra["folder"]), (&json!(station), &Value::Null));
    assert_eq!(named(&found["folders"][0]).expect("a playlist of the folder")["tracks"], 1);
    assert_eq!(found["tracks"][1], json!({ "track": 9999, "playlists": [] }));

    // Playlists of other stations are nobody's business.
    let guest = invite(&s, &admin, "guest", "viewer", json!([other["id"]]));
    let found = ask(&guest);
    assert_eq!(found["tracks"][0]["playlists"], json!([]));
    assert_eq!(found["folders"][0]["playlists"], json!([]));

    let folders = s.api(&admin, "GET", "/folders", Value::Null).ok();
    let sum = |all: &Value, key: &str| -> f64 {
        all.as_array().unwrap().iter().map(|x| x[key].as_f64().unwrap()).sum()
    };
    let (known, shown) = (sum(&songs, "duration"), sum(&folders, "seconds"));
    assert!(known > 0.0 && (known - shown).abs() < 0.01, "{folders}");
}

#[test]
fn songs_from_folders_can_be_taken_out() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let base = format!("/stations/{station}/playlists");
    let list = s.api(&admin, "POST", &base, json!({ "name": "All" })).ok();
    let path = format!("{base}/{}", list["id"]);
    let body = json!({ "folders": [""] });
    let before = s.api(&admin, "PUT", &format!("{path}/folders"), body).ok()["tracks"].clone();
    let song = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"][0].clone();
    let send = |who: &Client, what: &str| {
        s.api(who, "POST", &format!("{path}/tracks/{what}"), json!({ "tracks": [song["id"]] }))
    };
    let out = || s.api(&admin, "GET", &format!("{path}/tracks/excluded"), Value::Null).ok();

    let less = send(&admin, "remove").ok()["tracks"].clone();
    assert_eq!(less.as_i64().unwrap(), before.as_i64().unwrap() - 1);
    assert_eq!((&out()[0]["id"], out().as_array().unwrap().len()), (&song["id"], 1));
    let guest = invite(&s, &admin, "guest", "operator", Value::Null);
    assert_eq!(send(&guest, "readmit").status, 403);
    assert_eq!(send(&admin, "readmit").ok()["tracks"], before);
    assert_eq!(out(), json!([]));
}
