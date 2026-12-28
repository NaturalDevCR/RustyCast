//! What listeners may see and do: the player page and song requests.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use jiff::Timestamp;
use rustycast_engine::StationState;
use rustycast_scheduler::{Relaxed, is_active};
use rustycast_store::{
    PageDesign, PageImage, RequestStatus, SongRequest, Station, Track, WebhookEvent, now,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::cookie;
use super::client::Client;
use super::listen::{Token, admit};
use crate::app::{App, Event, lock, random_token};
use crate::error::{ApiError, ApiResult};
use crate::library;
use crate::live::{Live, StreamInfo, timezone};

const DEVICE_COOKIE: &str = "rustycast_device";

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(station))
        .routes(routes!(design))
        .routes(routes!(design_image))
        .routes(routes!(script))
        .routes(routes!(artwork))
        .routes(routes!(search))
        .routes(routes!(my_requests, request))
}

#[derive(Serialize, ToSchema)]
pub struct PublicTrack {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<f64>,
    /// Address of the cover, if there is one.
    pub artwork: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PublicStation {
    pub name: String,
    pub description: String,
    #[schema(value_type = String, example = "playing")]
    pub state: StationState,
    pub now: Option<PublicTrack>,
    /// Seconds from the beginning of the current track.
    pub position: f64,
    pub recent: Vec<PublicPlay>,
    pub streams: Vec<StreamInfo>,
    pub hls: Option<String>,
    /// Requests are possible in principle.
    pub requests: bool,
    /// Requests are accepted at this moment.
    pub requests_open: bool,
}

#[derive(Serialize, ToSchema)]
pub struct PublicPlay {
    pub at: i64,
    pub title: String,
    pub artist: String,
}

#[derive(Serialize, ToSchema)]
pub struct PublicTracks {
    pub tracks: Vec<PublicTrack>,
    pub total: i64,
}

#[derive(Serialize, ToSchema)]
pub struct PublicRequest {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub status: RequestStatus,
    pub created_at: i64,
}

impl From<SongRequest> for PublicRequest {
    fn from(r: SongRequest) -> Self {
        Self {
            id: r.id,
            title: r.title,
            artist: r.artist,
            status: r.status,
            created_at: r.created_at,
        }
    }
}

fn page(app: &App, client: &Client, slug: &str, token: &Token) -> ApiResult<Arc<Live>> {
    let live = admit(app, client, slug, token)?;
    if live.station().settings.public_page { Ok(live) } else { Err(ApiError::not_found()) }
}

/// Without the token, the address would not work.
fn with_token(live: &Live, path: &str) -> String {
    let query = match live.access().config.token.as_str() {
        "" => String::new(),
        token => format!("{}token={token}", if path.contains('?') { '&' } else { '?' }),
    };
    format!("/api/v1/public/{}/{path}{query}", live.slug())
}

fn artwork_url(live: &Live, track: i64) -> String {
    with_token(live, &format!("artwork/{track}"))
}

fn cache(live: &Live, seconds: u32) -> String {
    let who = if live.access().is_open() { "public" } else { "private" };
    format!("{who}, max-age={seconds}")
}

fn public_track(live: &Live, t: Track) -> PublicTrack {
    PublicTrack {
        artwork: t.has_artwork.then(|| artwork_url(live, t.id)),
        id: t.id,
        title: t.title,
        artist: t.artist,
        album: t.album,
        duration: t.duration,
    }
}

fn requests_open(station: &Station) -> bool {
    let r = &station.settings.requests;
    let tz = timezone(&station.settings.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    r.enabled && !station.paused && is_active(&r.windows, Timestamp::now(), &tz)
}

/// The station as listeners see it.
#[utoipa::path(get, path = "/public/{station}", tag = "public", security(()),
    params(("station" = String, Path), ("token" = Option<String>, Query)),
    responses((status = OK, body = PublicStation)))]
async fn station(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(token): Query<Token>,
) -> ApiResult<Json<PublicStation>> {
    let live = page(&app, &client, &slug, &token)?;
    let status = live.status();
    let station = live.station();
    let id = live.id;
    let recent =
        app.blocking(move |a| a.store.history(id, now() - 86_400, i64::MAX, None, 12)).await?;
    let current = status.now.as_ref().map(|n| n.history);
    let playing = status.now.filter(|n| !n.jingle);
    Ok(Json(PublicStation {
        name: status.name,
        description: status.description,
        state: status.state,
        position: playing.as_ref().map_or(0.0, |n| n.position),
        now: playing.map(|n| PublicTrack {
            artwork: n.artwork.is_some().then(|| artwork_url(&live, n.track)),
            id: n.track,
            title: n.title,
            artist: n.artist,
            album: n.album,
            duration: n.duration,
        }),
        recent: recent
            .into_iter()
            .filter(|h| !h.jingle && Some(h.id) != current)
            .take(5)
            .map(|h| PublicPlay { at: h.started_at, title: h.title, artist: h.artist })
            .collect(),
        streams: status.streams,
        hls: status.hls,
        requests: station.settings.requests.enabled,
        requests_open: requests_open(&station),
    }))
}

/// Cover of the current track or of one that can be requested.
#[utoipa::path(get, path = "/public/{station}/artwork/{track}", tag = "public", security(()),
    params(("station" = String, Path), ("track" = i64, Path), ("token" = Option<String>, Query)),
    responses((status = OK, content_type = "image/jpeg", body = Vec<u8>)))]
async fn artwork(
    State(app): State<Arc<App>>,
    client: Client,
    Path((slug, track)): Path<(String, i64)>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let live = page(&app, &client, &slug, &token)?;
    let current = live.status().now.is_some_and(|n| n.track == track);
    let requests = live.station().settings.requests.enabled;
    let id = live.id;
    let data = app
        .blocking(move |a| -> ApiResult<_> {
            if !current && !(requests && a.store.is_requestable(id, track)?) {
                return Err(ApiError::not_found());
            }
            library::artwork(a, track)
        })
        .await?;
    let headers = [
        (header::CONTENT_TYPE, "image/jpeg".to_owned()),
        (header::CACHE_CONTROL, cache(&live, 3600)),
    ];
    Ok((headers, data).into_response())
}

#[derive(Serialize, ToSchema)]
pub struct PublicPage {
    /// `js` is always empty here, see `script`.
    pub design: PageDesign,
    /// Address of the background picture, if there is one.
    pub background: Option<String>,
    /// Address of the logo, if there is one.
    pub logo: Option<String>,
    /// Address of the JavaScript of the page, if there is any.
    pub script: Option<String>,
}

/// How the page of the station looks.
#[utoipa::path(get, path = "/public/{station}/page", tag = "public", security(()),
    params(("station" = String, Path), ("token" = Option<String>, Query)),
    responses((status = OK, body = PublicPage)))]
async fn design(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(token): Query<Token>,
) -> ApiResult<Json<PublicPage>> {
    let live = page(&app, &client, &slug, &token)?;
    app.blocking(move |a| -> ApiResult<_> {
        let mut design = a.store.page(live.id)?;
        let js = std::mem::take(&mut design.js);
        let address = |image: PageImage| -> ApiResult<_> {
            let version = a.store.page_image_version(live.id, image)?;
            Ok(version.map(|v| with_token(&live, &format!("page/{}?v={v}", image.name()))))
        };
        Ok(Json(PublicPage {
            background: address(PageImage::Background)?,
            logo: address(PageImage::Logo)?,
            script: (!js.trim().is_empty()).then(|| with_token(&live, "script.js")),
            design,
        }))
    })
    .await
}

#[utoipa::path(get, path = "/public/{station}/page/{image}", tag = "public", security(()),
    params(("station" = String, Path), ("image" = inline(PageImage), Path), ("token" = Option<String>, Query)),
    responses((status = OK, content_type = "image/*", body = Vec<u8>)))]
async fn design_image(
    State(app): State<Arc<App>>,
    client: Client,
    Path((slug, image)): Path<(String, PageImage)>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let live = page(&app, &client, &slug, &token)?;
    let id = live.id;
    let (mime, data) = app.blocking(move |a| a.store.page_image(id, image)).await?;
    // The address changes with the picture.
    let headers = [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache(&live, 86_400))];
    Ok((headers, data).into_response())
}

/// The JavaScript that an administrator added to the page.
#[utoipa::path(get, path = "/public/{station}/script.js", tag = "public", security(()),
    params(("station" = String, Path), ("token" = Option<String>, Query)),
    responses((status = OK, content_type = "text/javascript", body = String)))]
async fn script(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(token): Query<Token>,
) -> ApiResult<Response> {
    let live = page(&app, &client, &slug, &token)?;
    let js = app.blocking(move |a| a.store.page(live.id)).await?.js;
    let headers = [
        (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    Ok((headers, js).into_response())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Search {
    #[serde(default)]
    search: String,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    token: String,
}

/// Tracks that can be requested.
#[utoipa::path(get, path = "/public/{station}/tracks", tag = "public", security(()),
    params(("station" = String, Path), Search), responses((status = OK, body = PublicTracks)))]
async fn search(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(q): Query<Search>,
) -> ApiResult<Json<PublicTracks>> {
    let live = page(&app, &client, &slug, &Token { token: q.token })?;
    if !live.station().settings.requests.enabled {
        return Err(ApiError::not_found());
    }
    let id = live.id;
    let text: String = q.search.chars().take(100).collect();
    let (tracks, total) =
        app.blocking(move |a| a.store.requestable(id, &text, 40, q.offset)).await?;
    Ok(Json(PublicTracks {
        tracks: tracks.into_iter().map(|t| public_track(&live, t)).collect(),
        total,
    }))
}

fn device(headers: &HeaderMap) -> Option<String> {
    let id = cookie(headers, DEVICE_COOKIE)?;
    (id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}

/// Requests from this device during the last day.
#[utoipa::path(get, path = "/public/{station}/requests", tag = "public", security(()),
    params(("station" = String, Path), ("token" = Option<String>, Query)),
    responses((status = OK, body = Vec<PublicRequest>)))]
async fn my_requests(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(token): Query<Token>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let live = page(&app, &client, &slug, &token)?;
    let id = live.id;
    if let Some(device) = device(&headers) {
        let list = app.blocking(move |a| a.store.device_requests(id, &device)).await?;
        return Ok(
            Json(list.into_iter().map(PublicRequest::from).collect::<Vec<_>>()).into_response()
        );
    }
    let mut response = Json(Vec::<PublicRequest>::new()).into_response();
    let secure = if client.https { "; Secure" } else { "" };
    let text = format!(
        "{DEVICE_COOKIE}={}; Path=/api/v1/public; HttpOnly; SameSite=Lax; Max-Age=31536000{secure}",
        random_token()
    );
    response
        .headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&text).expect("only ASCII"));
    Ok(response)
}

#[derive(Deserialize, ToSchema)]
pub struct NewRequest {
    track: i64,
}

fn refuse(code: &'static str, message: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

/// Request a track. The error code tells why it is refused.
#[utoipa::path(post, path = "/public/{station}/requests", tag = "public", security(()),
    params(("station" = String, Path), ("token" = Option<String>, Query)),
    responses((status = CREATED, body = PublicRequest), (status = CONFLICT, body = crate::error::ErrorBody)))]
async fn request(
    State(app): State<Arc<App>>,
    client: Client,
    Path(slug): Path<String>,
    Query(token): Query<Token>,
    headers: HeaderMap,
    Json(body): Json<NewRequest>,
) -> ApiResult<(StatusCode, Json<PublicRequest>)> {
    let live = page(&app, &client, &slug, &token)?;
    let station = live.station();
    if !requests_open(&station) {
        return Err(refuse("requests_closed", "requests are not accepted at the moment"));
    }
    let device =
        device(&headers).ok_or_else(|| refuse("cookies_needed", "requests need cookies"))?;
    let ip = client.ip.to_string();
    let track = body.track;
    let request = app
        .blocking(move |a| -> ApiResult<_> {
            // One at a time, so that nobody gets past the limits with parallel requests.
            let _one = lock(&a.requesting);
            let limits = &station.settings.requests;
            if !a.store.is_requestable(live.id, track)? {
                return Err(ApiError::not_found());
            }
            let (by_device, by_ip, pending) = a.store.request_counts(live.id, &device, &ip)?;
            if by_device >= limits.per_device_hour || by_ip >= limits.per_ip_hour {
                return Err(refuse("limit_reached", "you have reached the limit, try again later"));
            }
            if pending >= limits.max_pending {
                return Err(refuse("queue_full", "too many requests are waiting"));
            }
            if a.store.is_waiting(live.id, track)? {
                return Err(refuse("already_waiting", "this track is already waiting"));
            }
            match live.conflict(&a.store.facts(track)?)? {
                Some(Relaxed::AlbumOrGenre) => {
                    return Err(refuse(
                        "album_or_genre_played",
                        "this album or genre was played recently",
                    ));
                }
                Some(Relaxed::Artist) => {
                    return Err(refuse("artist_played", "this artist was played recently"));
                }
                Some(_) => return Err(refuse("track_played", "this track was played recently")),
                None => {}
            }
            let request = a.store.add_request(live.id, track, &device, &ip, !limits.moderated)?;
            a.emit(Event::Requests { station: live.id });
            a.hook(
                WebhookEvent::RequestReceived,
                Some(live.id),
                serde_json::json!({
                    "request": request.id, "track": track, "title": request.title,
                    "artist": request.artist, "status": request.status,
                }),
            );
            if !limits.moderated {
                live.refresh();
            }
            Ok(request)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(request.into())))
}
