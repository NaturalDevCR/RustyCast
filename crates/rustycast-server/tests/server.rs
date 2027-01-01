//! Runs complete servers and talks to them over the network.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use rustycast_downloads::fake::Fake;
use rustycast_media::{TagEdit, Tags};
use rustycast_server::app::{App, lock};
use rustycast_server::config::Config;
use rustycast_server::{backup, http, start};
use rustycast_store::Store;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[path = "server/comments.rs"]
mod comments;
#[path = "server/deep.rs"]
mod deep;
#[path = "server/downloads.rs"]
mod downloads;
#[path = "server/harmonic.rs"]
mod harmonic;
#[path = "server/listeners.rs"]
mod listeners;
#[path = "server/moods.rs"]
mod moods;
#[path = "server/preview.rs"]
mod preview;
#[path = "server/rules.rs"]
mod rules;
#[path = "server/splits.rs"]
mod splits;

struct Server {
    app: Arc<App>,
    address: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
    runtime: tokio::runtime::Runtime,
    dir: tempfile::TempDir,
}

/// Cookie or API key.
#[derive(Clone, Default)]
struct Client {
    headers: Vec<(String, String)>,
}

struct Answer {
    status: u16,
    headers: ureq::http::HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("{}: {}", self.status, String::from_utf8_lossy(&self.body)))
    }

    fn ok(self) -> Value {
        assert!(
            (200..300).contains(&self.status),
            "{}: {}",
            self.status,
            String::from_utf8_lossy(&self.body)
        );
        if self.body.is_empty() { Value::Null } else { self.json() }
    }

    fn code(&self) -> (u16, String) {
        (self.status, self.json()["code"].as_str().unwrap_or_default().to_owned())
    }

    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
}

fn tone(path: PathBuf, hz: f32, secs: f32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let samples: Vec<u8> = (0..(secs * 48_000.0) as usize)
        .flat_map(|i| {
            let t = i as f32 / 48_000.0;
            let x = (t * hz * std::f32::consts::TAU).sin() * (0.2 + 0.1 * (t * hz / 90.0).sin());
            let s = ((x * 32_000.0) as i16).to_le_bytes();
            [s[0], s[1], s[0], s[1]]
        })
        .collect();
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&192_000u32.to_le_bytes());
    wav.extend_from_slice(b"\x04\0\x10\0data");
    wav.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    wav.extend_from_slice(&samples);
    std::fs::write(&path, wav).unwrap();
    // As if it had been there for a while.
    let old = std::time::SystemTime::now() - Duration::from_secs(60);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
}

const PASSWORD: &str = "correct horse";

impl Server {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..6 {
            let path = format!("media/Songs/Artist {i} - Song {i}.wav");
            tone(dir.path().join(path), 200.0 + 90.0 * i as f32, 8.0 + i as f32);
        }
        Self::open(dir)
    }

    fn open(dir: tempfile::TempDir) -> Self {
        Self::open_with(dir, |_| {})
    }

    fn open_with(dir: tempfile::TempDir, change: impl FnOnce(&mut Config)) -> Self {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_test_writer()
            .try_init();
        let mut config = Config::load(dir.path(), |_| None).unwrap();
        config.listen = "127.0.0.1:0".parse().unwrap();
        config.mdns = false;
        change(&mut config);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (app, address, stop, task) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind(config.listen).await.unwrap();
            let address = listener.local_addr().unwrap();
            let app = App::new(config).unwrap();
            *lock(&app.setup_code) = Some("ABCDEFGH".into());
            start(&app).await.unwrap();
            let (stop, stopped) = tokio::sync::oneshot::channel();
            let served = http::serve(app.clone(), listener, async {
                let _ = stopped.await;
            });
            let task = tokio::spawn(async move { served.await.unwrap() });
            (app, address, stop, task)
        });
        Self { app, address, stop: Some(stop), task: Some(task), runtime, dir }
    }

    fn call(&self, client: &Client, method: &str, path: &str, body: impl AsRef<[u8]>) -> Answer {
        let url = format!("http://{}{path}", self.address);
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .new_agent();
        let mut request = ureq::http::Request::builder().method(method).uri(url);
        for (name, value) in &client.headers {
            request = request.header(name, value);
        }
        let body = body.as_ref();
        if body.first() == Some(&b'{') {
            request = request.header("content-type", "application/json");
        }
        let mut answer = agent.run(request.body(body).unwrap()).unwrap();
        let bytes = answer.body_mut().with_config().limit(1 << 30).read_to_vec().unwrap();
        Answer { status: answer.status().as_u16(), headers: answer.headers().clone(), body: bytes }
    }

    fn api(&self, client: &Client, method: &str, path: &str, body: Value) -> Answer {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        self.call(client, method, &format!("/api/v1{path}"), body)
    }

    /// Creates the first account.
    fn admin(&self) -> Client {
        let body = json!({ "code": "abcdefgh", "name": "Boss", "password": PASSWORD });
        self.session(&self.api(&Client::default(), "POST", "/setup", body))
    }

    fn session(&self, answer: &Answer) -> Client {
        assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
        let cookie = answer.header("set-cookie");
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
        Client::default().with("cookie", cookie.split(';').next().unwrap()).with("x-rustycast", "1")
    }

    /// A station that plays the songs.
    fn station(&self, admin: &Client) -> i64 {
        self.wait("analysis", || {
            let stats = self.api(admin, "GET", "/library", Value::Null).ok();
            stats["tracks"] == 6 && stats["pending"] == 0
        });
        let id = self.api(admin, "POST", "/stations", json!({ "name": "Lobby" })).ok()["id"]
            .as_i64()
            .unwrap();
        let playlist = self
            .api(admin, "POST", &format!("/stations/{id}/playlists"), json!({ "name": "All" }))
            .ok();
        let path = format!("/stations/{id}/playlists/{}/folders", playlist["id"]);
        assert_eq!(
            self.api(admin, "PUT", &path, json!({ "folders": ["Songs"] })).ok()["tracks"],
            6
        );
        self.wait("audio", || self.status(admin, id)["state"] == "playing");
        id
    }

    fn status(&self, client: &Client, id: i64) -> Value {
        self.api(client, "GET", &format!("/stations/{id}"), Value::Null).ok()
    }

    fn wait(&self, what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(30), "waited too long for: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Opens a stream and returns the head of the answer and the connection.
    fn stream(&self, path: &str, headers: &str) -> (String, TcpStream) {
        let mut s = TcpStream::connect(self.address).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        // HTTP/1.0 has no chunks, and old players use it.
        write!(s, "GET {path} HTTP/1.0\r\nHost: x\r\n{headers}\r\n").unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        (String::from_utf8(head).unwrap(), s)
    }

    fn settings(&self, admin: &Client, change: impl Fn(&mut Value)) -> Answer {
        let mut settings = self.api(admin, "GET", "/settings", Value::Null).ok();
        change(&mut settings);
        self.api(admin, "PUT", "/settings", settings)
    }

    fn shut_down(mut self) -> tempfile::TempDir {
        let _ = self.stop.take().unwrap().send(());
        let start = Instant::now();
        self.runtime.block_on(self.task.take().unwrap()).unwrap();
        assert!(start.elapsed() < Duration::from_secs(6), "stopping took {:?}", start.elapsed());
        self.runtime.shutdown_timeout(Duration::from_secs(3));
        self.dir
    }
}

impl Client {
    fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|h| h.0 != name);
        self.headers.push((name.into(), value.into()));
        self
    }

    fn from(self, ip: &str) -> Self {
        self.with("x-forwarded-for", ip)
    }
}

/// What Snapcast gets within a second from the port for raw audio.
fn raw_audio(port: u16) -> Vec<u8> {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else { return Vec::new() };
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut data = vec![0; 192_000];
    let mut length = 0;
    while length < data.len() {
        match s.read(&mut data[length..]) {
            Ok(n) if n > 0 => length += n,
            _ => break,
        }
    }
    data.truncate(length);
    data
}

#[test]
fn snapcast_gets_audio_and_a_refused_address_is_reported() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let path = format!("/stations/{id}/access");
    let original = s.api(&admin, "GET", &path, Value::Null).ok();
    let allow = |enabled: bool, address: &str| {
        let mut access = original.clone();
        access["pcm"] = json!({ "enabled": enabled, "port": port, "allow": [address] });
        s.api(&admin, "PUT", &path, access).ok();
    };
    let refused = || {
        let alerts = s.api(&admin, "GET", "/alerts", Value::Null).ok();
        let mut found =
            alerts.as_array().unwrap().iter().filter(|a| a["kind"] == "raw_audio_refused");
        let first = found.next().map(|a| (a["station"].clone(), a["detail"].clone()));
        assert!(found.next().is_none(), "one is enough");
        first
    };

    // Snapcast says that it is connected, so only the panel can tell what is wrong.
    allow(true, "10.9.9.9");
    s.wait("the port", || TcpStream::connect(("127.0.0.1", port)).is_ok());
    assert!(raw_audio(port).is_empty());
    s.wait("the alert", || refused().is_some());
    assert_eq!(refused(), Some((json!(id), json!("127.0.0.1"))));

    allow(true, "127.0.0.1");
    // Snapcast connects again by itself.
    let audio = raw_audio(port);
    assert_eq!(audio.len(), 192_000);
    let loud = audio.chunks_exact(2).any(|b| i16::from_le_bytes([b[0], b[1]]).abs() > 1000);
    assert!(loud, "only silence");
    assert_eq!(refused(), None);

    // Switching only the DSP must not change the PCM framing. A depth change
    // reconnects with 24-bit samples in little-endian 32-bit words.
    let preset = format!("/stations/{id}/dsp/preset");
    let sound = s.api(&admin, "POST", &preset, json!({"preset":"hifi"})).ok();
    assert_eq!(sound["saved"]["normalize_tracks"], false);
    assert_eq!(sound["active"]["limiter"]["enabled"], false);
    let mut access = s.api(&admin, "GET", &path, Value::Null).ok();
    assert_eq!(access["pcm"]["depth"], "s16");
    access["pcm"]["depth"] = json!("s24");
    s.api(&admin, "PUT", &path, access).ok();
    s.wait("24-bit audio", || {
        let audio = raw_audio(port);
        let samples = || audio.chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
        audio.len() == 192_000
            && samples().all(|x| (-8388608..8388608).contains(&x))
            && samples().any(|x| x.abs() > 65536)
    });

    // Nobody needs the alert when the port is closed.
    allow(true, "10.9.9.9");
    s.wait("the alert again", || raw_audio(port).is_empty() && refused().is_some());
    allow(false, "10.9.9.9");
    s.wait("the end of the alert", || refused().is_none());
}

#[test]
fn migration_accepts_admin_keys_and_sessions_but_requires_confirmation() {
    let server = Server::new();
    let admin = server.admin();
    let key =
        server.api(&admin, "POST", "/api-keys", json!({"name":"transfer","role":"admin"})).ok();
    let token = key["key"].as_str().unwrap();
    let bearer = Client::default().with("authorization", &format!("Bearer {token}"));
    for client in [&admin, &bearer] {
        let call = |body| server.api(client, "POST", "/migration", body);
        // A temporary installation must never connect to the host's systemd socket.
        assert_eq!(call(json!({"action":"status"})).ok()["phase"], "unavailable");
        assert_eq!(call(json!({"action":"offer"})).status, 503);
        let pull = json!({"action":"pull","address":"10.0.0.1","code":"test","replace":false});
        assert_eq!(call(pull).status, 422);
        let activate =
            |replace| json!({"action":"activate_prepared","address":"10.0.0.1","replace":replace});
        assert_eq!(call(activate(false)).status, 422);
        assert_eq!(call(activate(true)).status, 503);
    }
}

#[test]
fn accounts_sessions_and_roles() {
    let s = Server::new();
    let nobody = Client::default();
    let status = s.api(&nobody, "GET", "/status", Value::Null).ok();
    assert_eq!((&status["setup_needed"], &status["account"]), (&json!(true), &Value::Null));
    let wrong = json!({ "code": "WRONG", "name": "x", "password": PASSWORD });
    assert_eq!(s.api(&nobody, "POST", "/setup", wrong).code(), (403, "wrong_code".into()));
    let weak = json!({ "code": "ABCDEFGH", "name": "x", "password": "short" });
    assert_eq!(s.api(&nobody, "POST", "/setup", weak).code(), (422, "weak_password".into()));
    let admin = s.admin();
    let again = json!({ "code": "ABCDEFGH", "name": "y", "password": PASSWORD });
    assert_eq!(s.api(&nobody, "POST", "/setup", again).status, 403, "works only once");

    // Another website can make the browser send the cookie, but not the header.
    let forged = Client { headers: vec![admin.headers[0].clone()] };
    assert_eq!(s.api(&forged, "POST", "/library/scan", Value::Null).code(), (403, "csrf".into()));
    assert_eq!(s.api(&forged, "GET", "/library", Value::Null).status, 200);
    assert_eq!(s.api(&admin, "POST", "/library/scan", Value::Null).status, 202);

    let id = s.station(&admin);
    let other =
        s.api(&admin, "POST", "/stations", json!({ "name": "Pool" })).ok()["id"].as_i64().unwrap();
    let mut clients = Vec::new();
    for role in ["viewer", "operator", "manager"] {
        let user = json!({ "name": role, "password": PASSWORD, "role": role, "stations": [id] });
        assert_eq!(s.api(&admin, "POST", "/users", user).status, 201);
        let login = s.api(&nobody, "POST", "/login", json!({ "name": role, "password": PASSWORD }));
        clients.push(s.session(&login));
    }
    let key = json!({ "name": "Home Assistant", "role": "operator", "stations": null });
    let key = s.api(&admin, "POST", "/api-keys", key).ok()["key"].as_str().unwrap().to_owned();
    clients.push(Client::default().with("authorization", &format!("Bearer {key}")));

    // What each of them may do: viewer, operator, manager, API key of an operator.
    let sound =
        s.api(&admin, "GET", &format!("/stations/{id}/dsp"), Value::Null).ok()["active"].clone();
    let table: Vec<(&str, String, Value, [bool; 4])> = vec![
        ("GET", format!("/stations/{id}"), Value::Null, [true, true, true, true]),
        ("GET", format!("/stations/{id}/queue"), Value::Null, [true, true, true, true]),
        (
            "PUT",
            format!("/stations/{id}/volume"),
            json!({ "volume": 0.5 }),
            [false, true, true, true],
        ),
        ("POST", format!("/stations/{id}/skip"), Value::Null, [false, true, true, true]),
        ("GET", format!("/stations/{id}/listeners"), Value::Null, [false, true, true, true]),
        (
            "PUT",
            format!("/stations/{id}/dsp"),
            json!({ "settings": sound, "save": false }),
            [false, false, true, false],
        ),
        (
            "POST",
            format!("/stations/{id}/playlists"),
            json!({ "name": "New" }),
            [false, false, true, false],
        ),
        ("POST", "/folders".into(), json!({ "path": "New" }), [false, false, true, false]),
        (
            "POST",
            "/tracks/names".into(),
            json!({ "tracks": [], "pattern": "{title}", "dry_run": true }),
            [false, false, true, false],
        ),
        (
            "POST",
            "/tracks/names".into(),
            json!({ "tracks": [], "pattern": "{title}", "dry_run": false }),
            [false, false, true, false],
        ),
        ("POST", "/tracks/names/undo".into(), json!({ "names": [] }), [false, false, true, false]),
        ("GET", format!("/stations/{id}/access"), Value::Null, [false; 4]),
        ("GET", "/users".into(), Value::Null, [false; 4]),
        ("GET", "/settings".into(), Value::Null, [false; 4]),
        ("GET", "/webhooks".into(), Value::Null, [false; 4]),
        ("POST", "/backups".into(), Value::Null, [false; 4]),
        ("POST", "/migration".into(), json!({"action": "offer"}), [false; 4]),
        ("DELETE", format!("/stations/{id}"), Value::Null, [false; 4]),
    ];
    for (method, path, body, allowed) in table {
        for (client, allowed) in clients.iter().zip(allowed) {
            let status = s.api(client, method, &path, body.clone()).status;
            assert_eq!(status < 300, allowed, "{method} {path}: {status}");
            assert!(allowed || status == 403, "{method} {path}: {status}");
        }
        assert_eq!(s.api(&nobody, method, &path, body).status, 401, "{method} {path}");
    }
    // Stations of others are invisible.
    assert_eq!(s.api(&clients[2], "GET", &format!("/stations/{other}"), Value::Null).status, 404);
    assert_eq!(
        s.api(&clients[2], "GET", "/stations", Value::Null).ok().as_array().unwrap().len(),
        1
    );
    assert_eq!(
        s.api(&clients[3], "GET", "/stations", Value::Null).ok().as_array().unwrap().len(),
        2
    );

    // Changing the password ends other sessions.
    let change = json!({ "current": PASSWORD, "new": "battery staple" });
    let answer = s.api(&clients[2], "PUT", "/password", change);
    assert_eq!(s.api(&clients[2], "GET", "/library", Value::Null).status, 401);
    let renewed = s.session(&answer);
    assert_eq!(s.api(&renewed, "GET", "/library", Value::Null).status, 200);
    assert_eq!(s.api(&renewed, "POST", "/logout", Value::Null).status, 204);
    assert_eq!(s.api(&renewed, "GET", "/library", Value::Null).status, 401);

    // Guessing gets slow.
    let guess = json!({ "name": "Boss", "password": "guess guess" });
    let results: Vec<u16> =
        (0..12).map(|_| s.api(&nobody, "POST", "/login", guess.clone()).status).collect();
    assert_eq!((results[0], results[11]), (401, 429));
    let right = json!({ "name": "Boss", "password": PASSWORD });
    assert_eq!(s.api(&nobody, "POST", "/login", right).status, 429);
    s.shut_down();
}

/// Every way to audio and to information about a station goes through the same rules.
#[test]
fn rules_apply_to_every_route() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    assert_eq!(s.settings(&admin, |v| v["trusted_proxies"] = json!(["127.0.0.1"])).status, 200);
    let access = |v: Value| s.api(&admin, "PUT", &format!("/stations/{id}/access"), v);
    // A misspelled rule is an error, not a rule that does nothing.
    for wrong in [json!({"block": ["10.0.0.1"]}), json!({"policy": {"deny": ["10.0.0.1"]}})] {
        assert!((400..500).contains(&access(wrong).status));
    }
    let outputs = ["mp3", "opus"];
    s.wait("HLS", || {
        s.call(&Client::default(), "GET", "/hls/lobby/mp3/index.m3u8", "").status == 200
    });

    let routes = |query: &str| {
        let client = Client::default().from("203.0.113.5");
        let text = |a: Answer| String::from_utf8(a.body).unwrap();
        // Known only to somebody who got a playlist earlier.
        let playlist = {
            let live = s.app.live(id).unwrap();
            live.engine().unwrap().hls("mp3").unwrap().playlist("").unwrap()
        };
        let segment = playlist.lines().rfind(|l| l.ends_with(".mp3")).unwrap().to_owned();
        let mut result = Vec::new();
        for o in outputs {
            let (head, _) =
                s.stream(&format!("/listen/lobby/{o}{query}"), "X-Forwarded-For: 203.0.113.5\r\n");
            result.push(head.split(' ').nth(1).unwrap().parse::<u16>().unwrap());
        }
        for path in [
            "/listen/lobby.m3u".to_owned(),
            "/listen/lobby.pls".into(),
            "/hls/lobby/live.m3u8".into(),
            "/hls/lobby/mp3/index.m3u8".into(),
            format!("/hls/lobby/mp3/{segment}"),
            "/api/v1/public/lobby".into(),
            "/api/v1/public/lobby/requests".into(),
        ] {
            let answer = s.call(&client, "GET", &format!("{path}{query}"), "");
            result.push(answer.status);
            if answer.status == 200 && !query.is_empty() && path.ends_with(".m3u8") {
                assert!(text(answer).contains("?token=s3cret"), "{path} must pass the token on");
            }
        }
        result
    };
    let all = |status: u16| vec![status; 9];
    assert_eq!(routes(""), all(200));

    access(json!({ "policy": { "exclusive": true, "allow": ["10.0.0.0/8"] } })).ok();
    assert_eq!(routes(""), all(403), "only listed addresses");
    access(json!({ "policy": { "exclusive": true, "allow": ["203.0.113.0/24"] } })).ok();
    assert_eq!(routes(""), all(200));
    access(json!({ "policy": { "block": ["203.0.113.5"] } })).ok();
    assert_eq!(routes(""), all(403), "blocked address");
    access(json!({ "token": "s3cret" })).ok();
    assert_eq!(routes(""), all(403), "token missing");
    assert_eq!(routes("?token=wrong"), all(403));
    assert_eq!(routes("?token=s3cret"), all(200));
    // Without a database, the country is unknown, and unknown countries are not on a list.
    access(json!({ "policy": { "country_mode": "allow", "countries": ["ES"] } })).ok();
    assert_eq!(routes(""), all(403));
    let alerts = s.api(&admin, "GET", "/alerts", Value::Null).ok();
    assert!(alerts.as_array().unwrap().iter().any(|a| a["kind"] == "geoip_missing"));
    assert_eq!(access(json!({ "policy": { "allow": ["everybody"] } })).status, 422);

    // Somebody who listens is disconnected as soon as the rules forbid it.
    access(json!({})).ok();
    let (_, mut stream) = s.stream("/listen/lobby/mp3", "X-Forwarded-For: 203.0.113.9\r\n");
    s.wait("listener", || s.status(&admin, id)["listeners"] == 1);
    access(json!({ "policy": { "block": ["203.0.113.9"] } })).ok();
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).unwrap();
    s.wait("no listener", || s.status(&admin, id)["listeners"] == 0);

    // Limits
    access(json!({ "max_listeners": 2, "max_listeners_per_ip": 1 })).ok();
    let head = |ip: &str| s.stream("/listen/lobby/mp3", &format!("X-Forwarded-For: {ip}\r\n"));
    let (one, _keep) = head("198.51.100.1");
    let (same, _) = head("198.51.100.1");
    let (two, _keep2) = head("198.51.100.2");
    let (three, _) = head("198.51.100.3");
    let ok = |h: &str| h.starts_with("HTTP/1.0 200");
    assert_eq!([ok(&one), ok(&same), ok(&two), ok(&three)], [true, false, true, false]);
    s.shut_down();
}

#[test]
fn panel_rules_and_proxies() {
    let s = Server::new();
    let admin = s.admin();
    s.station(&admin);
    // A header from somebody who is not a declared proxy changes nothing, but causes a hint.
    let liar = admin.clone().from("8.8.8.8");
    let rules = json!({ "exclusive": true, "allow": ["127.0.0.0/8", "192.168.0.0/16"] });
    assert_eq!(s.settings(&liar, |v| v["panel_access"] = rules.clone()).status, 200);
    assert_eq!(s.api(&liar, "GET", "/library", Value::Null).status, 200);
    let alerts = s.api(&admin, "GET", "/alerts", Value::Null).ok();
    assert!(alerts.as_array().unwrap().iter().any(|a| a["kind"] == "undeclared_proxy"));

    assert_eq!(s.settings(&admin, |v| v["trusted_proxies"] = json!(["127.0.0.1"])).status, 200);
    let outside = Client::default().from("8.8.8.8");
    let inside = Client::default().from("8.8.8.8, 192.168.1.7");
    for path in ["/", "/api/v1/status", "/api/v1/openapi.json", "/api/v1/events", "/stations"] {
        assert_eq!(s.call(&outside, "GET", path, "").status, 403, "{path}");
        assert_ne!(s.call(&inside, "GET", path, "").status, 403, "{path}");
    }
    // Listeners are not affected.
    assert_eq!(s.call(&outside, "GET", "/api/v1/public/lobby", "").status, 200);
    assert_eq!(s.call(&outside, "GET", "/healthz", "").status, 200);
    // Nobody can lock themselves out.
    let mine = admin.clone().from("192.168.1.7");
    let lockout = s.settings(&mine, |v| v["panel_access"]["allow"] = json!(["10.0.0.0/8"]));
    assert_eq!(lockout.code(), (409, "lockout".into()));
    let everybody = s.settings(&mine, |v| v["trusted_proxies"] = json!(["0.0.0.0/0"]));
    assert_eq!(everybody.status, 422);

    // Addresses are correct behind a proxy with HTTPS.
    let https =
        outside.with("x-forwarded-proto", "https").with("x-forwarded-host", "radio.example.com");
    let m3u = String::from_utf8(s.call(&https, "GET", "/listen/lobby.m3u", "").body).unwrap();
    assert!(m3u.contains("\nhttps://radio.example.com/listen/lobby/mp3\n"), "{m3u}");
    let login = json!({ "name": "Boss", "password": PASSWORD });
    let https = https.from("192.168.1.8");
    assert!(s.api(&https, "POST", "/login", login).header("set-cookie").contains("; Secure"));
    s.shut_down();
}

#[test]
fn streams_carry_audio_and_titles() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let (head, mut stream) = s.stream("/listen/lobby/mp3", "Icy-MetaData: 1\r\n");
    assert!(head.contains("icy-metaint: 16000") && head.contains("icy-name: Lobby"), "{head}");
    let mut block = vec![0; 16_001];
    stream.read_exact(&mut block).unwrap();
    assert!(block.windows(2).any(|w| w[0] == 0xFF && w[1] & 0xE0 == 0xE0), "MP3 frames");
    let mut title = vec![0; block[16_000] as usize * 16];
    stream.read_exact(&mut title).unwrap();
    let title = String::from_utf8(title).unwrap();
    assert!(title.starts_with("StreamTitle='Artist ") && title.contains(" - Song "), "{title}");

    let (_, mut opus) = s.stream("/listen/lobby/opus", "");
    let mut start = [0; 4];
    opus.read_exact(&mut start).unwrap();
    assert_eq!(&start, b"OggS");
    drop((stream, opus));

    // Raw audio for Snapcast: real time, 48 kHz, 16 bit, stereo.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let pcm = |allow: &str| json!({ "pcm": { "enabled": true, "port": port, "allow": [allow] } });
    let path = format!("/stations/{id}/access");
    let open = json!({ "pcm": { "enabled": true, "port": port, "allow": [] } });
    assert_eq!(s.api(&admin, "PUT", &path, open).status, 422, "never open to everybody");
    s.api(&admin, "PUT", &path, pcm("127.0.0.1")).ok();
    let mut raw = None;
    s.wait("raw audio", || {
        raw = TcpStream::connect(("127.0.0.1", port)).ok();
        raw.is_some()
    });
    let mut raw = raw.unwrap();
    raw.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut second = vec![0; 192_000];
    raw.read_exact(&mut second).unwrap();
    let began = Instant::now();
    raw.read_exact(&mut second).unwrap();
    raw.read_exact(&mut second).unwrap();
    let took = began.elapsed().as_secs_f32();
    assert!((1.7..2.3).contains(&took), "two seconds of audio took {took}");
    assert!(second.chunks(2).any(|b| i16::from_le_bytes([b[0], b[1]]).abs() > 1000));
    s.api(&admin, "PUT", &path, pcm("10.0.0.1")).ok();
    s.wait("refusal", || {
        let Ok(mut c) = TcpStream::connect(("127.0.0.1", port)) else { return false };
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.read(&mut [0; 16]).map_or(true, |n| n == 0)
    });

    // A paused station keeps its listeners.
    let (_, mut stream) = s.stream("/listen/lobby/mp3", "");
    let paused = s.api(&admin, "POST", &format!("/stations/{id}/pause"), Value::Null).ok();
    assert_eq!(paused["paused"], true);
    std::thread::sleep(Duration::from_millis(500));
    let mut data = vec![0; 100_000];
    stream.read_exact(&mut data).unwrap();
    s.shut_down();
}

#[test]
fn events_arrive_over_the_websocket() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let connect = |origin: Option<&str>, meters: bool| {
        let query = if meters { format!("?meters={id}&spectrum={id}") } else { String::new() };
        let mut request =
            format!("ws://{}/api/v1/events{query}", s.address).into_client_request().unwrap();
        request.headers_mut().insert("cookie", admin.headers[0].1.parse().unwrap());
        if let Some(origin) = origin {
            request.headers_mut().insert("origin", origin.parse().unwrap());
        }
        s.runtime.block_on(tokio_tungstenite::connect_async(request)).map(|c| c.0)
    };
    assert!(connect(Some("https://evil.example"), false).is_err(), "other websites are refused");
    let mut socket = connect(Some(&format!("http://{}", s.address)), true).unwrap();
    let mut next = |kind: &str| {
        for _ in 0..200 {
            let message = s.runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(10), socket.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap()
            });
            if let Ok(v) = serde_json::from_str::<Value>(message.to_text().unwrap_or_default())
                && v["type"] == kind
            {
                return v;
            }
        }
        panic!("no event of type {kind}");
    };
    assert_eq!(next("hello")["stations"][0]["name"], "Lobby");
    assert!(next("meters")["meters"]["output"].is_object() || next("meters")["meters"].is_object());
    let mut loudest = -100.0;
    s.wait("spectrum", || {
        let spectrum = next("spectrum")["spectrum"].clone();
        let levels = spectrum["output"].as_array().unwrap().iter();
        assert_eq!(levels.len(), spectrum["input"].as_array().unwrap().len());
        loudest = levels.map(|l| l.as_f64().unwrap()).fold(-100.0, f64::max);
        loudest > -40.0
    });
    assert!(loudest < 3.0, "{loudest} dB");
    s.api(&admin, "PUT", &format!("/stations/{id}/volume"), json!({ "volume": 0.25 })).ok();
    let mut volume = next("station")["station"]["volume"].clone();
    while volume != 0.25 {
        volume = next("station")["station"]["volume"].clone();
    }
    let track = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0]["id"].clone();
    let path = format!("/stations/{id}/queue");
    s.api(&admin, "POST", &path, json!({ "track": track })).ok();
    next("queue");
    let queue = s.api(&admin, "GET", &path, Value::Null).ok();
    assert_eq!((&queue[0]["track"], &queue[0]["source"]["type"]), (&track, &json!("queue")));
    let current = s.status(&admin, id)["now"]["history"].as_i64().unwrap();
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    s.wait("the queued track", || {
        let now = &s.status(&admin, id)["now"];
        now["history"].as_i64().unwrap_or(0) > current && now["track"] == track
    });
    let history = s.api(&admin, "GET", &format!("/stations/{id}/history"), Value::Null).ok();
    assert_eq!((&history[0]["track"], &history[1]["ending"]), (&track, &json!("skipped")));
    s.shut_down();
}

#[test]
fn station_eq_survives_a_restart_but_a_preview_does_not() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let path = format!("/stations/{id}/dsp");
    let mut settings = s.app.live(id).unwrap().engine().unwrap().dsp();
    settings.eq.enabled = true;
    settings.eq.bands[2].gain_db = -7.0;
    settings.eq.bands[2].dynamic.enabled = true;
    let update = |settings, save| {
        s.api(&admin, "PUT", &path, json!({"settings":settings, "save":save})).ok()
    };
    update(settings, true);
    let mut preview = settings;
    preview.eq.bands[2].gain_db = 2.0;
    update(preview, false);
    assert_eq!(s.app.live(id).unwrap().engine().unwrap().dsp(), preview);
    // Reopen through the same migration that runs during an upgrade from schema 16.
    let dir = s.shut_down();
    rusqlite::Connection::open(dir.path().join("rustycast.db"))
        .unwrap()
        .execute_batch("DROP TABLE deep_queue; PRAGMA user_version=16;")
        .unwrap();
    let s = Server::open(dir);
    assert_eq!(s.app.store.deep_pending(None).unwrap(), 0);
    assert_eq!(s.app.store.station(id).unwrap().dsp, settings);
    assert_eq!(s.app.live(id).unwrap().engine().unwrap().dsp(), settings);
    let after = s.api(&admin, "GET", &path, Value::Null).ok();
    assert_eq!(after["active"], after["saved"]);
    s.shut_down();
}

#[test]
fn playlists_can_have_their_own_sound() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let heard = || s.app.live(id).unwrap().engine().unwrap().dsp();
    let station_sound = heard();
    let mut settings = station_sound;
    settings.eq.bands[2].gain_db = -7.0;
    settings.eq.bands[2].dynamic.enabled = true;
    let preset = json!({ "name": "Evening", "settings": settings });
    let preset = s.api(&admin, "POST", "/presets", preset);
    assert_eq!(preset.status, 201);
    let preset = preset.json()["id"].to_string();

    let path = format!("/stations/{id}/playlists");
    let all = s.api(&admin, "GET", &path, Value::Null).ok()[0].clone();
    let path = format!("{path}/{}", all["id"]);
    let put = |preset: Value| {
        let mut body = all.clone();
        body["settings"]["preset"] = preset;
        s.api(&admin, "PUT", &path, body)
    };
    assert_eq!(put(json!("999")).status, 422);
    // The song on air already belongs to the playlist.
    put(json!(preset)).ok();
    assert_eq!(heard(), settings);
    let sound = s.status(&admin, id)["playlist_sound"].clone();
    assert_eq!((&sound["name"], &sound["preset"]), (&json!("All"), &json!("Evening")));
    assert_eq!(s.api(&admin, "DELETE", &format!("/presets/{preset}"), Value::Null).status, 409);

    // Whoever works on the sound of the station hears it, until the next song.
    let mut other = station_sound;
    other.limiter.drive_db = 1.0;
    let body = json!({ "settings": other, "save": true });
    s.api(&admin, "PUT", &format!("/stations/{id}/dsp"), body).ok();
    assert_eq!(heard(), other);
    assert_eq!(s.status(&admin, id)["playlist_sound"], Value::Null);
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    s.wait("the preset of the playlist", || heard() == settings);

    // A song that somebody chose does not come from the playlist.
    let track = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0]["id"].clone();
    s.api(&admin, "POST", &format!("/stations/{id}/queue"), json!({ "track": track })).ok();
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    s.wait("the sound of the station", || heard() == other);

    put(Value::Null).ok();
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    s.wait("another song", || s.status(&admin, id)["now"]["playlist"] == "All");
    assert_eq!(heard(), other);
    assert_eq!(
        s.api(&admin, "DELETE", &format!("/presets/{preset}"), Value::Null).status,
        204,
        "nobody uses it any more"
    );
    s.shut_down();
}

/// The messages of the WebSocket, for somebody with an API key.
fn events(s: &Server, key: &str) -> impl FnMut(&str) -> Value + use<> {
    let mut request = format!("ws://{}/api/v1/events", s.address).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {key}").parse().unwrap());
    let connect = tokio_tungstenite::connect_async(request);
    let (mut socket, _) = s.runtime.block_on(connect).unwrap();
    let handle = s.runtime.handle().clone();
    move |kind: &str| loop {
        let message = handle
            .block_on(async { tokio::time::timeout(Duration::from_secs(20), socket.next()).await });
        let message = message.expect(kind).unwrap().unwrap();
        let Ok(text) = message.to_text() else { continue };
        match serde_json::from_str::<Value>(text) {
            Ok(event) if event["type"] == kind => return event,
            _ => continue,
        }
    }
}

#[test]
fn moods_choose_among_playlists() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let key = |role: &str| {
        let body = json!({ "name": role, "role": role });
        s.api(&admin, "POST", "/api-keys", body).ok()["key"].as_str().unwrap().to_owned()
    };
    let (operator, viewer) = (key("operator"), key("viewer"));
    let mut next = events(&s, &operator);
    assert_eq!(next("hello")["name"], "RustyCast");
    let bearer = |key: &str| Client::default().with("authorization", &format!("Bearer {key}"));
    let (operator, viewer) = (bearer(&operator), bearer(&viewer));

    let lists = format!("/stations/{id}/playlists");
    let all = s.api(&admin, "GET", &lists, Value::Null).ok()[0].clone();
    let rename = |playlist: &Value, moods: Value| {
        let mut body = playlist.clone();
        body["settings"]["moods"] = moods;
        s.api(&admin, "PUT", &format!("{lists}/{}", playlist["id"]), body)
    };
    let saved = rename(&all, json!(["  Calm ", "calm", ""])).ok();
    assert_eq!(saved["settings"]["moods"], json!(["Calm"]));
    next("playlists");
    let other = json!({ "name": "Loud", "settings": { "moods": ["Party"] } });
    let loud = s.api(&admin, "POST", &lists, other).ok();
    let folders = format!("{lists}/{}/folders", loud["id"]);
    s.api(&admin, "PUT", &folders, json!({ "folders": ["Songs"] })).ok();
    assert_eq!(rename(&loud, json!(["x".repeat(41)])).status, 422);

    let mood = format!("/stations/{id}/mood");
    let status = s.status(&admin, id);
    assert_eq!((&status["mood"], &status["moods"]), (&Value::Null, &json!(["Calm", "Party"])));
    assert_eq!(s.api(&viewer, "PUT", &mood, json!({ "mood": "Party" })).status, 403);
    assert_eq!(s.api(&operator, "PUT", &mood, json!({ "mood": "Sad" })).status, 422);
    let status = s.api(&operator, "PUT", &mood, json!({ "mood": "party" })).ok();
    assert_eq!(status["mood"], "Party");
    while next("station")["station"]["mood"] != "Party" {}
    let planned = || {
        let queue = s.api(&admin, "GET", &format!("/stations/{id}/queue"), Value::Null).ok();
        let lists = queue.as_array().unwrap().iter().map(|u| u["playlist"].to_string());
        lists.collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(planned(), [r#""Loud""#.to_owned()].into());
    s.api(&operator, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    s.wait("the mood", || s.status(&admin, id)["now"]["playlist"] == "Loud");

    // A playlist chosen by hand comes first, and ends when it is turned off.
    let manual = format!("/stations/{id}/manual");
    s.api(&operator, "PUT", &manual, json!({ "playlist": all["id"], "minutes": 60 })).ok();
    assert!(planned().contains(r#""All""#));
    let enabled = |client: &Client, playlist: &Value, enabled: bool| {
        let path = format!("{lists}/{}/enabled", playlist["id"]);
        s.api(client, "PUT", &path, json!({ "enabled": enabled }))
    };
    assert_eq!(enabled(&viewer, &all, false).status, 403);
    let off = enabled(&operator, &all, false).ok();
    assert_eq!((&off["enabled"], &off["settings"]["moods"]), (&json!(false), &json!(["Calm"])));
    assert_eq!(s.status(&admin, id)["manual"], Value::Null);
    enabled(&operator, &all, true).ok();

    // It survives a restart, but not the loss of its last playlist.
    drop(next);
    let s = Server::open(s.shut_down());
    assert_eq!(s.status(&admin, id)["mood"], "Party");
    let path = format!("/stations/{id}/playlists/{}", loud["id"]);
    s.api(&admin, "DELETE", &path, Value::Null).ok();
    let status = s.status(&admin, id);
    assert_eq!((&status["mood"], &status["moods"]), (&Value::Null, &json!(["Calm"])));
    s.api(&operator, "PUT", &mood, json!({ "mood": "Calm" })).ok();
    assert_eq!(s.api(&operator, "DELETE", &mood, Value::Null).ok()["mood"], Value::Null);
    s.shut_down();
}

#[test]
fn presets_and_the_name_of_the_server_are_announced() {
    let s = Server::new();
    let admin = s.admin();
    let body = json!({ "name": "Viewer", "role": "viewer" });
    let key = s.api(&admin, "POST", "/api-keys", body).ok()["key"].as_str().unwrap().to_owned();
    let mut next = events(&s, &key);
    next("hello");
    let settings = s.api(&admin, "GET", "/presets", Value::Null).ok()[0]["settings"].clone();
    let preset = json!({ "name": "Mine", "settings": settings });
    let id = s.api(&admin, "POST", "/presets", preset).ok()["id"].clone();
    next("presets");
    s.api(&admin, "DELETE", &format!("/presets/{id}"), Value::Null).ok();
    next("presets");
    s.settings(&admin, |x| x["name"] = json!("Upstairs")).ok();
    assert_eq!(next("server")["name"], "Upstairs");
    s.shut_down();
}

#[test]
fn uploads_continue_and_files_are_managed() {
    let s = Server::new();
    let admin = s.admin();
    s.station(&admin);
    let source = s.dir.path().join("upload.wav");
    tone(source.clone(), 1234.0, 9.0);
    let data = std::fs::read(source).unwrap();

    let begin = |folder: &str, name: &str| {
        s.api(
            &admin,
            "POST",
            "/uploads",
            json!({ "folder": folder, "name": name, "size": data.len() }),
        )
    };
    assert_eq!(begin("../..", "x.wav").status, 422);
    assert_eq!(begin("", "virus.exe").status, 415);
    let id = begin("New/Deep", "../X - Y.wav").ok()["id"].as_str().unwrap().to_owned();
    let path = format!("/api/v1/uploads/{id}");
    let half = data.len() / 2;
    let first = s.call(&admin, "PATCH", &format!("{path}?offset=0"), &data[..half]);
    assert_eq!(first.ok()["offset"], half);
    assert_eq!(s.call(&admin, "PATCH", &format!("{path}?offset=0"), &data[..half]).status, 409);
    assert_eq!(s.call(&admin, "GET", &path, "").ok()["offset"], half);
    let done = s.call(&admin, "PATCH", &format!("{path}?offset={half}"), &data[half..]).ok();
    let track = done["track"].as_i64().unwrap();
    let get = |id: i64| s.api(&admin, "GET", &format!("/tracks/{id}"), Value::Null).ok();
    assert_eq!(get(track)["path"], "New/Deep/_X - Y.wav");
    assert_eq!(get(track)["artist"], "X");

    // Tags end up in the file, and the file stays the same track.
    let tags = json!({ "title": "Título", "artist": "Ella", "year": "1999" });
    assert_eq!(
        s.api(&admin, "PUT", &format!("/tracks/{track}/tags"), tags).ok()["title"],
        "Título"
    );
    let media = s.dir.path().join("media");
    let relative = get(track)["path"].as_str().unwrap().to_owned();
    assert_eq!(
        rustycast_media::Tags::read(&media.join(&relative)).unwrap().artist.as_deref(),
        Some("Ella")
    );
    let found = s.api(&admin, "GET", "/tracks?search=titul", Value::Null).ok();
    assert_eq!(found["total"], 1, "search ignores accents");

    // Cue points
    s.wait("analysis", || get(track)["analysis"] == "ready" || get(track)["duration"].is_number());
    let cue = |v: Value| s.api(&admin, "PUT", &format!("/tracks/{track}/cue"), v);
    assert_eq!(cue(json!({ "cue_in": 5.0, "cue_out": 2.0 })).status, 422);
    assert_eq!(
        cue(json!({ "cue_in": 1.0, "cue_out": 7.0, "mix_at": 6.0 })).ok()["manual"]["cue_in"],
        1.0
    );

    // Listening in the browser needs ranges.
    let part = s.call(
        &admin.clone().with("range", "bytes=0-3"),
        "GET",
        &format!("/api/v1/tracks/{track}/audio"),
        "",
    );
    assert_eq!((part.status, &part.body[..]), (206, &b"RIFF"[..]));

    // Moving, deleting and restoring
    let ids = json!({ "tracks": [track] });
    s.api(&admin, "POST", "/tracks/move", json!({ "tracks": [track], "folder": "Songs" })).ok();
    assert!(get(track)["path"].as_str().unwrap().starts_with("Songs/"));
    s.api(&admin, "POST", "/folders/rename", json!({ "from": "Songs", "to": "Música" })).ok();
    let path = get(track)["path"].as_str().unwrap().to_owned();
    assert!(path.starts_with("Música/") && media.join(&path).exists());
    s.api(&admin, "POST", "/tracks/trash", ids.clone()).ok();
    assert!(!media.join(&path).exists() && get(track)["trashed_at"].is_number());
    s.api(&admin, "POST", "/tracks/restore", ids.clone()).ok();
    assert!(media.join(&path).exists());
    assert_eq!(get(track)["path"], path.as_str());
    s.api(&admin, "POST", "/tracks/trash", ids.clone()).ok();
    s.api(&admin, "POST", "/tracks/purge", ids).ok();
    assert_eq!(s.api(&admin, "GET", &format!("/tracks/{track}"), Value::Null).status, 404);
    assert_eq!(std::fs::read_dir(s.dir.path().join("trash")).unwrap().count(), 0);
    let folders = s.api(&admin, "GET", "/folders", Value::Null).ok();
    assert!(
        folders.as_array().unwrap().iter().any(|f| f["path"] == "New/Deep"),
        "empty folders are shown"
    );
    assert_eq!(s.api(&admin, "POST", "/folders/delete", json!({ "path": "Música" })).status, 409);
    assert_eq!(s.api(&admin, "POST", "/folders/delete", json!({ "path": "New/Deep" })).status, 204);

    // A folder with everything inside
    s.api(&admin, "POST", "/folders/rename", json!({ "from": "Música", "to": "New/Old" })).ok();
    std::fs::write(media.join("New/Old/.DS_Store"), "x").unwrap();
    let remove = json!({ "path": "New", "tracks": true });
    std::fs::write(media.join("New/cover.jpg"), "x").unwrap();
    assert_eq!(s.api(&admin, "POST", "/folders/delete", remove.clone()).status, 409);
    std::fs::remove_file(media.join("New/cover.jpg")).unwrap();
    assert_eq!(s.api(&admin, "POST", "/folders/delete", remove).status, 204);
    assert!(!media.join("New").exists());
    let trash = s.api(&admin, "GET", "/tracks?filter=trash", Value::Null).ok();
    assert_eq!(trash["total"], 6);
    let ids = json!({ "tracks": [trash["tracks"][0]["id"]] });
    s.api(&admin, "POST", "/tracks/restore", ids).ok();
    assert_eq!(std::fs::read_dir(media.join("New/Old")).unwrap().count(), 1);
    s.shut_down();
}

#[test]
fn many_files_are_renamed_at_once() {
    let s = Server::new();
    let admin = s.admin();
    s.wait("the library", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });
    let songs = s.dir.path().join("media/Songs");
    let list = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok();
    let ids: Vec<Value> =
        list["tracks"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect();
    let rename = |tracks: &[Value], pattern: &str, dry_run: bool| {
        let body = json!({ "tracks": tracks, "pattern": pattern, "first": 9, "dry_run": dry_run });
        s.api(&admin, "POST", "/tracks/names", body)
    };
    for wrong in ["{artist}", "{title}/{n}", "{title} {bpm}", ""] {
        assert_eq!(rename(&ids, wrong, true).status, 422, "{wrong}");
    }
    let body = json!({ "tracks": ids, "pattern": "{title}" });
    assert_eq!(s.api(&Client::default(), "POST", "/tracks/names", body).status, 401);

    // What is shown before is what happens.
    let plan = rename(&ids, "{n}. {title}", true).ok();
    assert_eq!(
        (&plan[0]["to"], &plan[5]["to"]),
        (&json!("Songs/09. Song 0.wav"), &json!("Songs/14. Song 5.wav"))
    );
    assert!(songs.join("Artist 0 - Song 0.wav").exists(), "only shown");
    assert_eq!(rename(&ids, "{n}. {title}", false).ok(), plan);
    assert!(songs.join("09. Song 0.wav").exists() && !songs.join("Artist 0 - Song 0.wav").exists());
    let track = s.api(&admin, "GET", &format!("/tracks/{}", ids[0]), Value::Null).ok();
    assert_eq!(
        (&track["path"], &track["title"]),
        (&json!("Songs/09. Song 0.wav"), &json!("Song 0")),
        "the tags stay"
    );

    // Only what is between the spaces has a limited length.
    rename(&ids[..1], &format!("{}{{n}}. {{title}}  ", " ".repeat(300)), false).ok();
    let log = s.api(&admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(log.contains("\"1 tracks: {n}. {title}\""), "{log}");

    // Three with the same name, and characters that no name may have.
    let same = &ids[..3];
    let tags = json!({ "title": "Same", "artist": "AC/DC" });
    s.api(&admin, "POST", "/tracks/tags", json!({ "tracks": same, "tags": tags })).ok();
    let plan = rename(same, "{artist} - {title}", true).ok();
    let to: Vec<&str> =
        plan.as_array().unwrap().iter().map(|n| n["to"].as_str().unwrap()).collect();
    assert_eq!(
        to,
        ["Songs/AC_DC - Same.wav", "Songs/AC_DC - Same (2).wav", "Songs/AC_DC - Same (3).wav"]
    );
    assert_eq!(rename(same, "{artist} - {title}", false).ok(), plan);
    let again = rename(same, "{artist} - {title}", false).ok();
    assert!(again.as_array().unwrap().iter().all(|n| n["from"] == n["to"]), "{again}");
    assert_eq!(std::fs::read_dir(&songs).unwrap().count(), 6, "none was replaced");

    // One that cannot be renamed does not stop the others.
    s.api(&admin, "POST", "/tracks/trash", json!({ "tracks": [ids[5]] })).ok();
    let done = rename(&[ids[5].clone(), ids[4].clone()], "{title}", false).ok();
    assert_eq!(
        (&done[0]["problem"], &done[1]["problem"]),
        (&json!("the file is not available"), &Value::Null)
    );
    assert!(songs.join("Song 4.wav").exists());
    s.shut_down();
}

/// A server with its six songs known, and what is needed to rename them.
struct Songs {
    s: Server,
    admin: Client,
    folder: PathBuf,
    ids: Vec<Value>,
}

impl Songs {
    fn new() -> Self {
        let s = Server::new();
        let admin = s.admin();
        s.wait("the library", || {
            let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
            stats["tracks"] == 6 && stats["pending"] == 0
        });
        let list = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok();
        let ids = list["tracks"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect();
        Self { folder: s.dir.path().join("media/Songs"), s, admin, ids }
    }

    fn title(&self, id: &Value, title: &str) {
        let body = json!({ "tracks": [id], "tags": { "title": title } });
        let done = self.s.api(&self.admin, "POST", "/tracks/tags", body).ok();
        assert_eq!(done["changed"], 1, "{done}");
    }

    fn rename(&self, tracks: &[Value], dry_run: bool) -> Answer {
        let body = json!({ "tracks": tracks, "pattern": "{title}", "dry_run": dry_run });
        self.s.api(&self.admin, "POST", "/tracks/names", body)
    }

    /// Renames, after checking that the preview told the same.
    fn renamed(&self, tracks: &[Value]) -> Value {
        let plan = self.rename(tracks, true).ok();
        let done = self.rename(tracks, false).ok();
        assert_eq!(done, plan, "the preview said something else");
        done
    }

    fn files(&self) -> usize {
        std::fs::read_dir(&self.folder).unwrap().count()
    }
}

#[test]
fn a_file_without_anything_to_name_it_after_keeps_its_name() {
    let songs = Songs::new();
    songs.title(&songs.ids[0], "...");
    songs.title(&songs.ids[2], ". .");
    let done = songs.renamed(&songs.ids[..3]);
    assert_eq!(done[2]["from"], done[2]["to"], "no hidden file");
    assert_eq!(
        (&done[0]["to"], &done[0]["problem"]),
        (&json!("Songs/Artist 0 - Song 0.wav"), &json!("there is nothing to name the file after"))
    );
    assert_eq!(done[1]["problem"], Value::Null);
    assert!(songs.folder.join("Artist 0 - Song 0.wav").exists(), "the extension stays");
    songs.s.shut_down();
}

#[test]
fn the_name_of_a_missing_track_is_taken() {
    let songs = Songs::new();
    songs.title(&songs.ids[0], "Ghost");
    songs.renamed(&songs.ids[..1]);
    std::fs::remove_file(songs.folder.join("Ghost.wav")).unwrap();
    songs.s.wait("the file to be missed", || {
        let path = format!("/tracks/{}", songs.ids[0]);
        songs.s.api(&songs.admin, "GET", &path, Value::Null).ok()["missing"] == true
    });
    songs.title(&songs.ids[1], "Ghost");
    let done = songs.renamed(&songs.ids[1..2]);
    assert_eq!(
        (&done[0]["to"], &done[0]["problem"]),
        (&json!("Songs/Ghost (2).wav"), &Value::Null)
    );
    songs.s.shut_down();
}

#[test]
fn a_file_that_cannot_be_moved_stays_where_it_was() {
    let songs = Songs::new();
    let (ghost, id) = (&songs.ids[0], &songs.ids[1]);
    let name = "Artist 0 - Song 0.wav";
    let into = |id: &Value| {
        let body = json!({ "tracks": [id], "folder": "Other" });
        songs.s.api(&songs.admin, "POST", "/tracks/move", body)
    };
    into(ghost).ok();
    let other = songs.s.dir.path().join("media/Other").join(name);
    std::fs::remove_file(&other).unwrap();
    songs.s.wait("the file to be missed", || {
        let path = format!("/tracks/{ghost}");
        songs.s.api(&songs.admin, "GET", &path, Value::Null).ok()["missing"] == true
    });
    let path = format!("/tracks/{id}/name");
    songs.s.api(&songs.admin, "PUT", &path, json!({ "name": name })).ok();

    // The place is free on the disk, but not in the database.
    assert_eq!(into(id).status, 409);
    assert!(songs.holds(name) && !other.exists());
    assert_eq!(songs.path(id), format!("Songs/{name}"));
    songs.s.shut_down();
}

#[test]
fn a_file_that_cannot_be_restored_stays_in_the_trash() {
    let songs = Songs::new();
    let (ghost, id) = (&songs.ids[0], &songs.ids[1]);
    let name = "Artist 1 - Song 1.wav";
    let send = |action: &str, id: &Value| {
        let body = json!({ "tracks": [id] });
        songs.s.api(&songs.admin, "POST", &format!("/tracks/{action}"), body)
    };
    send("trash", id).ok();
    let path = format!("/tracks/{ghost}/name");
    songs.s.api(&songs.admin, "PUT", &path, json!({ "name": name })).ok();
    std::fs::remove_file(songs.folder.join(name)).unwrap();
    songs.s.wait("the file to be missed", || {
        let path = format!("/tracks/{ghost}");
        songs.s.api(&songs.admin, "GET", &path, Value::Null).ok()["missing"] == true
    });

    // The place is free on the disk, but not in the database.
    assert_eq!(send("restore", id).status, 409);
    assert!(!songs.folder.join(name).exists(), "a scan would give it to the other track");

    // It works as soon as nobody has the name any more.
    send("trash", ghost).ok();
    send("restore", id).ok();
    assert!(songs.folder.join(name).exists());
    assert_eq!(songs.path(id), format!("Songs/{name}"));
    songs.s.shut_down();
}

#[test]
fn a_name_that_is_left_is_free_in_any_case() {
    let songs = Songs::new();
    songs.title(&songs.ids[0], "Shout");
    songs.renamed(&songs.ids[..1]);
    songs.title(&songs.ids[0], "Other");
    songs.title(&songs.ids[1], "shout");
    let done = songs.renamed(&songs.ids[..2]);
    assert_eq!(done[1]["to"], "Songs/shout.wav");
    assert_eq!(songs.files(), 6);
    // Only the case of its own name changes, so it needs no number.
    songs.title(&songs.ids[1], "SHOUT");
    assert_eq!(songs.renamed(&songs.ids[1..2])[0]["to"], "Songs/SHOUT.wav");
    assert!(
        std::fs::read_dir(&songs.folder).unwrap().any(|e| e.unwrap().file_name() == "SHOUT.wav")
    );
    assert_eq!(songs.files(), 6);
    songs.s.shut_down();
}

#[test]
fn a_name_that_is_written_another_way_is_still_its_own() {
    let songs = Songs::new();
    // The same word with one character for the accented letter, and with two.
    songs.title(&songs.ids[0], "Cafe\u{301}");
    songs.renamed(&songs.ids[..1]);
    songs.title(&songs.ids[0], "Caf\u{e9}");
    let done = songs.renamed(&songs.ids[..1]);
    assert_eq!(
        (&done[0]["to"], &done[0]["problem"]),
        (&json!("Songs/Caf\u{e9}.wav"), &Value::Null)
    );
    assert_eq!(songs.files(), 6);
    songs.s.shut_down();
}

#[test]
fn a_file_that_fails_to_be_renamed_keeps_its_name() {
    use std::os::unix::fs::PermissionsExt;
    let songs = Songs::new();
    let allow = |mode| {
        std::fs::set_permissions(&songs.folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o555);
    // Whoever may write anyway, like root, cannot see this fail.
    let protected = std::fs::File::create(songs.folder.join("probe")).is_err();
    let done = protected.then(|| songs.rename(&songs.ids[..1], false).ok());
    allow(0o755);
    if let Some(done) = done {
        assert_ne!(done[0]["problem"], Value::Null);
        assert_eq!(done[0]["to"], done[0]["from"]);
    }
    songs.s.shut_down();
}

#[test]
fn a_guessed_artist_stays_when_only_the_title_is_corrected() {
    let songs = Songs::new();
    let id = &songs.ids[0];
    let file = songs.folder.join("Artist 0 - Song 0.wav");
    let artist = || {
        let track = songs.s.api(&songs.admin, "GET", &format!("/tracks/{id}"), Value::Null).ok();
        track["artist"].clone()
    };
    assert_eq!(Tags::read(&file).unwrap().artist, None, "it was guessed");
    songs.title(id, "Better");
    assert_eq!(artist(), "Artist 0");
    let tags = Tags::read(&file).unwrap();
    assert_eq!(
        (tags.title.as_deref(), tags.artist.as_deref()),
        (Some("Better"), Some("Artist 0")),
        "the file alone tells both"
    );

    // An artist in the file is not replaced by what the library knew.
    let edit = TagEdit { artist: Some("Ella".into()), ..Default::default() };
    Tags::write(&file, &edit).unwrap();
    songs.title(id, "Best");
    assert_eq!(artist(), "Ella");
    songs.s.shut_down();
}

#[test]
fn title_and_artist_stay_when_the_name_they_came_from_changes() {
    let songs = Songs::new();
    let id = &songs.ids[0];
    let names = || {
        let track = songs.s.api(&songs.admin, "GET", &format!("/tracks/{id}"), Value::Null).ok();
        (track["artist"].clone(), track["title"].clone())
    };
    let edit = |tags: Value| {
        let body = json!({ "tracks": [id], "tags": tags });
        let done = songs.s.api(&songs.admin, "POST", "/tracks/tags", body).ok();
        assert_eq!(done["changed"], 1, "{done}");
        names()
    };
    // The file has no tags: both were guessed from its name.
    let both = (json!("Artist 0"), json!("Song 0"));
    assert_eq!(names(), both);
    // A title of its own, and no artist, is a complete answer. Without it, both are guessed again.
    let own = json!({ "title": "Song 0", "artist": "" });
    assert_eq!(edit(own), (json!(""), json!("Song 0")));
    assert_eq!(edit(json!({ "title": "" })), both);
    songs.renamed(&songs.ids[..1]);
    assert_eq!(edit(json!({ "genre": "Rock" })), both, "after a change of something else");
    let relative = songs.path(id).as_str().unwrap().to_owned();
    assert_eq!(relative, "Songs/Song 0.wav");
    rustycast_server::library::import(&songs.s.app, &relative).unwrap();
    assert_eq!(names(), both, "after a change on the disk");

    // What somebody empties is guessed again, and nothing else.
    assert_eq!(edit(json!({ "title": "" })), both);
    assert_eq!(edit(json!({ "artist": "" })), (json!(""), json!("Song 0")));
    assert_eq!(edit(json!({ "artist": "Ella" })), (json!("Ella"), json!("Song 0")));
    assert_eq!(edit(json!({ "title": "Other" })), (json!("Ella"), json!("Other")));
    assert_eq!(edit(json!({ "title": "" })), (json!("Ella"), json!("Song 0")));
    songs.s.shut_down();
}

impl Songs {
    fn undo(&self, names: &Value) -> Value {
        let body = json!({ "names": names });
        self.s.api(&self.admin, "POST", "/tracks/names/undo", body).ok()
    }

    fn path(&self, id: &Value) -> Value {
        let path = format!("/tracks/{id}");
        self.s.api(&self.admin, "GET", &path, Value::Null).ok()["path"].clone()
    }

    fn holds(&self, name: &str) -> bool {
        std::fs::read_dir(&self.folder).unwrap().any(|e| e.unwrap().file_name() == name)
    }
}

/// What an undo answers for one entry that stayed.
fn stayed(entry: &Value, problem: &str) -> Value {
    let (track, to) = (&entry["track"], &entry["to"]);
    json!({ "track": track, "from": to, "to": to, "problem": problem })
}

#[test]
fn renaming_many_can_be_undone() {
    let songs = Songs::new();
    // Copied by hand, with a name that nobody could type in the panel.
    let odd = songs.folder.join("Who is it?.wav");
    std::fs::rename(songs.folder.join("Artist 1 - Song 1.wav"), odd).unwrap();
    songs.s.wait("the new name", || songs.path(&songs.ids[1]) == "Songs/Who is it?.wav");
    songs.title(&songs.ids[0], "First");
    songs.renamed(&songs.ids[..1]);
    // The second gets the name that the first leaves.
    songs.title(&songs.ids[0], "Second");
    songs.title(&songs.ids[1], "First");
    let done = songs.renamed(&songs.ids[..2]);
    assert_eq!(done[1]["to"], "Songs/First.wav");

    let back = songs.undo(&done);
    for i in 0..2 {
        let (before, after) = (&done[i], &back[i]);
        assert_eq!(
            after,
            &json!({ "track": before["track"], "from": before["to"], "to": before["from"],
                "problem": null })
        );
        assert_eq!(songs.path(&songs.ids[i]), before["from"]);
    }
    assert!(songs.holds("Who is it?.wav") && songs.holds("First.wav") && songs.files() == 6);
    // Nothing to do for one that kept its name.
    let same = json!([{ "track": songs.ids[2], "from": "Songs/x.wav", "to": "Songs/x.wav" }]);
    assert_eq!(songs.undo(&same)[0]["problem"], Value::Null);
    let log = songs.s.api(&songs.admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(log.contains("2 tracks: undo"), "{log}");
    songs.s.shut_down();
}

#[test]
fn what_has_changed_since_is_not_undone() {
    let songs = Songs::new();
    for (i, id) in songs.ids.iter().enumerate() {
        songs.title(id, &format!("New {i}"));
    }
    let mut done = songs.renamed(&songs.ids).as_array().unwrap().clone();
    let api = |method: &str, path: &str, body: Value| {
        songs.s.api(&songs.admin, method, path, body).ok();
    };
    let moved = json!({ "tracks": [songs.ids[1]], "folder": "Other" });
    api("POST", "/tracks/move", moved);
    api("POST", "/tracks/trash", json!({ "tracks": [songs.ids[2]] }));
    std::fs::write(songs.folder.join("Artist 3 - Song 3.wav"), "somebody else").unwrap();
    // Renamed again, to the old name of another one, and then lost.
    let ghost = json!({ "name": "Artist 5 - Song 5.wav" });
    api("PUT", &format!("/tracks/{}/name", songs.ids[0]), ghost);
    std::fs::remove_file(songs.folder.join("Artist 5 - Song 5.wav")).unwrap();
    songs.s.wait("the file to be missed", || {
        let path = format!("/tracks/{}", songs.ids[0]);
        songs.s.api(&songs.admin, "GET", &path, Value::Null).ok()["missing"] == true
    });
    done.push(json!({ "track": 999_999, "from": "Songs/a.wav", "to": "Songs/b.wav" }));

    let back = songs.undo(&json!(done));
    let changed = "the file has changed since then";
    let taken = "a file with this name already exists";
    for (i, problem) in [(0, changed), (1, changed), (2, changed), (3, taken), (5, taken)] {
        assert_eq!(back[i], stayed(&done[i], problem), "{i}");
    }
    assert_eq!(back[6], stayed(&done[6], "not found"));
    assert_eq!(back[4]["problem"], Value::Null);
    assert_eq!(songs.path(&songs.ids[4]), "Songs/Artist 4 - Song 4.wav");
    assert_eq!(songs.path(&songs.ids[3]), "Songs/New 3.wav");
    let other = std::fs::read(songs.folder.join("Artist 3 - Song 3.wav")).unwrap();
    assert_eq!(other, b"somebody else");
    songs.s.shut_down();
}

#[test]
fn a_limited_manager_undoes_only_what_is_theirs() {
    let songs = Songs::new();
    let ok =
        |method: &str, path: &str, body: Value| songs.s.api(&songs.admin, method, path, body).ok();
    let station = |name: &str| ok("POST", "/stations", json!({ "name": name }))["id"].clone();
    let (own, other) = (station("Own"), station("Other"));
    let user = json!({ "name": "p", "password": PASSWORD, "role": "manager", "stations": [own] });
    ok("POST", "/users", user);
    let login = json!({ "name": "p", "password": PASSWORD });
    let manager = songs.s.session(&songs.s.api(&Client::default(), "POST", "/login", login));
    ok("POST", "/folders", json!({ "path": "Theirs" }));
    ok("PUT", "/folders/stations", json!({ "path": "Songs", "stations": [own] }));
    ok("PUT", "/folders/stations", json!({ "path": "Theirs", "stations": [other] }));

    let body = json!({ "tracks": songs.ids[..3], "pattern": "{title}" });
    let done = songs.s.api(&manager, "POST", "/tracks/names", body).ok();
    assert_eq!(songs.path(&songs.ids[2]), "Songs/Song 2.wav");
    ok("POST", "/tracks/move", json!({ "tracks": [songs.ids[1]], "folder": "Theirs" }));

    let mut names = done.as_array().unwrap().clone();
    // The track of somebody else, at its true place too, looks like one that does not exist.
    for id in [songs.ids[1].clone(), json!(999_999)] {
        for from in ["Theirs/Mine.wav", "Theirs/Song 1.wav"] {
            names.push(json!({ "track": id, "from": from, "to": "Theirs/Song 1.wav" }));
        }
    }
    let undo = json!({ "names": names });
    let back = songs.s.api(&manager, "POST", "/tracks/names/undo", undo).ok();
    for i in [0, 2] {
        assert_eq!(back[i]["problem"], Value::Null);
        assert_eq!(songs.path(&songs.ids[i]), done[i]["from"]);
    }
    assert_eq!(back[1], stayed(&names[1], "not found"));
    assert_eq!(back[3], stayed(&names[3], "not found"));
    assert_eq!(songs.path(&songs.ids[1]), "Theirs/Song 1.wav");
    for (theirs, unknown) in [(3, 5), (4, 6)] {
        assert_eq!(back[theirs]["problem"], back[unknown]["problem"]);
    }
    songs.s.shut_down();
}

#[test]
fn an_undo_cannot_leave_the_folder() {
    let songs = Songs::new();
    let id = &songs.ids[0];
    let outside = songs.s.dir.path().join("outside.wav").to_str().unwrap().to_owned();
    let refused = |current: &str, names: &[&str]| {
        for name in names {
            let entry = json!({ "track": id, "from": name, "to": current });
            let problem = format!("`{name}` cannot be used as a name");
            assert_eq!(songs.undo(&json!([entry]))[0], stayed(&entry, &problem), "{name:?}");
            assert_eq!(songs.path(id), current);
        }
    };
    refused(
        "Songs/Artist 0 - Song 0.wav",
        &[
            "../x.wav",
            "Songs/../x.wav",
            "Songs/../../x.wav",
            "x.wav",
            "/Songs/x.wav",
            "Songs/a/x.wav",
            "Songs/.x.wav",
            "Songs/x.mp3",
            "Songs/x",
            "Songs/",
            "Songs/a .wav",
            "Songs/a
.wav",
            &outside,
        ],
    );
    // In the main folder, where a name in front of a slash is not expected either.
    let top = json!({ "tracks": [id], "folder": "" });
    songs.s.api(&songs.admin, "POST", "/tracks/move", top).ok();
    refused("Artist 0 - Song 0.wav", &["../x.wav", "/x.wav", "..", "Songs/x.wav", &outside]);
    assert!(!songs.s.dir.path().join("outside.wav").exists());
    songs.s.shut_down();
}

#[test]
fn renaming_many_starts_only_if_all_are_known() {
    let songs = Songs::new();
    let ids = [songs.ids[0].clone(), json!(999_999)];
    assert_eq!(songs.rename(&ids, false).status, 404);
    assert!(songs.folder.join("Artist 0 - Song 0.wav").exists(), "nothing was renamed");
    // Gone from the disk, whether or not this is known yet.
    std::fs::remove_file(songs.folder.join("Artist 1 - Song 1.wav")).unwrap();
    let done = songs.renamed(&songs.ids[1..2]);
    assert_eq!(done[0]["problem"], "the file is not available");
    songs.s.shut_down();
}

#[test]
fn stations_have_folders_of_their_own_and_share_playlists() {
    let s = Server::new();
    let admin = s.admin();
    let lobby = s.station(&admin);
    let pool =
        s.api(&admin, "POST", "/stations", json!({ "name": "Pool" })).ok()["id"].as_i64().unwrap();
    let user = json!({ "name": "p", "password": PASSWORD, "role": "manager", "stations": [pool] });
    assert_eq!(s.api(&admin, "POST", "/users", user).status, 201);
    let login = json!({ "name": "p", "password": PASSWORD });
    let guest = s.session(&s.api(&Client::default(), "POST", "/login", login));
    let count = |client: &Client, query: &str| {
        s.api(client, "GET", &format!("/tracks{query}"), Value::Null).ok()["total"].clone()
    };
    let track = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0]["id"].clone();
    assert_eq!(count(&guest, ""), 6, "folders are shared unless somebody limits them");

    let limit = |client: &Client, stations: Value| {
        let body = json!({ "path": "Songs", "stations": stations });
        s.api(client, "PUT", "/folders/stations", body).status
    };
    assert_eq!(limit(&admin, json!([999])), 422);
    assert_eq!(limit(&admin, json!([lobby])), 204);
    assert_eq!(limit(&guest, Value::Null), 403);
    let status = |client: &Client, method: &str, path: &str, body: Value| {
        s.api(client, method, path, body).status
    };
    let ids = json!({ "tracks": [track] });
    let into = json!({ "tracks": [track], "folder": "" });
    let put = json!({ "folder": "Songs", "name": "x.wav", "size": 5 });
    let names =
        |dry_run: bool| json!({ "tracks": [track], "pattern": "{title}", "dry_run": dry_run });
    let undo = json!({ "names": [{ "track": track, "from": "Songs/a.wav", "to": "Songs/b.wav" }] });
    for (method, path, body) in [
        ("GET", format!("/tracks/{track}"), Value::Null),
        ("GET", format!("/tracks/{track}/audio"), Value::Null),
        ("GET", format!("/tracks/{track}/artwork"), Value::Null),
        ("GET", format!("/tracks/{track}/waveform"), Value::Null),
        ("PUT", format!("/tracks/{track}/tags"), json!({ "title": "x" })),
        ("PUT", format!("/tracks/{track}/name"), json!({ "name": "x.wav" })),
        ("POST", "/tracks/trash".into(), ids.clone()),
        ("POST", "/tracks/names".into(), names(true)),
        ("POST", "/tracks/names".into(), names(false)),
        ("POST", "/tracks/move".into(), into),
        ("POST", "/folders/rename".into(), json!({ "from": "Songs", "to": "Mine" })),
        ("POST", "/folders/delete".into(), json!({ "path": "Songs", "tracks": true })),
        ("POST", "/folders".into(), json!({ "path": "Songs/New" })),
        ("POST", "/uploads".into(), put),
        ("POST", format!("/stations/{pool}/queue"), json!({ "track": track })),
    ] {
        assert_eq!(status(&guest, method, &path, body), 404, "{method} {path}");
    }
    // An undo answers for each track.
    let answer = s.api(&guest, "POST", "/tracks/names/undo", undo).ok();
    assert_eq!(answer[0]["problem"], "not found");
    assert_eq!(count(&guest, ""), 0);
    assert_eq!(count(&admin, &format!("?station={pool}")), 0);
    let folders = |client: &Client| s.api(client, "GET", "/folders", Value::Null).ok();
    assert_eq!(folders(&guest).as_array().unwrap().len(), 1, "only the main folder");
    assert_eq!(folders(&admin)[1]["stations"], json!([lobby]));

    // The playlists of a station only use its folders.
    let lists = format!("/stations/{pool}/playlists");
    let own = s.api(&admin, "POST", &lists, json!({ "name": "Own" })).ok()["id"].clone();
    let add = |body: &Value| status(&admin, "POST", &format!("{lists}/{own}/tracks"), body.clone());
    assert_eq!(add(&ids), 422);
    let body = json!({ "folders": ["Songs"] });
    assert_eq!(status(&admin, "PUT", &format!("{lists}/{own}/folders"), body), 422);
    assert_eq!(
        status(&admin, "POST", &format!("/stations/{pool}/queue"), json!({ "track": track })),
        422
    );

    // A folder that somebody creates at the top belongs to their stations.
    assert_eq!(status(&guest, "POST", "/folders", json!({ "path": "Pool/A" })), 204);
    assert_eq!(folders(&guest)[1]["stations"], json!([pool]));

    // The playlist of another station can be shared, but not by somebody who does not see it.
    let source = s.api(&admin, "GET", &format!("/stations/{lobby}/playlists"), Value::Null).ok()[0]
        ["id"]
        .clone();
    let link = json!({ "name": "Shared", "source": source });
    assert_eq!(status(&guest, "POST", &lists, link.clone()), 404);
    let linked = s.api(&admin, "POST", &lists, link).ok();
    assert_eq!((&linked["tracks"], &linked["source"]["station"]), (&json!(6), &json!(lobby)));
    s.wait("audio", || s.status(&admin, pool)["state"] == "playing");
    let linked = &linked["id"];
    assert_eq!(count(&guest, &format!("?playlist={linked}")), 6);
    assert_eq!(status(&guest, "GET", &format!("/tracks?playlist={source}"), Value::Null), 404);
    assert_eq!(status(&guest, "GET", &format!("/tracks/{track}"), Value::Null), 200);
    assert_eq!(status(&guest, "POST", "/tracks/trash", ids.clone()), 404, "listening only");
    let path = format!("{lists}/{linked}/tracks/remove");
    assert_eq!(status(&guest, "POST", &path, ids), 409);
    let gone = format!("/stations/{lobby}/playlists/{source}/tracks/remove");
    s.api(&admin, "POST", &gone, json!({ "tracks": [] })).ok();

    // Lifting the limit lets the station keep a copy.
    assert_eq!(limit(&admin, Value::Null), 204);
    let path = format!("{lists}/{linked}/unlink");
    let copy = s.api(&guest, "POST", &path, Value::Null).ok();
    assert_eq!((&copy["source"], &copy["tracks"]), (&Value::Null, &json!(6)));
    s.shut_down();
}

#[test]
fn tempo_and_key_are_corrected_and_filtered() {
    let s = Server::new();
    let admin = s.admin();
    s.wait("analysis", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });
    let list = |query: &str| s.api(&admin, "GET", &format!("/tracks?{query}"), Value::Null);
    let track = list("search=artist+3").ok()["tracks"][0]["id"].as_i64().unwrap();
    let put = |body: Value| s.api(&admin, "PUT", &format!("/tracks/{track}/rhythm"), body);

    let saved = put(json!({ "bpm": 123.456, "key": "8a" })).ok();
    assert_eq!((&saved["tempo"]["value"], &saved["key"]["value"]), (&json!(123.46), &json!("8A")));
    assert_eq!(
        (&saved["tempo"]["source"], &saved["key"]["doubtful"]),
        (&json!("manual"), &json!(false))
    );
    for wrong in [json!({ "bpm": 10 }), json!({ "bpm": 301 }), json!({ "key": "13A" })] {
        assert_eq!(put(wrong).status, 422);
    }
    let unknown = s.api(&admin, "PUT", "/tracks/999999/rhythm", json!({ "bpm": 100 }));
    assert_eq!(unknown.status, 404);
    assert_eq!(list("bpm_min=120&bpm_max=126&key=9A&compatible=true").ok()["total"], 1);
    assert_eq!(list("key=9A").ok()["total"], 0);
    assert_eq!(list("bpm_max=100").ok()["total"], 0);
    assert_eq!(list("sort=tempo&descending=true").ok()["tracks"][0]["id"], track);
    assert_eq!((list("key=H").status, list("bpm_min=130&bpm_max=120").status), (422, 422));

    for wrong in ["bpm_min=NaN", "bpm_max=NaN", "bpm_min=inf", "bpm_max=-inf", "bpm_max=1e999"] {
        let answer = list(wrong);
        assert_eq!(answer.status, 422, "{wrong}");
        let body: Value = serde_json::from_slice(&answer.body).unwrap();
        assert_eq!(body["message"], "the tempo must be between 20 and 300", "{wrong}");
    }

    // A misspelled field must not clear the corrections.
    assert_eq!(put(json!({ "bmp": 124 })).status, 422);
    assert_eq!(list("key=8A&bpm_min=123&bpm_max=124").ok()["total"], 1);
    // With one field only, the other one becomes automatic again.
    let one = put(json!({ "bpm": 124 })).ok();
    assert_eq!((&one["tempo"]["value"], &one["key"]["source"]), (&json!(124.0), &Value::Null));

    let back = put(json!({ "bpm": null, "key": null })).ok();
    assert_eq!((&back["tempo"]["value"], &back["key"]["source"]), (&Value::Null, &Value::Null));

    let user = json!({ "name": "Eva", "password": PASSWORD, "role": "operator" });
    s.api(&admin, "POST", "/users", user).ok();
    let login = json!({ "name": "Eva", "password": PASSWORD });
    let eva = s.session(&s.api(&Client::default(), "POST", "/login", login));
    let path = format!("/tracks/{track}/rhythm");
    assert_eq!(s.api(&eva, "PUT", &path, json!({ "bpm": 100 })).status, 403);
}

/// Forty seconds of a drum at 120 beats per minute.
fn drum(path: PathBuf) {
    tone(path.clone(), 220.0, 40.0);
    let mut wav = std::fs::read(&path).unwrap();
    for (i, frame) in wav[44..].chunks_exact_mut(4).enumerate() {
        let t = (i as f32 / 48_000.0) % 0.5;
        let x = (-30.0 * t).exp() * (t * 60.0 * std::f32::consts::TAU).sin();
        let s = ((x * 28_000.0) as i16).to_le_bytes();
        frame.copy_from_slice(&[s[0], s[1], s[0], s[1]]);
    }
    std::fs::write(&path, wav).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(60);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
}

#[test]
fn the_panel_hears_how_far_the_analysis_is() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let progress = |c: &Client| s.api(c, "GET", "/library/analysis", Value::Null).ok();
    s.wait("the end of the analysis", || progress(&admin)["done"] == 0);
    let idle = progress(&admin);
    assert_eq!((&idle["pending"], &idle["rhythm_pending"]), (&json!(0), &json!(0)), "{idle}");
    assert_eq!(idle["current"], json!([]));

    let events = |c: &Client| {
        let mut request =
            format!("ws://{}/api/v1/events", s.address).into_client_request().unwrap();
        for (name, value) in &c.headers {
            let name: tokio_tungstenite::tungstenite::http::HeaderName = name.parse().unwrap();
            request.headers_mut().insert(name, value.parse().unwrap());
        }
        s.runtime.block_on(tokio_tungstenite::connect_async(request)).unwrap().0
    };
    let limited =
        json!({ "name": "one", "password": PASSWORD, "role": "manager", "stations": [id] });
    s.api(&admin, "POST", "/users", limited).ok();
    let login = json!({ "name": "one", "password": PASSWORD });
    let limited = s.session(&s.api(&Client::default(), "POST", "/login", login));
    let mut sockets = [events(&admin), events(&limited)];
    let tracks = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"].clone();
    let ids: Vec<&Value> = tracks.as_array().unwrap().iter().map(|t| &t["id"]).collect();
    s.api(&admin, "POST", "/tracks/analyze", json!({ "tracks": ids })).ok();

    for (i, socket) in sockets.iter_mut().enumerate() {
        // The last one says that all songs are ready.
        let done = s.runtime.block_on(async {
            let wait = Duration::from_secs(30);
            loop {
                let message = tokio::time::timeout(wait, socket.next()).await.unwrap().unwrap();
                let Ok(text) = message.unwrap().into_text() else { continue };
                let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                if event["type"] != "analysis" {
                    continue;
                }
                let p = &event["progress"];
                assert!(i == 0 || p["current"] == json!([]), "names for a limited user: {p}");
                if p["pending"] == 0 && p["rhythm_pending"] == 0 && p["current"] == json!([]) {
                    return p["done"].as_i64().unwrap();
                }
            }
        });
        assert_eq!(done, 6);
    }
    s.wait("a new count", || progress(&admin)["done"] == 0);
}

#[test]
fn an_existing_library_gets_tempo_and_key() {
    let dir = tempfile::tempdir().unwrap();
    drum(dir.path().join("media/Drum.wav"));
    tone(dir.path().join("media/Jingle.wav"), 440.0, 5.0);
    let s = Server::open(dir);
    let admin = s.admin();
    let ready = |s: &Server, client: &Client| {
        s.wait("tempo", || {
            let stats = s.api(client, "GET", "/library", Value::Null).ok();
            stats["tracks"] == 2 && stats["pending"] == 0 && stats["rhythm_pending"] == 0
        })
    };
    ready(&s, &admin);
    let find = |s: &Server, client: &Client| {
        s.api(client, "GET", "/tracks?search=drum", Value::Null).ok()["tracks"][0].clone()
    };
    let new = find(&s, &admin);
    let bpm = new["tempo"]["value"].as_f64().unwrap();
    assert!([60.0, 120.0, 240.0].iter().any(|b| (bpm / b - 1.0).abs() < 0.02), "{bpm}");
    assert_eq!(new["tempo"]["source"], "analysis");
    let cue = json!({ "cue_in": 1.0, "cue_out": null, "mix_at": null });
    s.api(&admin, "PUT", &format!("/tracks/{}/cue", new["id"]), cue).ok();

    // As an older version would have left it
    let dir = s.shut_down();
    let c = rusqlite::Connection::open(dir.path().join("rustycast.db")).unwrap();
    c.execute_batch("UPDATE track SET rhythm = 0, auto_bpm = NULL; DELETE FROM track_rhythm;")
        .unwrap();
    drop(c);
    // Damaged since then, without anybody noticing
    let jingle = dir.path().join("media/Jingle.wav");
    let before = std::fs::metadata(&jingle).unwrap();
    std::fs::write(&jingle, vec![7; before.len() as usize]).unwrap();
    let file = std::fs::File::options().write(true).open(&jingle).unwrap();
    file.set_modified(before.modified().unwrap()).unwrap();
    let s = Server::open(dir);
    let login = json!({ "name": "Boss", "password": PASSWORD });
    let admin = s.session(&s.api(&Client::default(), "POST", "/login", login));
    ready(&s, &admin);
    let old = find(&s, &admin);
    assert_eq!(old["tempo"], new["tempo"]);
    assert_eq!((&old["analysis"], &old["manual"]["cue_in"]), (&json!("done"), &json!(1.0)));
    let jingle =
        s.api(&admin, "GET", "/tracks?search=jingle", Value::Null).ok()["tracks"][0].clone();
    assert_eq!((&jingle["analysis"], &jingle["tempo"]["value"]), (&json!("done"), &Value::Null));
}

#[test]
fn an_existing_library_waits_for_the_media_disk() {
    let dir = tempfile::tempdir().unwrap();
    drum(dir.path().join("media/Drum.wav"));
    let s = Server::open(dir);
    let admin = s.admin();
    let ready = |s: &Server, client: &Client, tracks: u64| {
        s.wait("tempo", || {
            let stats = s.api(client, "GET", "/library", Value::Null).ok();
            stats["tracks"] == tracks && stats["pending"] == 0 && stats["rhythm_pending"] == 0
        })
    };
    ready(&s, &admin, 1);

    // As an older version would have left it, and then the disk is not there
    let dir = s.shut_down();
    let c = rusqlite::Connection::open(dir.path().join("rustycast.db")).unwrap();
    c.execute_batch("UPDATE track SET rhythm = 0, auto_bpm = NULL; DELETE FROM track_rhythm;")
        .unwrap();
    drop(c);
    let (media, away) = (dir.path().join("media"), dir.path().join("unmounted"));
    std::fs::rename(&media, &away).unwrap();
    std::fs::create_dir(&media).unwrap();
    let s = Server::open(dir);
    let login = json!({ "name": "Boss", "password": PASSWORD });
    let admin = s.session(&s.api(&Client::default(), "POST", "/login", login));
    std::thread::sleep(Duration::from_secs(1));
    let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
    assert_eq!((&stats["missing"], &stats["rhythm_pending"]), (&json!(0), &json!(1)), "{stats}");

    // It comes back. A new file wakes the analysis, which does not sleep out its minute.
    std::fs::remove_dir(&media).unwrap();
    std::fs::rename(&away, &media).unwrap();
    tone(media.join("New.wav"), 440.0, 5.0);
    s.app.scan.notify();
    ready(&s, &admin, 2);
    let drum = s.api(&admin, "GET", "/tracks?search=drum", Value::Null).ok()["tracks"][0].clone();
    assert_eq!(drum["tempo"]["source"], "analysis");
}

/// Adds an ID3v2.3 chunk that says tempo and key to a WAV file.
fn tag_tempo_and_key(path: PathBuf, bpm: &str, key: &str) {
    let mut frames = Vec::new();
    for (name, text) in [(b"TBPM", bpm), (b"TKEY", key)] {
        frames.extend_from_slice(name);
        // Size, flags and the encoding of the text (Latin-1).
        frames.extend_from_slice(&(1 + text.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0, 0]);
        frames.extend_from_slice(text.as_bytes());
    }
    // The size of the header has seven bits per byte, which is the same below 128.
    assert!(frames.len() < 128);
    let mut id3 = b"ID3\x03\0\0\0\0\0".to_vec();
    id3.push(frames.len() as u8);
    id3.extend_from_slice(&frames);

    let mut wav = std::fs::read(&path).unwrap();
    wav.extend_from_slice(b"id3 ");
    wav.extend_from_slice(&(id3.len() as u32).to_le_bytes());
    wav.extend_from_slice(&id3);
    if id3.len() % 2 == 1 {
        wav.push(0);
    }
    let size = wav.len() as u32 - 8;
    wav[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(&path, wav).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(60);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
}

#[test]
fn a_whole_analysis_reads_the_tags_of_an_older_library() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("media/Tagged.wav");
    tone(path.clone(), 440.0, 5.0);
    tag_tempo_and_key(path, "128", "Am");
    let s = Server::open(dir);
    let admin = s.admin();
    let ready = |s: &Server, client: &Client| {
        s.wait("analysis", || {
            let stats = s.api(client, "GET", "/library", Value::Null).ok();
            stats["tracks"] == 1 && stats["pending"] == 0 && stats["rhythm_pending"] == 0
        })
    };
    ready(&s, &admin);

    // As an older version would have left it, with the analysis still to be done
    let dir = s.shut_down();
    let c = rusqlite::Connection::open(dir.path().join("rustycast.db")).unwrap();
    c.execute_batch(
        "UPDATE track SET rhythm = 0, tag_bpm = NULL, tag_key = NULL, analysis = 'pending';
         DELETE FROM track_rhythm;",
    )
    .unwrap();
    drop(c);
    let s = Server::open(dir);
    let login = json!({ "name": "Boss", "password": PASSWORD });
    let admin = s.session(&s.api(&Client::default(), "POST", "/login", login));
    ready(&s, &admin);
    let track = s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"][0].clone();
    assert_eq!(track["analysis"], "done");
    assert_eq!(
        (&track["tempo"]["value"], &track["tempo"]["source"]),
        (&json!(128.0), &json!("tag"))
    );
    assert_eq!((&track["key"]["value"], &track["key"]["source"]), (&json!("8A"), &json!("tag")));
}

#[test]
fn changes_on_disk_are_noticed_and_a_missing_disk_harms_nothing() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let media = s.dir.path().join("media");
    let stats = || s.api(&admin, "GET", "/library", Value::Null).ok();
    let tracks = || s.api(&admin, "GET", "/tracks", Value::Null).ok()["tracks"].clone();
    let before = tracks()[0].clone();

    // Renamed outside of the panel: still the same track.
    let old = media.join(before["path"].as_str().unwrap());
    std::fs::rename(old, media.join("renamed.wav")).unwrap();
    let after = || s.api(&admin, "GET", &format!("/tracks/{}", before["id"]), Value::Null).ok();
    s.wait("rename", || after()["path"] == "renamed.wav");
    assert_eq!((&stats()["tracks"], &stats()["missing"]), (&json!(6), &json!(0)));

    // The disk disappears and comes back.
    std::fs::rename(&media, s.dir.path().join("unmounted")).unwrap();
    std::fs::create_dir(&media).unwrap();
    s.app.scan.notify();
    s.wait("alert", || {
        let alerts = s.api(&admin, "GET", "/alerts", Value::Null).ok();
        alerts.as_array().unwrap().iter().any(|a| a["kind"] == "media_unavailable")
    });
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        (&stats()["tracks"], &stats()["missing"]),
        (&json!(6), &json!(0)),
        "nothing is forgotten"
    );
    std::fs::remove_dir(&media).unwrap();
    std::fs::rename(s.dir.path().join("unmounted"), &media).unwrap();
    s.app.scan.notify();
    s.wait("playing again", || s.status(&admin, id)["state"] == "playing");

    // A deleted file is marked, and recovers when it returns.
    std::fs::rename(media.join("renamed.wav"), s.dir.path().join("away.wav")).unwrap();
    s.wait("missing", || stats()["missing"] == 1);
    std::fs::rename(s.dir.path().join("away.wav"), media.join("renamed.wav")).unwrap();
    s.wait("return", || stats()["missing"] == 0);
    s.shut_down();
}

#[test]
fn the_public_page_can_be_designed() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let guest = Client::default();
    let path = format!("/stations/{id}/page");
    let policy = |query: &str| {
        let page = s.call(&guest, "GET", &format!("/p/lobby{query}"), "");
        page.header("content-security-policy").to_owned()
    };

    let mut design = s.api(&admin, "GET", &path, Value::Null).ok()["design"].clone();
    assert_eq!(design["blocks"][0], "header");
    assert_eq!(s.api(&guest, "GET", &path, Value::Null).status, 401);
    let public = || s.api(&guest, "GET", "/public/lobby/page", Value::Null).ok();
    assert_eq!((&public()["design"], &public()["script"]), (&design, &Value::Null));
    if !policy("").is_empty() {
        assert!(!policy("").contains("https:"));
    }

    // What makes no sense or is dangerous is refused.
    for (field, value) in [
        ("accent", json!("red")),
        ("background", json!({ "type": "color", "color": "" })),
        ("background", json!({ "type": "image", "dim": 101, "blur": 0 })),
        ("blocks", json!(["cover", "cover"])),
        ("links", json!([{ "label": "Click", "url": "javascript:alert(1)" }])),
        ("links", json!([{ "label": " ", "url": "https://example.com" }])),
        ("colour", json!("#ffffff")),
    ] {
        let mut wrong = design.clone();
        wrong[field] = value;
        assert_eq!(s.api(&admin, "PUT", &path, wrong).status, 422, "{field}");
    }

    design["background"] =
        json!({ "type": "gradient", "from": "#101020", "to": "#304060", "angle": 90 });
    design["blocks"] = json!(["cover", "player", "links"]);
    design["links"] = json!([{ "label": "Website", "url": "https://example.com" }]);
    design["css"] = json!(".rc-page { color: gold }");
    design["js"] = json!("console.log('hello')");
    s.api(&admin, "PUT", &path, design.clone()).ok();
    let page = public();
    assert_eq!(page["design"]["blocks"], design["blocks"]);
    assert_eq!((&page["design"]["css"], &page["design"]["js"]), (&design["css"], &json!("")));
    let script = s.call(&guest, "GET", page["script"].as_str().unwrap(), "");
    assert!(script.header("content-type").starts_with("text/javascript"));
    assert_eq!(script.body, b"console.log('hello')");
    if !policy("").is_empty() {
        assert!(policy("").contains("script-src 'self' https:"));
        assert!(!policy("?preview").contains("script-src"), "never runs in the editor");
    }

    // A manager may do everything but change the JavaScript.
    let key = s
        .api(
            &admin,
            "POST",
            "/api-keys",
            json!({ "name": "m", "role": "manager", "stations": [id] }),
        )
        .ok();
    let manager = Client::default()
        .with("authorization", &format!("Bearer {}", key["key"].as_str().unwrap()));
    design["text"] = json!("Welcome");
    s.api(&manager, "PUT", &path, design.clone()).ok();
    design["js"] = json!("steal()");
    assert_eq!(s.api(&manager, "PUT", &path, design).code(), (403, "forbidden".into()));

    // Pictures are converted, and their address changes.
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1000, 500, image::Rgba([255, 0, 0, 0]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let send =
        |kind: &str| s.call(&manager, "PUT", &format!("/api/v1{path}/{kind}"), png.get_ref()).ok();
    let first = send("logo")["logo"].clone();
    assert_ne!(first, send("logo")["logo"]);
    send("background");
    let page = public();
    for (kind, mime, width) in [("logo", "image/png", 800), ("background", "image/jpeg", 1000)] {
        let picture = s.call(&guest, "GET", page[kind].as_str().unwrap(), "");
        assert_eq!(picture.header("content-type"), mime);
        assert_eq!(image::load_from_memory(&picture.body).unwrap().width(), width);
    }
    s.api(&manager, "DELETE", &format!("{path}/logo"), Value::Null).ok();
    assert_eq!(public()["logo"], Value::Null);
    let broken = s.call(&manager, "PUT", &format!("/api/v1{path}/logo"), b"<svg onload=alert(1)>");
    assert_eq!(broken.status, 422);

    let mut station = s.api(&admin, "GET", &format!("/stations/{id}/settings"), Value::Null).ok();
    station["settings"]["public_page"] = json!(false);
    s.api(&admin, "PUT", &format!("/stations/{id}/settings"), station).ok();
    for path in ["page", "page/background", "script.js"] {
        assert_eq!(s.call(&guest, "GET", &format!("/api/v1/public/lobby/{path}"), "").status, 404);
    }
}

#[test]
fn guests_request_songs_within_limits() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    let guest = Client::default();
    let post = |c: &Client, track: &Value| {
        s.api(c, "POST", "/public/lobby/requests", json!({ "track": track }))
    };
    assert_eq!(
        s.api(&guest, "GET", "/public/lobby/tracks", Value::Null).status,
        404,
        "off by default"
    );

    let mut station = s.api(&admin, "GET", &format!("/stations/{id}/settings"), Value::Null).ok();
    station["settings"]["requests"] = json!({ "enabled": true, "moderated": true, "per_device_hour": 2, "per_ip_hour": 3, "songs_between": 0 });
    s.api(&admin, "PUT", &format!("/stations/{id}/settings"), station.clone()).ok();
    let page = s.api(&guest, "GET", "/public/lobby", Value::Null).ok();
    assert_eq!((&page["requests"], &page["requests_open"]), (&json!(true), &json!(true)));
    let playing = page["now"]["id"].clone();
    let list = s.api(&guest, "GET", "/public/lobby/tracks?search=song", Value::Null).ok();
    let free: Vec<Value> = list["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].clone())
        .filter(|t| *t != playing)
        .collect();
    assert_eq!(free.len(), 5);

    assert_eq!(post(&guest, &free[0]).code(), (409, "cookies_needed".into()));
    let device = || {
        let answer = s.api(&guest, "GET", "/public/lobby/requests", Value::Null);
        Client::default().with("cookie", answer.header("set-cookie").split(';').next().unwrap())
    };
    let (one, two) = (device(), device());
    assert_eq!(post(&one, &playing).code().1, "track_played");
    assert_eq!(post(&one, &free[0]).ok()["status"], "pending");
    assert_eq!(post(&two, &free[0]).code().1, "already_waiting");
    assert_eq!(post(&one, &free[1]).status, 201);
    assert_eq!(post(&one, &free[2]).code().1, "limit_reached", "per device");
    assert_eq!(post(&two, &free[2]).status, 201);
    assert_eq!(post(&two, &free[3]).code().1, "limit_reached", "per address");
    assert_eq!(post(&two, &json!(99_999)).status, 404);

    // Nothing plays before somebody approves it.
    let open =
        s.api(&admin, "GET", &format!("/stations/{id}/requests?open=true"), Value::Null).ok();
    assert_eq!(open.as_array().unwrap().len(), 3);
    let request =
        open.as_array().unwrap().iter().find(|r| r["track"] == free[0]).unwrap()["id"].clone();
    let decide = |id_: &Value, what: &str| {
        s.api(&admin, "POST", &format!("/stations/{id}/requests/{id_}/{what}"), Value::Null)
    };
    decide(&request, "approve").ok();
    s.wait("approved request in the queue", || {
        let queue = s.api(&admin, "GET", &format!("/stations/{id}/queue"), Value::Null).ok();
        queue[0]["track"] == free[0] && queue[0]["source"]["type"] == "request"
    });
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    s.wait("the request", || s.status(&admin, id)["now"]["track"] == free[0]);
    let mine = s.api(&one, "GET", "/public/lobby/requests", Value::Null).ok();
    let mine = mine.as_array().unwrap().iter().find(|r| r["id"] == request).unwrap();
    assert_eq!(mine["status"], "playing");
    assert_eq!(decide(&request, "reject").status, 409, "too late");

    // Without a public page, there is nothing to see.
    station["settings"]["public_page"] = json!(false);
    s.api(&admin, "PUT", &format!("/stations/{id}/settings"), station).ok();
    assert_eq!(s.api(&guest, "GET", "/public/lobby", Value::Null).status, 404);
    s.shut_down();
}

#[test]
fn webhooks_are_signed_and_backups_can_be_restored() {
    let s = Server::new();
    let admin = s.admin();
    let id = s.station(&admin);
    // Receives one request per connection.
    let receiver = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hook", receiver.local_addr().unwrap());
    let (sender, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in receiver.incoming() {
            let mut stream = stream.unwrap();
            let mut data = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let n = stream.read(&mut buffer).unwrap_or(0);
                data.extend_from_slice(&buffer[..n]);
                let text = String::from_utf8_lossy(&data).into_owned();
                let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    let length = head.lines().find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")
                            .map(|v| v.parse::<usize>().unwrap())
                    });
                    body.len() >= length.unwrap_or(0)
                });
                if n == 0 || complete {
                    let _ = sender.send(text);
                    break;
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        }
    });
    let bad = json!({ "name": "x", "url": "file:///etc/passwd", "events": ["alert"] });
    assert_eq!(s.api(&admin, "POST", "/webhooks", bad).status, 422);
    let hook = json!({ "name": "HA", "url": url, "events": ["track_changed"] });
    let hook = s.api(&admin, "POST", "/webhooks", hook).ok();
    s.api(&admin, "POST", &format!("/stations/{id}/skip"), Value::Null).ok();
    let request = received.recv_timeout(Duration::from_secs(10)).unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        (&body["event"], &body["station"]["slug"]),
        (&json!("track_changed"), &json!("lobby"))
    );
    assert!(head.to_lowercase().contains("x-rustycast-signature: sha256="));
    s.wait("result", || {
        let list = s.api(&admin, "GET", "/webhooks", Value::Null).ok();
        list[0]["last_status"].as_str().is_some_and(|t| t.starts_with("204"))
    });
    let test = s.api(&admin, "POST", &format!("/webhooks/{}/test", hook["id"]), Value::Null).ok();
    assert_eq!(test["ok"], true);

    // History as a table
    let csv = s.call(&admin, "GET", &format!("/api/v1/stations/{id}/history.csv"), "");
    let text = String::from_utf8(csv.body).unwrap();
    assert!(text.lines().count() >= 3 && text.contains(",Artist "), "{text}");

    let info = s.api(&admin, "POST", "/backups", Value::Null).ok();
    let name = info["name"].as_str().unwrap().to_owned();
    let files = std::fs::read_dir(s.app.config.backup_dir()).unwrap();
    assert_eq!(files.count(), 1, "nothing is left beside the backup");
    assert_eq!(s.call(&admin, "GET", "/api/v1/backups/..%2Frustycast.db", "").status, 404);
    let copy = s.call(&admin, "GET", &format!("/api/v1/backups/{name}"), "");
    assert!(copy.body.starts_with(b"SQLite format 3"));
    s.api(&admin, "DELETE", &format!("/stations/{id}"), Value::Null).ok();
    assert_eq!(s.call(&Client::default(), "GET", "/listen/lobby/mp3", "").status, 404);
    let config = s.app.config.clone();
    let dir = s.shut_down();

    backup::restore(&config, &config.backup_dir().join(name)).unwrap();
    assert_eq!(Store::open(config.database()).unwrap().stations().unwrap().len(), 1);
    let s = Server::open(dir);
    s.wait("restored station", || {
        s.call(&Client::default(), "GET", "/api/v1/public/lobby", "").status == 200
            && s.call(&Client::default(), "GET", "/api/v1/public/lobby", "").json()["state"]
                == "playing"
    });
    s.shut_down();
}

const MODULE: &str = "/modules/downloader";
const COOKIES: &str = ".youtube.com\tTRUE\t/\tTRUE\t4000000000\tLOGIN_INFO\ttop-secret\n";

/// A server that reads releases from a fake.
fn with_releases() -> (Server, Fake) {
    let fake = Fake::start("127.0.0.1:0");
    let origin = fake.url();
    let dir = tempfile::tempdir().unwrap();
    (Server::open_with(dir, |c| c.releases = origin), fake)
}

impl Server {
    fn module(&self, client: &Client) -> Value {
        self.api(client, "GET", MODULE, Value::Null).ok()
    }

    /// Waits until no job runs.
    fn module_idle(&self, client: &Client, what: &str) -> Value {
        self.wait(what, || self.module(client)["busy"] == false);
        self.module(client)
    }

    fn put_cookies(&self, client: &Client, body: impl AsRef<[u8]>) -> Answer {
        self.call(client, "PUT", &format!("/api/v1{MODULE}/cookies"), body)
    }
}

fn yt_dlp(status: &Value) -> Value {
    status["tools"].as_array().unwrap().iter().find(|t| t["tool"] == "yt_dlp").unwrap().clone()
}

#[test]
fn the_download_module_is_installed_updated_and_removed() {
    let (s, fake) = with_releases();
    let admin = s.admin();
    const M: &str = MODULE;
    let get = || s.module(&admin);
    let idle = |what: &str| s.module_idle(&admin, what);
    let yt = yt_dlp;
    let post = |path: &str| s.api(&admin, "POST", &format!("{M}{path}"), Value::Null);

    // Nothing happens without the module.
    assert_eq!(get()["state"], "not_installed");
    for path in ["/check", "/test", "/cookies/test", "/tools/yt_dlp/update"] {
        assert_eq!(post(path).code(), (409, "module_not_installed".into()), "{path}");
    }
    let cookies = COOKIES;
    let put = |text: &str| s.put_cookies(&admin, text);
    assert_eq!(put(cookies).code(), (409, "module_not_installed".into()));
    assert_eq!(fake.requests(), 0);
    assert!(!s.dir.path().join("modules").exists());

    // Only administrators.
    let manager =
        json!({ "name": "Mia", "password": PASSWORD, "role": "manager", "stations": null });
    s.api(&admin, "POST", "/users", manager).ok();
    let login = json!({ "name": "Mia", "password": PASSWORD });
    let mia = s.session(&s.api(&Client::default(), "POST", "/login", login));
    for (method, path) in [("GET", ""), ("POST", ""), ("DELETE", ""), ("DELETE", "/cookies")] {
        assert_eq!(
            s.api(&mia, method, &format!("{M}{path}"), Value::Null).status,
            403,
            "{method} {path}"
        );
    }

    // A damaged download leaves nothing behind.
    fake.set(|b| b.corrupt = true);
    assert_eq!(post("").status, 202);
    let status = idle("the failed installation");
    assert_eq!(
        (&status["state"], &status["problem"]["code"]),
        (&json!("not_installed"), &json!("checksum"))
    );
    assert!(!s.dir.path().join("modules/downloader/tools").exists());

    // YouTube is no reason to refuse the installation.
    fake.set(|b| (b.corrupt, b.youtube) = (false, false));
    post("").ok();
    let status = idle("the installation");
    assert_eq!((&status["state"], &status["problem"]), (&json!("ready"), &Value::Null));
    assert!(status["youtube"].as_str().unwrap().contains("page changed"));

    // An update that YouTube refuses waits for a decision.
    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    post("/check").ok();
    assert_eq!(yt(&idle("the check"))["update"]["name"], "2026.12.20");
    post("/tools/yt_dlp/update").ok();
    let status = idle("the refused update");
    assert_eq!(yt(&status)["active"]["name"], "2026.12.12");
    assert_eq!(yt(&status)["waiting"]["name"], "2026.12.20");
    let status = post("/tools/yt_dlp/activate").ok();
    assert_eq!(yt(&status)["active"]["name"], "2026.12.20");
    let status = post("/tools/yt_dlp/rollback").ok();
    assert_eq!(yt(&status)["active"]["name"], "2026.12.12");
    assert_eq!(post("/tools/quickjs/rollback").status, 404);

    // A version that does not even start is never offered.
    fake.set(|b| (b.yt_dlp, b.starts) = ("2026.12.21".into(), false));
    post("/tools/yt_dlp/update").ok();
    let status = idle("the broken update");
    assert_eq!(
        (&status["problem"]["code"], &yt(&status)["waiting"]),
        (&json!("test"), &Value::Null)
    );

    // Cookies stay on the server.
    assert_eq!(put("not a cookie file").code(), (422, "cookies_format".into()));
    let answer = put(cookies);
    assert!(!String::from_utf8_lossy(&answer.body).contains("top-secret"));
    assert_eq!(answer.ok()["cookies"]["sites"][0]["logged_in"], true);
    assert!(!get().to_string().contains("top-secret"));
    post("/cookies/test").ok();
    let status = idle("the test of the cookies");
    assert_eq!(status["cookies"]["youtube"], "accepted");
    assert!(!status.to_string().contains("top-secret"));
    let log = s.api(&admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(log.contains("cookies.set") && !log.contains("top-secret"));

    // Restoring a backup on another computer brings no tools.
    std::fs::remove_dir_all(s.dir.path().join("modules/downloader/tools/yt_dlp")).unwrap();
    assert_eq!(get()["state"], "broken");
    fake.set(|b| (b.starts, b.youtube) = (true, true));
    post("").ok();
    assert_eq!(idle("the repair")["state"], "ready");

    s.api(&admin, "DELETE", M, Value::Null).ok();
    assert_eq!(idle("the removal")["state"], "not_installed");
    assert!(!s.dir.path().join("modules/downloader").exists());
    let log = s.api(&admin, "GET", "/audit", Value::Null).ok();
    let detail = |action: &str| {
        let entry = log.as_array().unwrap().iter().find(|e| e["action"] == action);
        entry.map(|e| e["detail"].as_str().unwrap())
    };
    assert_eq!(detail("module.activate"), Some("yt_dlp"));
    assert_eq!(detail("module.uninstall"), Some(""));
    s.shut_down();
}

#[test]
fn the_download_module_is_for_administrators() {
    let (s, fake) = with_releases();
    let admin = s.admin();
    let nobody = Client::default();
    let manager =
        json!({ "name": "Mia", "password": PASSWORD, "role": "manager", "stations": null });
    s.api(&admin, "POST", "/users", manager).ok();
    let login = json!({ "name": "Mia", "password": PASSWORD });
    let mia = s.session(&s.api(&nobody, "POST", "/login", login));
    for (method, path, body) in [
        ("GET", "", Value::Null),
        ("POST", "", Value::Null),
        ("DELETE", "", Value::Null),
        ("PATCH", "", json!({ "channel": "nightly" })),
        ("POST", "/check", Value::Null),
        ("POST", "/test", Value::Null),
        ("POST", "/tools/yt_dlp/update", Value::Null),
        ("POST", "/tools/yt_dlp/activate", Value::Null),
        ("POST", "/tools/yt_dlp/rollback", Value::Null),
        ("PUT", "/cookies", Value::Null),
        ("DELETE", "/cookies", Value::Null),
        ("POST", "/cookies/test", Value::Null),
    ] {
        let path = format!("{MODULE}{path}");
        assert_eq!(s.api(&mia, method, &path, body.clone()).status, 403, "{method} {path}");
        assert_eq!(s.api(&nobody, method, &path, body).status, 401, "{method} {path}");
    }
    assert_eq!(fake.requests(), 0);
    let log = s.api(&admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(!log.contains("module.") && !log.contains("cookies."));
    s.shut_down();
}

#[test]
fn the_download_module_refuses_what_it_cannot_do() {
    let (s, fake) = with_releases();
    let admin = s.admin();
    let call = |method: &str, path: &str, body: Value| {
        s.api(&admin, method, &format!("{MODULE}{path}"), body)
    };
    let post = |path: &str| call("POST", path, Value::Null);
    let nightly = || call("PATCH", "", json!({ "channel": "nightly" }));
    let log = || s.api(&admin, "GET", "/audit", Value::Null).ok();

    let missing = (409, "module_not_installed".to_owned());
    assert_eq!(nightly().code(), missing);
    assert_eq!(call("DELETE", "", Value::Null).code(), missing);
    for path in ["/tools/yt_dlp/activate", "/tools/yt_dlp/rollback"] {
        assert_eq!(post(path).code(), missing, "{path}");
    }
    assert_eq!(call("DELETE", "/cookies", Value::Null).code(), missing);
    // What was refused is not recorded.
    let refused = log().to_string();
    assert!(!refused.contains("module.") && !refused.contains("cookies."));

    for path in ["/tools/yt-dlp/update", "/tools/curl/activate", "/tools/YtDlp/rollback"] {
        assert_eq!(post(path).code(), (400, "invalid".into()), "{path}");
    }
    assert_eq!(call("PATCH", "", json!({ "channel": "beta" })).code(), (422, "invalid".into()));

    assert_eq!(post("").status, 202);
    assert_eq!(s.module_idle(&admin, "the installation")["state"], "ready");

    // Nothing from a file that is refused comes back.
    let refused = |body: &[u8], code: &str| {
        let answer = s.put_cookies(&admin, body);
        assert!(!String::from_utf8_lossy(&answer.body).contains("top-secret"), "{code}");
        assert_eq!(answer.code(), (422, code.to_owned()));
    };
    refused(b"top-secret", "cookies_format");
    refused(&[COOKIES.as_bytes(), &[0xff]].concat(), "cookies_format");
    refused(b".google.com\tTRUE\t/\tTRUE\t0\tSID\ttop-secret\n", "cookies_empty");
    // One byte too many, and one byte more than a request may have at all.
    for size in [(1 << 20) + 1, (2 << 20) + 1] {
        let mut body = COOKIES.repeat(size / COOKIES.len() + 1).into_bytes();
        body.truncate(size);
        refused(&body, "cookies_too_large");
    }
    // The size says more than that it is no text.
    refused(&vec![0xff; (1 << 20) + 1], "cookies_too_large");
    assert!(!log().to_string().contains("cookies."));

    s.put_cookies(&admin, COOKIES).ok();
    let answer = call("DELETE", "/cookies", Value::Null);
    assert!(!String::from_utf8_lossy(&answer.body).contains("top-secret"));
    assert_eq!(answer.ok()["cookies"]["sites"], json!([]));
    assert_eq!(nightly().ok()["channel"], "nightly");
    call("PATCH", "", json!({ "channel": "stable" })).ok();

    // While something is being done, nothing else can be.
    fake.set(|b| {
        b.yt_dlp = "2026.12.20".into();
        // yt-dlp waits during its test of YouTube.
        b.warning = Some("'; while [ ! -e go ]; do sleep 0.1; done; echo '".into());
    });
    assert_eq!(post("/tools/yt_dlp/update").status, 202);
    let busy = (409, "module_busy".to_owned());
    for path in ["", "/check", "/test", "/cookies/test", "/tools/yt_dlp/update"] {
        assert_eq!(post(path).code(), busy, "{path}");
    }
    for path in ["/tools/yt_dlp/activate", "/tools/yt_dlp/rollback"] {
        assert_eq!(post(path).code(), busy, "{path}");
    }
    assert_eq!(nightly().code(), busy);
    assert_eq!(call("DELETE", "", Value::Null).code(), busy);
    assert_eq!(s.put_cookies(&admin, COOKIES).code(), busy);
    assert_eq!(call("DELETE", "/cookies", Value::Null).code(), busy);
    std::fs::write(s.dir.path().join("modules/downloader/tools/home/go"), "").unwrap();
    s.module_idle(&admin, "the update");
    post("/tools/yt_dlp/rollback").ok();
    // Like looking for new versions, this changes nothing and is not recorded.
    assert_eq!(post("/test").status, 202);
    assert_eq!(s.module_idle(&admin, "the test of YouTube")["youtube"], Value::Null);

    // Who did what, newest first.
    let entries = log();
    let entries: Vec<(&str, &str)> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["action"].as_str().unwrap(), e["detail"].as_str().unwrap()))
        .filter(|(action, _)| action.starts_with("module.") || action.starts_with("cookies."))
        .collect();
    assert_eq!(
        entries,
        [
            ("module.rollback", "yt_dlp"),
            ("module.update", "yt_dlp"),
            ("module.settings", "stable"),
            ("module.settings", "nightly"),
            ("cookies.delete", ""),
            ("cookies.set", ""),
            ("module.install", ""),
        ]
    );
    s.shut_down();
}

#[test]
fn the_undo_of_many_long_names_is_not_too_large() {
    let s = Server::new();
    let admin = s.admin();
    // Tracks that do not exist, each with its own problem, so no files are needed.
    let folder = "x".repeat(200);
    let names: Vec<Value> = (0..10_000)
        .map(|i| {
            let (from, to) = (format!("{folder}/{i}.wav"), format!("{folder}/new {i}.wav"));
            json!({ "track": 1000 + i, "from": from, "to": to })
        })
        .collect();
    let body = json!({ "names": names });
    assert!(body.to_string().len() > 4 << 20);
    let answer = s.api(&admin, "POST", "/tracks/names/undo", body).ok();
    let answer = answer.as_array().unwrap();
    assert_eq!(answer.len(), 10_000);
    assert!(answer.iter().all(|n| n["problem"].is_string()));
    s.shut_down();
}
