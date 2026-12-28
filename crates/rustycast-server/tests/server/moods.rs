//! Moods that songs get on their own.

use super::rules::invite;
use super::*;

#[test]
fn songs_get_moods_that_people_can_correct() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let songs = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"].clone();
    for (i, energy) in [9.0, 8.0, 2.0].into_iter().enumerate() {
        let path = format!("/tracks/{}/rhythm", songs[i]["id"]);
        s.api(&admin, "PUT", &path, json!({ "energy": energy })).ok();
    }
    let titles = |query: &str| -> Vec<String> {
        let page = s.api(&admin, "GET", &format!("/tracks?sort=title&{query}"), Value::Null).ok();
        let tracks = page["tracks"].as_array().unwrap();
        tracks.iter().map(|t| t["title"].as_str().unwrap().into()).collect()
    };
    assert_eq!(s.api(&admin, "GET", "/moods", Value::Null).ok(), json!([]));

    let limits = json!({ "energy_min": 7, "genres": [" Salsa "] });
    let preview = s.api(&admin, "POST", "/moods/preview", limits.clone()).ok();
    assert_eq!(preview["total"], 2, "{preview}");
    let body = json!({ "name": "  Late   party ", "limits": limits });
    let created = s.api(&admin, "POST", "/moods", body);
    assert_eq!(created.status, 201);
    let party = created.ok()["id"].clone();
    let listed = s.api(&admin, "GET", "/moods?count=true", Value::Null).ok();
    assert_eq!(
        (&listed[0]["name"], &listed[0]["tracks"], &listed[0]["limits"]["genres"]),
        (&json!("Late party"), &json!(2), &json!(["Salsa"]))
    );
    assert_eq!(titles(&format!("mood={party}")), ["Song 0", "Song 1"]);

    // A playlist follows, and a correction counts at once.
    let base = format!("/stations/{station}/playlists");
    let list = s.api(&admin, "POST", &base, json!({ "name": "Night" })).ok();
    let rules = json!({ "rules": [{ "type": "mood", "values": [party] }] });
    let rules_path = format!("{base}/{}/rules", list["id"]);
    assert_eq!(s.api(&admin, "PUT", &rules_path, rules).ok()["tracks"], 2);
    let correct = format!("/moods/{party}/tracks");
    let set = |i: usize, has: Value| {
        let body = json!({ "tracks": [songs[i]["id"]], "has": has });
        assert_eq!(s.api(&admin, "PUT", &correct, body).status, 204);
    };
    set(0, json!(false));
    set(2, json!(true));
    let in_list = format!("playlist={}", list["id"]);
    assert_eq!(titles(&in_list), ["Song 1", "Song 2"]);
    let track = s.api(&admin, "GET", &format!("/tracks/{}", songs[0]["id"]), Value::Null).ok();
    let name = "Late party";
    let expected = json!([{ "id": party, "name": name, "has": false, "manual": true }]);
    assert_eq!(track["moods"], expected);
    set(0, Value::Null);
    assert_eq!(titles(&in_list), ["Song 0", "Song 1", "Song 2"]);

    let path = format!("/moods/{party}");
    let refused = s.api(&admin, "DELETE", &path, Value::Null);
    assert_eq!(refused.status, 409, "a rule needs it");
    let again = json!({ "name": "late PARTY", "limits": {} });
    assert_eq!(s.api(&admin, "POST", "/moods", again).status, 409);
    for wrong in [
        json!({ "name": " ", "limits": {} }),
        json!({ "name": "a, b", "limits": {} }),
        json!({ "name": "x".repeat(41), "limits": {} }),
        json!({ "name": "A", "limits": { "energy_min": 0 } }),
        json!({ "name": "A", "limits": { "energy_min": 8, "energy_max": 3 } }),
        json!({ "name": "A", "limits": { "tempo_max": 301 } }),
        json!({ "name": "A", "limits": { "genres": ["-"] } }),
        json!({ "name": "A", "limits": { "energy": 3 } }),
    ] {
        assert_eq!(s.api(&admin, "POST", "/moods", wrong.clone()).status, 422, "{wrong}");
        assert_eq!(s.api(&admin, "PUT", &path, wrong.clone()).status, 422, "{wrong}");
    }
    let renamed = json!({ "name": "Fiesta", "limits": { "energy_min": 9 } });
    assert_eq!(s.api(&admin, "PUT", &path, renamed).status, 204);
    assert_eq!(titles(&in_list), ["Song 0", "Song 2"]);
    s.api(&admin, "PUT", &rules_path, json!({ "rules": [] })).ok();
    assert_eq!(s.api(&admin, "DELETE", &path, Value::Null).status, 204);
    assert_eq!(s.api(&admin, "DELETE", &path, Value::Null).status, 404);
}

#[test]
fn moods_belong_to_all_stations_and_songs_to_some() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let other = s.api(&admin, "POST", "/stations", json!({ "name": "Other" })).ok()["id"].clone();
    let body = json!({ "name": "Any", "limits": {} });
    let mood = s.api(&admin, "POST", "/moods", body.clone()).ok()["id"].clone();
    let song = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0]["id"].clone();
    let correct = format!("/moods/{mood}/tracks");
    let give = json!({ "tracks": [song], "has": true });

    let limited = invite(&s, &admin, "Mia", "manager", json!([other]));
    let operator = invite(&s, &admin, "Op", "operator", Value::Null);
    for client in [&limited, &operator] {
        assert_eq!(s.api(client, "GET", "/moods", Value::Null).ok()[0]["name"], "Any");
        assert_eq!(s.api(client, "POST", "/moods", body.clone()).status, 403);
        assert_eq!(s.api(client, "POST", "/moods/preview", json!({})).status, 403);
        let path = format!("/moods/{mood}");
        assert_eq!(s.api(client, "PUT", &path, body.clone()).status, 403);
        assert_eq!(s.api(client, "DELETE", &path, Value::Null).status, 403);
    }
    assert_eq!(s.api(&operator, "PUT", &correct, give.clone()).status, 403);
    assert_eq!(s.api(&limited, "PUT", &correct, give.clone()).status, 204);
    let count = |client: &Client| {
        s.api(client, "GET", "/moods?count=true", Value::Null).ok()[0]["tracks"].clone()
    };
    assert_eq!(count(&limited), 1);
    // Songs of other stations cannot be seen or changed.
    let limit = json!({ "path": "Songs", "stations": [station] });
    s.api(&admin, "PUT", "/folders/stations", limit).ok();
    assert_eq!(s.api(&limited, "PUT", &correct, give).status, 404);
    assert_eq!((count(&limited), count(&admin)), (json!(0), json!(1)));
}
