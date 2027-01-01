//! Transitions that are heard in the panel before they are on air.

use super::*;

const SECOND: usize = 48_000 * 16;

/// The same frames as on air and before processing, as raw bytes.
fn parts(body: &[u8]) -> (Vec<&[u8]>, Vec<&[u8]>) {
    body.chunks_exact(16).map(|f| f.split_at(8)).unzip()
}

fn peak(part: &[&[u8]]) -> f32 {
    let samples = part.iter().flat_map(|f| f.chunks_exact(4));
    samples.map(|b| f32::from_le_bytes(b.try_into().unwrap()).abs()).fold(0., f32::max)
}

fn change_settings(s: &Server, admin: &Client, id: i64, change: impl Fn(&mut Value)) {
    let path = format!("/stations/{id}/settings");
    let mut body = s.api(admin, "GET", &path, Value::Null).ok();
    change(&mut body["settings"]);
    s.api(admin, "PUT", &path, body).ok();
}

fn question(row: &Value, index: usize) -> Value {
    json!({ "index": index, "from_track": row["preview"]["from_track"], "track": row["track"] })
}

#[test]
fn a_preview_uses_the_sound_of_each_playlist_and_changes_nothing() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    change_settings(&s, &admin, id, |x| {
        x["crossfade_secs"] = json!(2.);
        x["beat_match"] = json!(false);
    });
    s.api(&admin, "POST", &format!("/stations/{id}/dsp/preset"), json!({ "preset": "bar" })).ok();
    s.api(&admin, "PUT", &format!("/stations/{id}/volume"), json!({ "volume": 0.5 })).ok();
    // Between two songs comes one from a playlist that leaves the sound alone.
    let songs = s.api(&admin, "GET", "/tracks", Value::Null).ok();
    let playlist = |preset: Value| {
        json!({ "name": "Pure", "enabled": true,
                "settings": { "kind": { "type": "every_songs", "songs": 2 }, "preset": preset } })
    };
    let lists = format!("/stations/{id}/playlists");
    let pure = s.api(&admin, "POST", &lists, playlist(json!("hifi"))).ok()["id"].clone();
    let tracks = json!({ "tracks": [songs["tracks"][0]["id"], songs["tracks"][5]["id"]] });
    s.api(&admin, "POST", &format!("{lists}/{pure}/tracks"), tracks).ok();
    // While nothing plays, the forecast stays the same.
    s.api(&admin, "POST", &format!("/stations/{id}/pause"), Value::Null).ok();
    s.wait("the pause", || s.status(&admin, id)["state"] == "paused");

    let queue = || s.api(&admin, "GET", &format!("/stations/{id}/queue?count=8"), Value::Null).ok();
    let names = |rows: &Value| -> Vec<Value> {
        rows.as_array().unwrap().iter().map(|r| json!([r["track"], r["playlist"]])).collect()
    };
    let state = || {
        let mut status = s.status(&admin, id);
        status.as_object_mut().unwrap().remove("listeners");
        let history = format!("/stations/{id}/history");
        let dsp = format!("/stations/{id}/dsp");
        let get = |path: &str| s.api(&admin, "GET", path, Value::Null).ok();
        (names(&queue()), status, get(&history), get(&dsp))
    };
    let before = state();
    let rows = queue();
    let find = |rows: &Value, pure: bool| {
        let rows = rows.as_array().unwrap();
        let index = rows.iter().position(|r| {
            r["preview"]["sound_change"] == true && (r["playlist"] == "Pure") == pure
        });
        index.expect("a change of sound")
    };
    let url = format!("/stations/{id}/queue/preview");
    let hear = |rows: &Value, index: usize| {
        let answer = s.api(&admin, "POST", &url, question(&rows[index], index));
        assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
        assert_eq!(answer.header("x-preview-stems"), "none");
        assert_eq!(answer.header("x-preview-state"), "settled");
        assert_eq!(answer.body.len() % 16, 0);
        // Three seconds before and four after the fades.
        assert!(answer.body.len() >= 7 * SECOND, "{}", answer.body.len());
        answer.body
    };

    // From the processed sound of the station to the one that changes nothing.
    let index = find(&rows, true);
    let body = hear(&rows, index);
    let (air, mix) = parts(&body);
    let end = air.len() - 48_000;
    assert!(air[..48_000] != mix[..48_000] && air[end..] == mix[end..]);
    // The volume of the station is part of both.
    assert!((0.05..0.3).contains(&peak(&mix[end..])), "{}", peak(&mix[end..]));
    // And back.
    let body = hear(&rows, find(&rows, false));
    let (air, mix) = parts(&body);
    let end = air.len() - 48_000;
    assert!(air[..48_000] == mix[..48_000] && air[end..] != mix[end..]);

    // Nobody notices on air.
    assert_eq!(state(), before);

    let sound = rows[index]["preview"]["sound"].clone();
    assert_eq!(queue()[index]["preview"]["sound"], sound);

    // A preset that is changed is heard at once.
    s.api(&admin, "PUT", &format!("{lists}/{pure}"), playlist(Value::Null)).ok();
    let rows = queue();
    let row = &rows[index];
    assert_ne!(row["preview"]["sound"], sound);
    assert!(row["preview"].is_object() && row["preview"]["sound_change"] == false, "{row}");
    let body = hear(&rows, index);
    let (air, mix) = parts(&body);
    assert!(air[end..] != mix[end..]);
    s.shut_down();
}

#[test]
fn a_preview_of_the_next_song_goes_on_from_the_sound_on_air() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    change_settings(&s, &admin, id, |x| x["crossfade_secs"] = json!(1.));
    let url = format!("/stations/{id}/queue/preview");
    let counts = || s.status(&admin, id)["beat_stats"].clone();
    let before = counts();
    // The songs are short, so the next one may begin at any time.
    s.wait("a preview from the state on air", || {
        let row = &s.api(&admin, "GET", &format!("/stations/{id}/queue"), Value::Null).ok()[0];
        if !row["preview"].is_object() {
            return false;
        }
        let answer = s.api(&admin, "POST", &url, question(row, 0));
        assert!([200, 404].contains(&answer.status), "{}", answer.status);
        answer.status == 200 && answer.header("x-preview-state") == "live"
    });
    assert_eq!(counts(), before);
    s.shut_down();
}

#[test]
fn only_a_transition_of_the_queue_can_be_heard_and_only_with_access() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    change_settings(&s, &admin, id, |x| x["crossfade_secs"] = json!(1.));
    s.api(&admin, "POST", &format!("/stations/{id}/pause"), Value::Null).ok();
    s.wait("the pause", || s.status(&admin, id)["state"] == "paused");
    let other = s.api(&admin, "POST", "/stations", json!({ "name": "Bar" })).ok()["id"].clone();
    let login = |name: &str, station: &Value| {
        let user = json!({ "name": name, "password": PASSWORD, "role": "viewer",
                           "stations": [station] });
        s.api(&admin, "POST", "/users", user).ok();
        let body = json!({ "name": name, "password": PASSWORD });
        s.session(&s.api(&Client::default(), "POST", "/login", body))
    };
    let (viewer, stranger) = (login("Vic", &json!(id)), login("Sam", &other));
    let rows = s.api(&admin, "GET", &format!("/stations/{id}/queue?count=3"), Value::Null).ok();
    let url = format!("/stations/{id}/queue/preview");
    let good = question(&rows[2], 2);
    let status = |client: &Client, body: Value| s.api(client, "POST", &url, body).status;
    assert_eq!(status(&viewer, good.clone()), 200);
    assert!([403, 404].contains(&status(&stranger, good.clone())));
    assert_eq!(status(&Client::default().with("x-rustycast", "1"), good.clone()), 401);
    for (key, value) in [("index", 1), ("index", 100), ("track", 9999), ("from_track", 9999)] {
        let mut body = good.clone();
        body[key] = json!(value);
        assert_eq!(status(&viewer, body), 404, "{key} {value}");
    }
    // A file that cannot be read any more is an error, not silence.
    std::fs::remove_dir_all(s.dir.path().join("media/Songs")).unwrap();
    let answer = s.api(&viewer, "POST", &url, good);
    assert!([404, 503].contains(&answer.status), "{}", answer.status);
    s.shut_down();
}
