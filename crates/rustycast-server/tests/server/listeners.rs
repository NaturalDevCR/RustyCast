use super::rules::invite;
use super::*;
use sha2::{Digest, Sha256};

/// A listener with the cookie that the page asks for.
fn listener(s: &Server, page: &str) -> Client {
    let answer = s.api(&Client::default(), "GET", &format!("{page}/requests"), Value::Null);
    let cookie = answer.header("set-cookie").split(';').next().unwrap().to_owned();
    Client::default().with("cookie", &cookie)
}

fn set(s: &Server, admin: &Client, station: i64, change: impl FnOnce(&mut Value)) {
    let path = format!("/stations/{station}/settings");
    let mut body = s.api(admin, "GET", &path, Value::Null).ok();
    change(&mut body["settings"]);
    s.api(admin, "PUT", &path, body).ok();
}

#[test]
fn listeners_ask_for_songs_that_are_missing() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let page = "/public/lobby";
    let (ana, ben) = (listener(&s, page), listener(&s, page));
    let ask = |who: &Client, title: &str, artist: &str| {
        let body = json!({ "title": title, "artist": artist, "note": "From the film" });
        s.api(who, "POST", &format!("{page}/wishes"), body)
    };
    let closed = (409, "requests_closed".to_owned());
    assert_eq!(ask(&ana, "Imagine", "John Lennon").code(), closed);
    set(&s, &admin, station, |x| x["requests"]["enabled"] = true.into());
    assert_eq!(ask(&ana, "Imagine", "John Lennon").code(), closed);
    assert_eq!(s.api(&ana, "GET", page, Value::Null).ok()["missing"], false);
    set(&s, &admin, station, |x| x["requests"]["missing"] = true.into());
    assert_eq!(s.api(&ana, "GET", page, Value::Null).ok()["missing"], true);

    assert_eq!(ask(&Client::default(), "Imagine", "").code(), (409, "cookies_needed".to_owned()));
    assert_eq!(ask(&ana, " ?! ", "").status, 422);
    assert_eq!(ask(&ana, &"x".repeat(201), "").status, 422);
    let mut events = s.app.events.subscribe();
    let mut hooks = s.app.hooks.subscribe();
    let mut notifications = || {
        let events = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|e| matches!(e, rustycast_server::app::Event::Requests { .. }))
            .count();
        let hooks = std::iter::from_fn(|| hooks.try_recv().ok())
            .filter(|h| matches!(h.event, rustycast_store::WebhookEvent::WishReceived))
            .count();
        (events, hooks)
    };
    // The same song in other words, and twice by the same listener.
    assert_eq!(ask(&ana, " Imagine ", "John  Lennon").ok()["title"], "Imagine");
    assert_eq!(notifications(), (1, 1));
    ask(&ana, "imagine", "john lennon").ok();
    assert_eq!(notifications(), (0, 0));
    ask(&ben, "Imagine (Remastered)", "John Lennon").ok();
    ask(&ben, "Song 3", "Artist 3").ok();

    let path = format!("/stations/{station}/wishes");
    let list = s.api(&admin, "GET", &path, Value::Null).ok();
    assert_eq!(list.as_array().unwrap().len(), 2);
    let (first, second) = (&list[0], &list[1]);
    assert_eq!((&first["guests"], &first["found"]), (&json!(2), &Value::Null));
    assert_eq!(first["notes"], json!(["From the film", "From the film"]));
    // This one is in the library after all.
    assert_eq!(second["found"]["title"], "Song 3");
    let track = &second["found"]["track"];

    let viewer = invite(&s, &admin, "viewer", "viewer", Value::Null);
    assert_eq!(s.api(&viewer, "GET", &path, Value::Null).status, 403);
    let operator = invite(&s, &admin, "operator", "operator", Value::Null);
    let decide = |wish: &Value, what: &str, body: Value| {
        s.api(&operator, "POST", &format!("{path}/{}/{what}", wish["id"]), body)
    };
    assert_eq!(decide(second, "fulfil", json!({ "track": track })).ok()["status"], "added");
    assert_eq!(decide(first, "reject", Value::Null).ok()["status"], "rejected");
    assert_eq!(decide(first, "reject", Value::Null).status, 409);

    let mine = |who: &Client| {
        let list = s.api(who, "GET", &format!("{page}/wishes"), Value::Null).ok();
        let states = list.as_array().unwrap().iter();
        states.map(|w| w["status"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(mine(&ana), ["rejected"]);
    assert_eq!(mine(&ben), ["added", "rejected"]);
    assert_eq!(ask(&ana, "Imagine", "John Lennon").code(), (409, "not_wanted".to_owned()));
    // One was counted already.
    ask(&ana, "Second", "").ok();
    ask(&ana, "Third", "").ok();
    assert_eq!(ask(&ana, "Fourth", "").code(), (409, "limit_reached".to_owned()));
}

#[test]
fn songs_are_liked_and_disliked() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let page = "/public/lobby";
    let now = || s.api(&Client::default(), "GET", page, Value::Null).ok();
    s.wait("a song", || now()["now"].is_object());
    let song = now()["now"]["id"].clone();
    let rate = |who: &Client, track: &Value, vote: Value| {
        let body = json!({ "track": track, "vote": vote });
        s.api(who, "PUT", &format!("{page}/vote"), body)
    };
    let ana = listener(&s, page);
    assert_eq!(rate(&ana, &song, "like".into()).status, 404);
    set(&s, &admin, station, |x| x["ratings"] = true.into());
    rate(&ana, &song, "like".into()).ok();
    rate(&ana, &song, "dislike".into()).ok();
    // The first vote brings the cookie.
    let answer = rate(&Client::default(), &song, "dislike".into());
    let cookie = answer.header("set-cookie").split(';').next().unwrap().to_owned();
    let ben = Client::default().with("cookie", &cookie);
    rate(&ben, &song, "dislike".into()).ok();
    let seen = s.api(&ben, "GET", page, Value::Null).ok();
    if seen["now"]["id"] == song {
        assert_eq!(seen["vote"], "dislike");
    }

    let songs = |query: &str| {
        s.api(&admin, "GET", &format!("/tracks?{query}"), Value::Null).ok()["tracks"].clone()
    };
    let of = |id: &Value| s.api(&admin, "GET", &format!("/tracks/{id}"), Value::Null).ok();
    assert_eq!((&of(&song)["likes"], &of(&song)["dislikes"]), (&json!(0), &json!(2)));

    // A song that nobody heard cannot be rated from outside, but by the staff.
    let all = songs("sort=title");
    let list = s.api(&admin, "GET", &format!("/stations/{station}/history"), Value::Null).ok();
    let heard = |id: &Value| list.as_array().unwrap().iter().any(|h| h["track"] == *id);
    let mut others = all.as_array().unwrap().iter().map(|t| &t["id"]);
    let other = others.find(|id| !heard(id)).unwrap();
    assert_eq!(rate(&ana, other, "like".into()).status, 404);
    let staff = |who: &Client, track: &Value, vote: Value| {
        s.api(who, "PUT", &format!("/tracks/{track}/vote"), json!({ "vote": vote }))
    };
    let viewer = invite(&s, &admin, "viewer", "viewer", Value::Null);
    assert_eq!(staff(&viewer, other, "like".into()).status, 403);
    let operator = invite(&s, &admin, "operator", "operator", Value::Null);
    assert_eq!(staff(&operator, other, "like".into()).ok()["likes"], 1);
    assert_eq!(staff(&admin, other, "dislike".into()).ok()["dislikes"], 1);
    let votes = s.api(&admin, "GET", "/votes", Value::Null).ok();
    assert_eq!(votes, json!({ "likes": [], "dislikes": [other] }));

    let bad = songs("filter=disliked&sort=rating");
    assert_eq!((&bad[0]["id"], &bad[1]["id"]), (&song, other));
    assert_eq!(songs("filter=liked").as_array().unwrap().len(), 1);
    assert_eq!(staff(&operator, other, Value::Null).ok()["likes"], 0);
    assert_eq!(songs("filter=liked"), json!([]));
}

#[test]
fn stored_devices_are_not_cookie_tokens() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let page = "/public/lobby";
    set(&s, &admin, station, |x| {
        x["requests"]["enabled"] = true.into();
        x["requests"]["missing"] = true.into();
        x["requests"]["moderated"] = true.into();
        x["requests"]["per_device_hour"] = 1.into();
        x["requests"]["per_ip_hour"] = 100.into();
    });
    let guest = listener(&s, page);
    let cookie = &guest.headers.iter().find(|(name, _)| name == "cookie").unwrap().1;
    let token = cookie.split_once('=').unwrap().1;
    let hash = Sha256::digest(format!("guest {token}"));
    let device = rustycast_server::app::hex(&hash);
    let wish = s.api(&guest, "POST", &format!("{page}/wishes"), json!({ "title": "Missing" })).ok();
    let tracks = s.api(&guest, "GET", &format!("{page}/tracks"), Value::Null).ok();
    let mut request = None;
    for track in tracks["tracks"].as_array().unwrap() {
        let answer =
            s.api(&guest, "POST", &format!("{page}/requests"), json!({ "track": track["id"] }));
        if answer.status == 201 {
            request = Some((answer.ok(), track["id"].clone()));
            break;
        }
    }
    let (request, track) = request.expect("a song that has not played");
    let c = rusqlite::Connection::open(s.dir.path().join("rustycast.db")).unwrap();
    for sql in ["SELECT device FROM request", "SELECT device FROM wish_guest"] {
        let stored: String = c.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_ne!(stored, token);
        assert_eq!(stored, device);
    }
    for (kind, id) in [("requests", &request["id"]), ("wishes", &wish["id"])] {
        let mine = s.api(&guest, "GET", &format!("{page}/{kind}"), Value::Null).ok();
        assert_eq!(mine[0]["id"], *id);
    }
    assert_eq!(
        s.api(&guest, "POST", &format!("{page}/wishes"), json!({ "title": "Another" })).code().1,
        "limit_reached"
    );
    let body = json!({ "track": track });
    assert_eq!(s.api(&guest, "POST", &format!("{page}/requests"), body).code().1, "limit_reached");
}

#[test]
fn api_keys_with_the_same_name_have_separate_votes() {
    let s = Server::new();
    let admin = s.admin();
    s.station(&admin);
    let tracks = s.api(&admin, "GET", "/tracks", Value::Null).ok();
    let track = &tracks["tracks"][0]["id"];
    let key = || {
        let body = json!({ "name": "Same", "role": "operator", "stations": null });
        let key = s.api(&admin, "POST", "/api-keys", body).ok();
        let client = Client::default()
            .with("authorization", &format!("Bearer {}", key["key"].as_str().unwrap()));
        (key, client)
    };
    let (first, one) = key();
    let (second, two) = key();
    let rate = |client: &Client, vote: Value| {
        s.api(client, "PUT", &format!("/tracks/{track}/vote"), json!({ "vote": vote })).ok()
    };
    rate(&one, "like".into());
    let song = rate(&two, "dislike".into());
    assert_eq!((&song["likes"], &song["dislikes"]), (&json!(1), &json!(1)));
    assert_eq!(
        s.api(&one, "GET", "/votes", Value::Null).ok(),
        json!({ "likes": [track], "dislikes": [] })
    );
    assert_eq!(
        s.api(&two, "GET", "/votes", Value::Null).ok(),
        json!({ "likes": [], "dislikes": [track] })
    );
    for k in [&first, &second] {
        s.api(&admin, "DELETE", &format!("/api-keys/{}", k["info"]["id"]), Value::Null).ok();
    }
    let (third, three) = key();
    assert!(third["info"]["id"].as_i64().unwrap() > second["info"]["id"].as_i64().unwrap());
    assert_eq!(
        s.api(&three, "GET", "/votes", Value::Null).ok(),
        json!({ "likes": [], "dislikes": [] })
    );
}
