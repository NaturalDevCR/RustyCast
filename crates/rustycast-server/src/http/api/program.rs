use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::response::IntoResponse;
use jiff::Timestamp;
use rustycast_scheduler::{PlaylistKind, StepContent, same_mood};
use rustycast_store::{
    Clockwheel, ClockwheelSettings, HistoryEntry, Playlist, PlaylistEntry, PlaylistSettings,
    RequestStatus, Role, SongRequest, Track,
};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{TrackIds, check_color, check_windows, live};
use crate::app::{App, Event};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::{Auth, valid_name};
use crate::library::clean_path;
use crate::live::{UpcomingTrack, find_preset, timezone};

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(playlists, create_playlist))
        .routes(routes!(update_playlist, delete_playlist))
        .routes(routes!(set_enabled))
        .routes(routes!(set_folders))
        .routes(routes!(unlink))
        .routes(routes!(entries, add_tracks))
        .routes(routes!(remove_tracks))
        .routes(routes!(excluded_tracks))
        .routes(routes!(readmit_tracks))
        .routes(routes!(order_tracks))
        .routes(routes!(set_weight))
        .routes(routes!(clockwheels, create_clockwheel))
        .routes(routes!(update_clockwheel, delete_clockwheel))
        .routes(routes!(queue, enqueue, clear_queue))
        .routes(routes!(audition))
        .routes(routes!(dequeue))
        .routes(routes!(exclude))
        .routes(routes!(requests))
        .routes(routes!(approve))
        .routes(routes!(reject))
        .routes(routes!(history))
        .routes(routes!(history_csv))
}

#[derive(Deserialize, ToSchema)]
struct PlaylistBody {
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    settings: PlaylistSettings,
}

#[derive(Deserialize, ToSchema)]
struct NewPlaylist {
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    settings: PlaylistSettings,
    /// Play the tracks of this playlist, usually one of another station. Everything else is
    /// independent.
    source: Option<i64>,
}

fn yes() -> bool {
    true
}

fn check_playlist(s: &PlaylistSettings) -> ApiResult<()> {
    let valid = match s.kind {
        PlaylistKind::Rotation { weight } => (1..=100).contains(&weight),
        PlaylistKind::EverySongs { songs } => (1..=1000).contains(&songs),
        PlaylistKind::EveryMinutes { minutes } => (1..=10_080).contains(&minutes),
        PlaylistKind::Hourly { minute } => minute < 60,
        PlaylistKind::Scheduled | PlaylistKind::Manual => true,
    };
    if !valid {
        return Err(ApiError::invalid("this repetition is out of range"));
    }
    if !(-100..=100).contains(&s.priority) {
        return Err(ApiError::invalid("the priority goes from -100 to 100"));
    }
    if s.moods.len() > 20 || s.moods.iter().any(|m| m.chars().count() > 40) {
        return Err(ApiError::invalid("a playlist has up to 20 moods of up to 40 characters"));
    }
    check_color(&s.color)?;
    check_windows(&s.windows)
}

/// The usual form of the name of a mood.
pub(super) fn clean_mood(mood: &str) -> String {
    let words = mood.split(|c: char| c.is_whitespace() || c.is_control());
    words.filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Leaves out empty and repeated names.
fn clean_moods(s: &mut PlaylistSettings) {
    let mut moods: Vec<String> = Vec::new();
    for mood in &s.moods {
        let mood = clean_mood(mood);
        if !mood.is_empty() && !moods.iter().any(|m| same_mood(m, &mood)) {
            moods.push(mood);
        }
    }
    s.moods = moods;
}

/// Needs the database, unlike [`check_playlist`].
fn check_preset(app: &App, s: &PlaylistSettings) -> ApiResult<()> {
    match &s.preset {
        Some(id) if find_preset(&app.store, id)?.is_none() => {
            Err(ApiError::invalid("there is no such sound preset"))
        }
        _ => Ok(()),
    }
}

/// Finds a playlist and checks that it belongs to the station in the address.
pub(super) fn playlist_of(app: &App, station: i64, id: i64) -> ApiResult<Playlist> {
    let playlist = app.store.playlist(id)?;
    if playlist.station == station { Ok(playlist) } else { Err(ApiError::not_found()) }
}

#[utoipa::path(get, path = "/stations/{station}/playlists", tag = "playlists", params(("station" = i64, Path)),
    responses((status = OK, body = Vec<Playlist>)))]
async fn playlists(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<Playlist>>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(app.blocking(move |a| a.store.playlists(id)).await?))
}

#[utoipa::path(post, path = "/stations/{station}/playlists", tag = "playlists", params(("station" = i64, Path)),
    responses((status = CREATED, body = Playlist)))]
async fn create_playlist(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(mut body): Json<NewPlaylist>,
) -> ApiResult<(StatusCode, Json<Playlist>)> {
    auth.station(Role::Manager, id)?;
    let name = valid_name(&body.name)?.to_owned();
    clean_moods(&mut body.settings);
    check_playlist(&body.settings)?;
    let playlist = app
        .blocking(move |a| -> ApiResult<_> {
            let live = live(a, id)?;
            check_preset(a, &body.settings)?;
            if let Some(source) = body.source {
                auth.station(Role::Manager, a.store.playlist(source)?.station)?;
            }
            let playlist = a.store.create_playlist(id, &name, &body.settings)?.id;
            if let Some(source) = body.source {
                a.store.link_playlist(playlist, source)?;
            }
            if !body.enabled {
                a.store.update_playlist(playlist, &name, false, &body.settings)?;
            }
            auth.audit(a, "playlist.create", &name);
            live.invalidate();
            Ok(a.store.playlist(playlist)?)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(playlist)))
}

/// Runs a change of a playlist and returns the result.
async fn change_playlist(
    app: Arc<App>,
    auth: Auth,
    role: Role,
    (station, id): (i64, i64),
    action: &'static str,
    f: impl FnOnce(&App) -> ApiResult<()> + Send + 'static,
) -> ApiResult<Json<Playlist>> {
    auth.station(role, station)?;
    app.blocking(move |a| {
        playlist_of(a, station, id)?;
        f(a)?;
        let playlist = a.store.playlist(id)?;
        auth.audit(a, action, &playlist.name);
        let live = live(a, station)?;
        if !playlist.enabled && live.status().manual.is_some_and(|m| m.playlist == id) {
            live.set_manual(None)?;
        }
        if playlist.shared_with.is_empty() {
            live.invalidate();
        } else {
            a.library_changed();
        }
        live.refresh_sound();
        Ok::<_, ApiError>(Json(playlist))
    })
    .await
}

/// Like `change_playlist`, for the tracks. They cannot change where they are only borrowed.
pub(super) async fn change_tracks(
    app: Arc<App>,
    auth: Auth,
    ids: (i64, i64),
    f: impl FnOnce(&App) -> ApiResult<()> + Send + 'static,
) -> ApiResult<Json<Playlist>> {
    change_playlist(app, auth, Role::Manager, ids, "playlist.update", move |a| {
        if a.store.playlist(ids.1)?.source.is_some() {
            return Err(ApiError::conflict("this playlist plays the tracks of another one"));
        }
        f(a)
    })
    .await
}

/// Replace the link to the playlist of another station by a copy of its tracks. Tracks that this
/// station may not use are left out.
#[utoipa::path(post, path = "/stations/{station}/playlists/{playlist}/unlink", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn unlink(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
) -> ApiResult<Json<Playlist>> {
    change_playlist(app, auth, Role::Manager, ids, "playlist.update", move |a| {
        Ok(a.store.unlink_playlist(ids.1)?)
    })
    .await
}

#[utoipa::path(put, path = "/stations/{station}/playlists/{playlist}", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn update_playlist(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(mut body): Json<PlaylistBody>,
) -> ApiResult<Json<Playlist>> {
    let name = valid_name(&body.name)?.to_owned();
    clean_moods(&mut body.settings);
    check_playlist(&body.settings)?;
    change_playlist(app, auth, Role::Manager, ids, "playlist.update", move |a| {
        check_preset(a, &body.settings)?;
        Ok(a.store.update_playlist(ids.1, &name, body.enabled, &body.settings)?)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct Enabled {
    enabled: bool,
}

/// Turn a playlist on or off, and leave everything else as it is.
#[utoipa::path(put, path = "/stations/{station}/playlists/{playlist}/enabled", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn set_enabled(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<Enabled>,
) -> ApiResult<Json<Playlist>> {
    change_playlist(app, auth, Role::Operator, ids, "playlist.update", move |a| {
        Ok(a.store.set_playlist_enabled(ids.1, body.enabled)?)
    })
    .await
}

/// Delete a playlist. Its tracks stay in the library. Playlists of other stations that play them
/// keep a copy.
#[utoipa::path(delete, path = "/stations/{station}/playlists/{playlist}", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = NO_CONTENT)))]
async fn delete_playlist(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Manager, station)?;
    app.blocking(move |a| -> ApiResult<_> {
        let playlist = playlist_of(a, station, id)?;
        let wheels = a.store.clockwheels(station)?;
        let user = wheels.iter().find(|w| {
            w.settings.steps.iter().any(|s| s.content == StepContent::Playlist { playlist: id })
        });
        if let Some(wheel) = user {
            return Err(ApiError::conflict(format!(
                "the clockwheel `{}` uses this playlist",
                wheel.name
            )));
        }
        let live = live(a, station)?;
        if live.status().manual.is_some_and(|m| m.playlist == id) {
            live.set_manual(None)?;
        }
        a.store.delete_playlist(id)?;
        auth.audit(a, "playlist.delete", &playlist.name);
        live.invalidate();
        if !playlist.shared_with.is_empty() {
            a.library_changed();
        }
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
struct Folders {
    folders: Vec<String>,
}

/// Choose folders whose tracks belong to the playlist, now and in the future.
#[utoipa::path(put, path = "/stations/{station}/playlists/{playlist}/folders", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn set_folders(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<Folders>,
) -> ApiResult<Json<Playlist>> {
    let folders = body.folders.iter().map(|f| clean_path(f)).collect::<ApiResult<Vec<_>>>()?;
    change_tracks(app, auth, ids, move |a| {
        let rules = a.store.folder_rules()?;
        if folders.iter().any(|f| !rules.allow(f, &[ids.0])) {
            return Err(ApiError::invalid("this station cannot use this folder"));
        }
        Ok(a.store.set_playlist_folders(ids.1, &folders)?)
    })
    .await
}

/// Tracks that were added one by one, in their order. Tracks that belong to the playlist because of
/// their folder are not included; `/tracks?playlist=` returns all.
#[utoipa::path(get, path = "/stations/{station}/playlists/{playlist}/tracks", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Vec<PlaylistEntry>)))]
async fn entries(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id)): Path<(i64, i64)>,
) -> ApiResult<Json<Vec<PlaylistEntry>>> {
    auth.station(Role::Viewer, station)?;
    app.blocking(move |a| {
        playlist_of(a, station, id)?;
        ApiResult::Ok(Json(a.store.playlist_entries(id)?))
    })
    .await
}

#[utoipa::path(post, path = "/stations/{station}/playlists/{playlist}/tracks", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn add_tracks(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<TrackIds>,
) -> ApiResult<Json<Playlist>> {
    let tracks = body.check()?;
    change_tracks(app, auth, ids, move |a| {
        if !a.store.unusable_tracks(&tracks, &[ids.0], false)?.is_empty() {
            return Err(ApiError::invalid("this station cannot use some of these tracks"));
        }
        Ok(a.store.add_playlist_tracks(ids.1, &tracks)?)
    })
    .await
}

/// Take tracks out of a playlist. Those from its folders or because of its rules stay out, until
/// somebody adds them or takes this back.
#[utoipa::path(post, path = "/stations/{station}/playlists/{playlist}/tracks/remove", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn remove_tracks(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<TrackIds>,
) -> ApiResult<Json<Playlist>> {
    let tracks = body.check()?;
    change_tracks(app, auth, ids, move |a| Ok(a.store.remove_playlist_tracks(ids.1, &tracks)?))
        .await
}

/// Tracks that somebody took out, although the folders or rules of the playlist bring them.
#[utoipa::path(get, path = "/stations/{station}/playlists/{playlist}/tracks/excluded", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Vec<Track>)))]
async fn excluded_tracks(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id)): Path<(i64, i64)>,
) -> ApiResult<Json<Vec<Track>>> {
    auth.station(Role::Viewer, station)?;
    app.blocking(move |a| {
        playlist_of(a, station, id)?;
        let mut tracks = a.store.excluded_tracks(id)?;
        if let Some(stations) = auth.limit() {
            let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
            let hidden = a.store.unusable_tracks(&ids, stations, true)?;
            tracks.retain(|t| !hidden.contains(&t.id));
        }
        ApiResult::Ok(Json(tracks))
    })
    .await
}

/// Let the folders and rules of the playlist decide about these tracks again.
#[utoipa::path(post, path = "/stations/{station}/playlists/{playlist}/tracks/readmit", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn readmit_tracks(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<TrackIds>,
) -> ApiResult<Json<Playlist>> {
    let tracks = body.check()?;
    change_tracks(app, auth, ids, move |a| Ok(a.store.readmit_playlist_tracks(ids.1, &tracks)?))
        .await
}

/// Set the order for sequential playback.
#[utoipa::path(put, path = "/stations/{station}/playlists/{playlist}/order", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn order_tracks(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<TrackIds>,
) -> ApiResult<Json<Playlist>> {
    let tracks = body.check()?;
    change_tracks(app, auth, ids, move |a| Ok(a.store.order_playlist_tracks(ids.1, &tracks)?)).await
}

#[derive(Deserialize, ToSchema)]
struct Weight {
    /// Chance to be chosen in a weighted playlist, compared to the others.
    #[schema(minimum = 1, maximum = 100)]
    weight: u32,
}

#[utoipa::path(put, path = "/stations/{station}/playlists/{playlist}/tracks/{track}", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path), ("track" = i64, Path)),
    responses((status = OK, body = Playlist)))]
async fn set_weight(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id, track)): Path<(i64, i64, i64)>,
    Json(body): Json<Weight>,
) -> ApiResult<Json<Playlist>> {
    if !(1..=100).contains(&body.weight) {
        return Err(ApiError::invalid("the weight goes from 1 to 100"));
    }
    change_tracks(app, auth, (station, id), move |a| {
        Ok(a.store.set_playlist_track_weight(id, track, body.weight)?)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct ClockwheelBody {
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    settings: ClockwheelSettings,
}

fn check_clockwheel(app: &App, station: i64, s: &ClockwheelSettings) -> ApiResult<()> {
    if s.steps.is_empty() || s.steps.len() > 60 {
        return Err(ApiError::invalid("a clockwheel needs 1 to 60 steps"));
    }
    for step in &s.steps {
        if !(1..=100).contains(&step.count) {
            return Err(ApiError::invalid("a step plays 1 to 100 tracks"));
        }
        if let StepContent::Playlist { playlist } = step.content {
            playlist_of(app, station, playlist)
                .map_err(|_| ApiError::invalid("a step uses a playlist that does not exist"))?;
        }
    }
    if !(-100..=100).contains(&s.priority) {
        return Err(ApiError::invalid("the priority goes from -100 to 100"));
    }
    check_color(&s.color)?;
    check_windows(&s.windows)
}

fn clockwheel_of(app: &App, station: i64, id: i64) -> ApiResult<Clockwheel> {
    let wheel = app.store.clockwheel(id)?;
    if wheel.station == station { Ok(wheel) } else { Err(ApiError::not_found()) }
}

#[utoipa::path(get, path = "/stations/{station}/clockwheels", tag = "clockwheels", params(("station" = i64, Path)),
    responses((status = OK, body = Vec<Clockwheel>)))]
async fn clockwheels(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<Clockwheel>>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(app.blocking(move |a| a.store.clockwheels(id)).await?))
}

#[utoipa::path(post, path = "/stations/{station}/clockwheels", tag = "clockwheels", params(("station" = i64, Path)),
    responses((status = CREATED, body = Clockwheel)))]
async fn create_clockwheel(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<ClockwheelBody>,
) -> ApiResult<(StatusCode, Json<Clockwheel>)> {
    auth.station(Role::Manager, id)?;
    let name = valid_name(&body.name)?.to_owned();
    let wheel = app
        .blocking(move |a| -> ApiResult<_> {
            let live = live(a, id)?;
            check_clockwheel(a, id, &body.settings)?;
            let mut wheel = a.store.create_clockwheel(id, &name, &body.settings)?;
            if !body.enabled {
                a.store.update_clockwheel(wheel.id, &name, false, &body.settings)?;
                wheel.enabled = false;
            }
            auth.audit(a, "clockwheel.create", &name);
            live.invalidate();
            Ok(wheel)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(wheel)))
}

#[utoipa::path(put, path = "/stations/{station}/clockwheels/{clockwheel}", tag = "clockwheels",
    params(("station" = i64, Path), ("clockwheel" = i64, Path)), responses((status = OK, body = Clockwheel)))]
async fn update_clockwheel(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id)): Path<(i64, i64)>,
    Json(body): Json<ClockwheelBody>,
) -> ApiResult<Json<Clockwheel>> {
    auth.station(Role::Manager, station)?;
    let name = valid_name(&body.name)?.to_owned();
    app.blocking(move |a| {
        clockwheel_of(a, station, id)?;
        check_clockwheel(a, station, &body.settings)?;
        a.store.update_clockwheel(id, &name, body.enabled, &body.settings)?;
        auth.audit(a, "clockwheel.update", &name);
        live(a, station)?.invalidate();
        Ok::<_, ApiError>(Json(a.store.clockwheel(id)?))
    })
    .await
}

#[utoipa::path(delete, path = "/stations/{station}/clockwheels/{clockwheel}", tag = "clockwheels",
    params(("station" = i64, Path), ("clockwheel" = i64, Path)), responses((status = NO_CONTENT)))]
async fn delete_clockwheel(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Manager, station)?;
    app.blocking(move |a| -> ApiResult<_> {
        let wheel = clockwheel_of(a, station, id)?;
        a.store.delete_clockwheel(id)?;
        auth.audit(a, "clockwheel.delete", &wheel.name);
        live(a, station)?.invalidate();
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Count {
    /// Default: 20
    #[param(minimum = 1, maximum = 100)]
    count: Option<usize>,
}

/// What is going to play, as far as it can be predicted.
#[utoipa::path(get, path = "/stations/{station}/queue", tag = "queue", params(("station" = i64, Path), Count),
    responses((status = OK, body = Vec<UpcomingTrack>)))]
async fn queue(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(q): Query<Count>,
) -> ApiResult<Json<Vec<UpcomingTrack>>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(
        app.blocking(move |a| live(a, id)?.upcoming(q.count.unwrap_or(20).clamp(1, 100))).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
struct Audition {
    /// Zero-based row in the queue. Both IDs must still match that row.
    index: usize,
    from_track: i64,
    track: i64,
}

/// Hear the transition into an entry of the queue without playing it. The server renders it with the
/// engine and the sound processing of the station, up to where the encoders begin.
///
/// The body is PCM at 48 kHz in frames of four little-endian f32: left and right as processed for
/// the broadcast, then left and right of the same moment before processing. Gains of the tracks and
/// the volume of the station are part of both.
#[utoipa::path(post, path = "/stations/{station}/queue/preview", tag = "queue",
    params(("station" = i64, Path)), request_body = Audition,
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>, headers(
                  ("x-preview-stems" = String, description = "Separated stems that were used: `none`, `vocals`, `bass` or `vocals,bass`"),
                  ("x-preview-state" = String, description = "`live` if the processing went on from its exact state on air, `settled` if it was prepared with the audio before"))),
              (status = NOT_FOUND, description = "These tracks no longer follow each other there"),
              (status = TOO_MANY_REQUESTS, description = "Other previews are being rendered"),
              (status = SERVICE_UNAVAILABLE, description = "Rendering failed or took too long")))]
async fn audition(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(q): Json<Audition>,
) -> ApiResult<impl IntoResponse> {
    auth.station(Role::Viewer, id)?;
    if q.index >= 100 {
        return Err(ApiError::not_found());
    }
    // Limit even abandoned requests until their blocking work has really ended. Whoever goes from
    // one song to the next only has to wait for the end of the preview before.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let slot = tokio::time::timeout(Duration::from_secs(3), SLOTS.acquire())
        .await
        .map_err(|_| ApiError::new(StatusCode::TOO_MANY_REQUESTS, "busy", "preview busy"))?
        .map_err(ApiError::internal)?;
    // Nobody waits any more when this function is dropped.
    let canceled = CancellationToken::new();
    let _guard = canceled.clone().drop_guard();
    let (pcm, stems, state) = app
        .blocking(move |a| -> ApiResult<_> {
            let _slot = slot;
            auth.hears(a, &[q.from_track, q.track])?;
            let tracks = (q.from_track, q.track);
            let clip = live(a, id)?.audition(q.index, tracks, || canceled.is_cancelled())?;
            let stems = match (clip.stem_vocal, clip.stem_bass) {
                (false, false) => "none",
                (true, false) => "vocals",
                (false, true) => "bass",
                (true, true) => "vocals,bass",
            };
            let mut pcm = Vec::with_capacity(clip.samples.len() * 4);
            pcm.extend(clip.samples.into_iter().flat_map(f32::to_le_bytes));
            Ok((pcm, stems, if clip.live { "live" } else { "settled" }))
        })
        .await?;
    let name = HeaderName::from_static;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "private, no-store"),
            (name("x-preview-stems"), stems),
            (name("x-preview-state"), state),
        ],
        pcm,
    ))
}

#[derive(Deserialize, ToSchema)]
struct Enqueue {
    track: i64,
    /// Play it next instead of after the other queued tracks.
    #[serde(default)]
    first: bool,
}

/// Queue a track. It plays before the program continues.
#[utoipa::path(post, path = "/stations/{station}/queue", tag = "queue", params(("station" = i64, Path)),
    responses((status = CREATED, body = super::Created)))]
async fn enqueue(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Enqueue>,
) -> ApiResult<(StatusCode, Json<super::Created>)> {
    auth.station(Role::Operator, id)?;
    let item = app
        .blocking(move |a| -> ApiResult<_> {
            let live = live(a, id)?;
            auth.hears(a, &[body.track])?;
            let track = a.store.track(body.track)?;
            if !a.store.unusable_tracks(&[track.id], &[id], true)?.is_empty() {
                return Err(ApiError::invalid("this station cannot use some of these tracks"));
            }
            if track.missing || track.trashed_at.is_some() {
                return Err(ApiError::conflict("the file is not available"));
            }
            let item = a.store.enqueue(id, body.track, body.first, &auth.name)?;
            live.refresh();
            Ok(item)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(super::Created { id: item })))
}

/// Remove all queued tracks.
#[utoipa::path(delete, path = "/stations/{station}/queue", tag = "queue", params(("station" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn clear_queue(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| -> ApiResult<_> {
        a.store.clear_queue(id)?;
        live(a, id)?.refresh();
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/stations/{station}/queue/{item}", tag = "queue",
    params(("station" = i64, Path), ("item" = i64, Path)), responses((status = NO_CONTENT)))]
async fn dequeue(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((id, item)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| -> ApiResult<_> {
        a.store.dequeue(id, item)?;
        live(a, id)?.refresh();
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
struct Exclude {
    track: i64,
}

/// Take a track out of the predicted program. Something else is chosen instead.
#[utoipa::path(post, path = "/stations/{station}/queue/exclude", tag = "queue", params(("station" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn exclude(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Exclude>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| live(a, id)?.exclude(body.track)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Open {
    /// Only requests that wait for approval or for their turn.
    #[serde(default)]
    open: bool,
}

#[utoipa::path(get, path = "/stations/{station}/requests", tag = "requests", params(("station" = i64, Path), Open),
    responses((status = OK, body = Vec<SongRequest>)))]
async fn requests(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(q): Query<Open>,
) -> ApiResult<Json<Vec<SongRequest>>> {
    auth.station(Role::Operator, id)?;
    Ok(Json(app.blocking(move |a| a.store.requests(id, q.open)).await?))
}

async fn decide(
    app: Arc<App>,
    auth: Auth,
    (station, id): (i64, i64),
    status: RequestStatus,
) -> ApiResult<Json<SongRequest>> {
    auth.station(Role::Operator, station)?;
    app.blocking(move |a| {
        let request = a.store.request(id)?;
        if request.station != station {
            return Err(ApiError::not_found());
        }
        if !matches!(request.status, RequestStatus::Pending | RequestStatus::Approved) {
            return Err(ApiError::conflict("this request has already been dealt with"));
        }
        a.store.set_request_status(id, status)?;
        live(a, station)?.refresh();
        a.emit(Event::Requests { station });
        Ok(Json(a.store.request(id)?))
    })
    .await
}

#[utoipa::path(post, path = "/stations/{station}/requests/{request}/approve", tag = "requests",
    params(("station" = i64, Path), ("request" = i64, Path)), responses((status = OK, body = SongRequest)))]
async fn approve(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
) -> ApiResult<Json<SongRequest>> {
    decide(app, auth, ids, RequestStatus::Approved).await
}

#[utoipa::path(post, path = "/stations/{station}/requests/{request}/reject", tag = "requests",
    params(("station" = i64, Path), ("request" = i64, Path)), responses((status = OK, body = SongRequest)))]
async fn reject(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
) -> ApiResult<Json<SongRequest>> {
    decide(app, auth, ids, RequestStatus::Rejected).await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Range {
    /// Seconds since 1970.
    from: Option<i64>,
    to: Option<i64>,
    /// Continue after the entry with this id.
    before: Option<i64>,
    #[param(minimum = 1, maximum = 500)]
    limit: Option<u32>,
}

/// What was played, newest first.
#[utoipa::path(get, path = "/stations/{station}/history", tag = "history", params(("station" = i64, Path), Range),
    responses((status = OK, body = Vec<HistoryEntry>)))]
async fn history(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(q): Query<Range>,
) -> ApiResult<Json<Vec<HistoryEntry>>> {
    auth.station(Role::Viewer, id)?;
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let list = app
        .blocking(move |a| {
            a.store.history(id, q.from.unwrap_or(0), q.to.unwrap_or(i64::MAX), q.before, limit)
        })
        .await?;
    Ok(Json(list))
}

/// Spreadsheets run cells that begin like a formula. Tags come from anywhere.
fn cell(text: &str) -> String {
    if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

/// The history as a table, for example for royalty reports.
#[utoipa::path(get, path = "/stations/{station}/history.csv", tag = "history",
    params(("station" = i64, Path), Range), responses((status = OK, content_type = "text/csv", body = String)))]
async fn history_csv(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(q): Query<Range>,
) -> ApiResult<impl IntoResponse> {
    auth.station(Role::Viewer, id)?;
    let station = live(&app, id)?.station();
    let tz = timezone(&station.settings.timezone).map_err(ApiError::invalid)?;
    let data = app
        .blocking(move |a| -> ApiResult<_> {
            let mut csv = csv::Writer::from_writer(Vec::new());
            let columns = [
                "started_at",
                "seconds",
                "artist",
                "title",
                "album",
                "playlist",
                "source",
                "listeners",
            ];
            csv.write_record(columns).map_err(ApiError::internal)?;
            let mut before = q.before;
            loop {
                let page = a.store.history(
                    id,
                    q.from.unwrap_or(0),
                    q.to.unwrap_or(i64::MAX),
                    before,
                    500,
                )?;
                let Some(last) = page.last() else { break };
                before = Some(last.id);
                for h in &page {
                    let at = Timestamp::from_second(h.started_at).unwrap_or_default();
                    let source = serde_json::to_value(h.source).ok();
                    let source =
                        source.as_ref().and_then(|s| s["type"].as_str()).unwrap_or_default();
                    csv.write_record([
                        tz.to_datetime(at).strftime("%Y-%m-%d %H:%M:%S").to_string(),
                        h.seconds.map(|s| format!("{s:.0}")).unwrap_or_default(),
                        cell(&h.artist),
                        cell(&h.title),
                        cell(&h.album),
                        cell(&h.playlist),
                        source.to_owned(),
                        h.listeners.to_string(),
                    ])
                    .map_err(ApiError::internal)?;
                }
            }
            csv.into_inner().map_err(ApiError::internal)
        })
        .await?;
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}-history.csv\"", station.slug),
        ),
    ];
    // Excel recognizes UTF-8 only with this mark.
    Ok((headers, [&b"\xEF\xBB\xBF"[..], &data].concat()))
}
