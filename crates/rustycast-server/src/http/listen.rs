//! Audio over HTTP: continuous streams, HLS and playlists for old players.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::{BufMut, Bytes, BytesMut};
use rustycast_engine::encode::OggOpusMuxer;
use rustycast_engine::{Format, Packet, Subscription};
use serde::Deserialize;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use super::auth::token_hash;
use super::client::Client;
use super::denied;
use crate::access::Verdict;
use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::live::{ListenerGuard, Live};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/listen/{station}", get(playlist_file))
        .route("/listen/{station}/{output}", get(listen))
        .route("/hls/{station}/live.m3u8", get(hls_master))
        .route("/hls/{station}/{output}/index.m3u8", get(hls_playlist))
        .route("/hls/{station}/{output}/{segment}", get(hls_segment))
}

#[derive(Default, Deserialize)]
pub struct Token {
    #[serde(default)]
    pub token: String,
}

impl Token {
    /// For links from one resource to the next.
    fn query(&self, live: &Live) -> String {
        // Repeats only what has already been checked.
        match live.access().config.token.as_str() {
            "" => String::new(),
            token => format!("?token={token}"),
        }
    }
}

/// Applies the rules of a station to a visitor. The one place through which all of them go.
pub fn admit(app: &App, client: &Client, slug: &str, token: &Token) -> ApiResult<Arc<Live>> {
    let live = app.live_by_slug(slug).ok_or_else(ApiError::not_found)?;
    let access = live.access();
    if access.rules.check(client.ip, &app.geo) != Verdict::Allowed {
        return Err(denied());
    }
    let expected = &access.config.token;
    if !expected.is_empty() && token_hash(expected) != token_hash(&token.token) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_token",
            "this station needs a token",
        ));
    }
    Ok(live)
}

fn off_air() -> Response {
    let body = ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "off_air", "the station is off");
    ([(header::RETRY_AFTER, "10")], body).into_response()
}

fn full() -> Response {
    let body = ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "full",
        "the station has reached its limit of listeners",
    );
    ([(header::RETRY_AFTER, "30")], body).into_response()
}

/// Header values cannot contain everything that a name can.
fn header_text(text: &str) -> HeaderValue {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    HeaderValue::from_bytes(clean.as_bytes()).unwrap_or(HeaderValue::from_static("RustyCast"))
}

async fn listen(
    State(app): State<Arc<App>>,
    client: Client,
    Path((slug, output)): Path<(String, String)>,
    Query(token): Query<Token>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let live = admit(&app, &client, &slug, &token)?;
    let Some(engine) = live.engine() else { return Ok(off_air()) };
    let (hub, format, stream_header) = engine.hub(&output).ok_or_else(ApiError::not_found)?;
    let Ok(guard) = live.join(client.ip, &output, &client.agent) else { return Ok(full()) };
    let subscription = hub.subscribe();
    let icy = matches!(format, Format::Mp3 { .. })
        && headers.get("icy-metadata").is_some_and(|v| v.as_bytes() == b"1");
    let framing = match format {
        Format::Mp3 { .. } if icy => Framing::Icy(Icy::default()),
        Format::Opus { .. } => {
            Framing::Ogg(Box::new(OggOpusMuxer::new(rand::random(), &live.name())))
        }
        _ => Framing::Raw,
    };
    let stream =
        Stream { live: live.clone(), subscription, framing, first: Some(stream_header), guard };
    let body = futures_util::stream::unfold(stream, |mut s| async move {
        s.next().await.map(|data| (Ok::<_, std::convert::Infallible>(data), s))
    });

    let mut response = Response::new(Body::from_stream(body));
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(format.mime()));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-store"));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    // Tells nginx to pass the audio on at once.
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    h.insert("icy-name", header_text(&live.name()));
    h.insert("icy-pub", HeaderValue::from_static("0"));
    if let Format::Mp3 { bitrate } | Format::Opus { bitrate } = format {
        h.insert("icy-br", HeaderValue::from(bitrate));
    }
    if icy {
        h.insert("icy-metaint", HeaderValue::from(Icy::INTERVAL));
    }
    Ok(response)
}

enum Framing {
    Raw,
    Icy(Icy),
    Ogg(Box<OggOpusMuxer>),
}

struct Stream {
    live: Arc<Live>,
    subscription: Subscription,
    framing: Framing,
    first: Option<Bytes>,
    guard: ListenerGuard,
}

impl Stream {
    /// Packets that are sent together, about a tenth of a second.
    const BATCH: usize = 5;

    async fn next(&mut self) -> Option<Bytes> {
        if let Some(header) = self.first.take() {
            let burst = std::mem::take(&mut self.subscription.burst);
            let mut out = BytesMut::from(&header[..]);
            self.frame(&burst, &mut out);
            if !out.is_empty() {
                return Some(out.freeze());
            }
        }
        let mut packets = Vec::with_capacity(Self::BATCH);
        while packets.len() < Self::BATCH {
            let received = tokio::select! {
                biased;
                () = self.guard.cancel.cancelled() => return None,
                received = self.subscription.live.recv() => received,
            };
            match received {
                Ok(packet) => packets.push(packet),
                // Too slow: continue with what is still there.
                Err(RecvError::Lagged(n)) => tracing::debug!("a listener lost {n} packets"),
                Err(RecvError::Closed) if packets.is_empty() => return None,
                Err(RecvError::Closed) => break,
            }
        }
        // Whoever fell behind gets more at once.
        while packets.len() < 100 {
            match self.subscription.live.try_recv() {
                Ok(packet) => packets.push(packet),
                Err(TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        let mut out = BytesMut::new();
        self.frame(&packets, &mut out);
        Some(out.freeze())
    }

    fn frame(&mut self, packets: &[Packet], out: &mut BytesMut) {
        match &mut self.framing {
            Framing::Raw => packets.iter().for_each(|p| out.extend_from_slice(&p.data)),
            Framing::Icy(icy) => {
                let title = self.live.stream_title();
                packets.iter().for_each(|p| icy.write(&p.data, &title, out));
            }
            Framing::Ogg(muxer) => {
                muxer.push(packets);
                out.extend_from_slice(&muxer.take());
            }
        }
    }
}

/// Puts the title into the audio at regular intervals, as Shoutcast invented it.
#[derive(Default)]
struct Icy {
    sent: usize,
    title: Option<String>,
}

impl Icy {
    const INTERVAL: usize = 16_000;

    fn write(&mut self, mut data: &[u8], title: &str, out: &mut BytesMut) {
        while !data.is_empty() {
            let n = data.len().min(Self::INTERVAL - self.sent);
            out.extend_from_slice(&data[..n]);
            data = &data[n..];
            self.sent += n;
            if self.sent == Self::INTERVAL {
                self.sent = 0;
                self.metadata(title, out);
            }
        }
    }

    fn metadata(&mut self, title: &str, out: &mut BytesMut) {
        if self.title.as_deref() == Some(title) {
            // Unchanged.
            out.put_u8(0);
            return;
        }
        self.title = Some(title.to_owned());
        // A quote followed by a semicolon would end the title early.
        let mut text = format!("StreamTitle='{}", title.replace("';", "’;"));
        while text.len() > 255 * 16 - 2 {
            text.pop();
        }
        text.push_str("';");
        let blocks = text.len().div_ceil(16);
        out.put_u8(blocks as u8);
        out.extend_from_slice(text.as_bytes());
        out.put_bytes(0, blocks * 16 - text.len());
    }
}

/// `lobby.m3u` or `lobby.pls`: opens the first output in a player.
async fn playlist_file(
    State(app): State<Arc<App>>,
    client: Client,
    Path(name): Path<String>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let (slug, kind) = name.rsplit_once('.').ok_or_else(ApiError::not_found)?;
    let live = admit(&app, &client, slug, &token)?;
    let station = live.station();
    let output = station.settings.outputs.first().ok_or_else(ApiError::not_found)?;
    let base = match app.active().settings.public_url.as_str() {
        "" => client.origin(),
        url => url.to_owned(),
    };
    let url = format!("{base}/listen/{slug}/{}{}", output.id, token.query(&live));
    let title: String = station.name.chars().filter(|c| !c.is_control()).collect();
    let (mime, text) = match kind {
        "m3u" => {
            ("audio/x-mpegurl; charset=utf-8", format!("#EXTM3U\n#EXTINF:-1,{title}\n{url}\n"))
        }
        "pls" => (
            "audio/x-scpls; charset=utf-8",
            format!(
                "[playlist]\nNumberOfEntries=1\nFile1={url}\nTitle1={title}\nLength1=-1\nVersion=2\n"
            ),
        ),
        _ => return Err(ApiError::not_found()),
    };
    Ok(([(header::CONTENT_TYPE, mime)], text).into_response())
}

const PLAYLIST_TYPE: &str = "application/vnd.apple.mpegurl";

fn hls_response(mime: &'static str, cache: &'static str, body: impl Into<Body>) -> Response {
    let headers = [
        (header::CONTENT_TYPE, mime),
        (header::CACHE_CONTROL, cache),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
    ];
    (headers, body.into()).into_response()
}

async fn hls_master(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let live = admit(&app, &client, &slug, &token)?;
    let Some(engine) = live.engine() else { return Ok(off_air()) };
    let query = token.query(&live);
    let mut text = "#EXTM3U\n#EXT-X-VERSION:3\n".to_owned();
    for output in engine.outputs().filter(|o| engine.hls(&o.id).is_some()) {
        let Format::Mp3 { bitrate } = output.format else { continue };
        text += &format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"mp4a.40.34\"\n{}/index.m3u8{query}\n",
            bitrate * 1010,
            output.id
        );
    }
    if !text.contains("STREAM-INF") {
        return Err(ApiError::not_found());
    }
    Ok(hls_response(PLAYLIST_TYPE, "no-cache", text))
}

async fn hls_playlist(
    State(app): State<Arc<App>>,
    client: Client,
    Path((slug, output)): Path<(String, String)>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let live = admit(&app, &client, &slug, &token)?;
    let Some(engine) = live.engine() else { return Ok(off_air()) };
    let hls = engine.hls(&output).ok_or_else(ApiError::not_found)?;
    if live.touch(client.ip, &client.agent).is_err() {
        return Ok(full());
    }
    match hls.playlist(&token.query(&live)) {
        Some(text) => Ok(hls_response(PLAYLIST_TYPE, "no-cache", text)),
        // The first seconds after the start.
        None => Ok(off_air()),
    }
}

async fn hls_segment(
    State(app): State<Arc<App>>,
    client: Client,
    Path((slug, output, segment)): Path<(String, String, String)>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let live = admit(&app, &client, &slug, &token)?;
    let Some(engine) = live.engine() else { return Ok(off_air()) };
    let hls = engine.hls(&output).ok_or_else(ApiError::not_found)?;
    let number = segment
        .strip_suffix(".mp3")
        .and_then(|n| n.parse().ok())
        .ok_or_else(ApiError::not_found)?;
    let data = hls.segment(number).ok_or_else(ApiError::not_found)?;
    // A shared cache would hand copies to people who are not allowed to listen.
    let cache = if live.access().is_open() { "public, max-age=60" } else { "private, no-store" };
    Ok(hls_response("audio/mpeg", cache, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a player does.
    fn parse(data: &[u8]) -> (Vec<u8>, Vec<String>) {
        let (mut audio, mut titles, mut at) = (Vec::new(), Vec::new(), 0);
        while at < data.len() {
            let end = (at + Icy::INTERVAL).min(data.len());
            audio.extend_from_slice(&data[at..end]);
            at = end;
            if at < data.len() {
                let length = data[at] as usize * 16;
                let text = String::from_utf8(data[at + 1..at + 1 + length].to_vec()).unwrap();
                if length > 0 {
                    titles.push(text.trim_end_matches('\0').to_owned());
                }
                at += 1 + length;
            }
        }
        (audio, titles)
    }

    #[test]
    fn icy_metadata_leaves_the_audio_intact() {
        let audio: Vec<u8> = (0..100_000u32).map(|i| (i * 31 % 251) as u8).collect();
        let (mut icy, mut out) = (Icy::default(), BytesMut::new());
        for (i, chunk) in audio.chunks(577).enumerate() {
            let long = "ñ".repeat(4000);
            icy.write(chunk, if i < 80 { "It's; fine'; really" } else { &long }, &mut out);
        }
        let (decoded, titles) = parse(&out);
        assert_eq!(decoded, audio);
        assert_eq!(titles.len(), 2, "sent only when it changes");
        assert_eq!(titles[0], "StreamTitle='It's; fine’; really';");
        assert!(titles[1].ends_with("ñ';") && titles[1].len() <= 255 * 16);
    }
}
