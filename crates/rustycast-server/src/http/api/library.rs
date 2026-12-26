use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustycast_media::TagEdit;
use rustycast_store::{CuePoints, DuplicateGroup, LibraryStats, Role, Track, TrackQuery};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::TrackIds;
use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::library;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(tracks))
        .routes(routes!(track))
        .routes(routes!(set_tags))
        .routes(routes!(bulk_tags))
        .routes(routes!(set_cue))
        .routes(routes!(rename))
        .routes(routes!(waveform))
        .routes(routes!(audio))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(artwork, set_artwork, delete_artwork))
                .layer(DefaultBodyLimit::max(20 << 20)),
        )
        .routes(routes!(trash))
        .routes(routes!(restore))
        .routes(routes!(purge))
        .routes(routes!(move_tracks))
        .routes(routes!(reanalyze))
        .routes(routes!(duplicates))
        .routes(routes!(dismiss))
        .routes(routes!(stats))
        .routes(routes!(scan))
}

#[derive(Serialize, ToSchema)]
struct TrackPage {
    tracks: Vec<Track>,
    /// Number of matches on all pages.
    total: i64,
}

/// Search and browse the library.
#[utoipa::path(get, path = "/tracks", tag = "library", params(TrackQuery), responses((status = OK, body = TrackPage)))]
async fn tracks(
    State(app): State<Arc<App>>,
    _: Auth,
    Query(q): Query<TrackQuery>,
) -> ApiResult<Json<TrackPage>> {
    let (tracks, total) = app.blocking(move |a| a.store.tracks(&q)).await?;
    Ok(Json(TrackPage { tracks, total }))
}

#[utoipa::path(get, path = "/tracks/{track}", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn track(
    State(app): State<Arc<App>>,
    _: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Track>> {
    Ok(Json(app.blocking(move |a| a.store.track(id)).await?))
}

/// Runs a change of the library and tells everybody about it.
async fn change<T: Send + 'static>(
    app: Arc<App>,
    auth: Auth,
    action: &'static str,
    detail: String,
    f: impl FnOnce(&App) -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| {
        // Part of the work may be done even if it fails in the end.
        let result = f(a);
        a.library_changed();
        if result.is_ok() {
            auth.audit(a, action, detail);
        }
        result
    })
    .await
}

/// Change tags in the file and in the library.
#[utoipa::path(put, path = "/tracks/{track}/tags", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn set_tags(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(edit): Json<TagEdit>,
) -> ApiResult<Json<Track>> {
    change(app, auth, "track.tags", id.to_string(), move |a| {
        library::edit_tags(a, id, &edit)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct BulkTags {
    tracks: Vec<i64>,
    tags: TagEdit,
}

#[derive(Serialize, ToSchema)]
struct BulkResult {
    changed: usize,
    /// File names and reasons.
    failed: Vec<String>,
}

/// Change the same tags in many files.
#[utoipa::path(post, path = "/tracks/tags", tag = "library", responses((status = OK, body = BulkResult)))]
async fn bulk_tags(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<BulkTags>,
) -> ApiResult<Json<BulkResult>> {
    let tracks = TrackIds { tracks: body.tracks }.check()?;
    change(app, auth, "track.tags", format!("{} tracks", tracks.len()), move |a| {
        let mut result = BulkResult { changed: 0, failed: Vec::new() };
        for id in tracks {
            match library::edit_tags(a, id, &body.tags) {
                Ok(()) => result.changed += 1,
                Err(e) => {
                    let path = a.store.track(id).map_or_else(|_| id.to_string(), |t| t.path);
                    result.failed.push(format!("{path}: {}", e.message));
                }
            }
        }
        Ok(Json(result))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct Cue {
    /// `null` returns to the automatic point.
    cue_in: Option<f64>,
    cue_out: Option<f64>,
    mix_at: Option<f64>,
    /// Correction of the volume in dB.
    #[serde(default)]
    #[schema(minimum = -20, maximum = 20)]
    gain_db: f32,
}

/// Set cue points by hand.
#[utoipa::path(put, path = "/tracks/{track}/cue", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn set_cue(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Cue>,
) -> ApiResult<Json<Track>> {
    change(app, auth, "track.cue", id.to_string(), move |a| {
        let track = a.store.track(id)?;
        let length = track
            .duration
            .ok_or_else(|| ApiError::conflict("the track has not been analyzed yet"))?;
        let manual = CuePoints { cue_in: body.cue_in, cue_out: body.cue_out, mix_at: body.mix_at };
        let from = manual.cue_in.or(track.auto.cue_in).unwrap_or(0.0);
        let to = manual.cue_out.or(track.auto.cue_out).unwrap_or(length);
        let mix = manual.mix_at.or(track.auto.mix_at).unwrap_or(to);
        let ordered =
            0.0 <= from && from + 0.5 <= to && to <= length + 0.1 && from <= mix && mix <= to;
        // Written this way so that NaN is refused as well.
        if !ordered || !(-20.0..=20.0).contains(&body.gain_db) {
            return Err(ApiError::invalid("the points must be in order: start, mix, end"));
        }
        a.store.set_cue(id, &manual, body.gain_db)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct FileName {
    name: String,
}

/// Rename the file. The extension must stay.
#[utoipa::path(put, path = "/tracks/{track}/name", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn rename(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<FileName>,
) -> ApiResult<Json<Track>> {
    change(app, auth, "track.rename", body.name.clone(), move |a| {
        library::rename_track(a, id, &body.name)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

/// Loudness over time: one byte per point, spread evenly over the whole track.
#[utoipa::path(get, path = "/tracks/{track}/waveform", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>)))]
async fn waveform(
    State(app): State<Arc<App>>,
    _: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let data = app.blocking(move |a| a.store.waveform(id)).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], data).into_response())
}

/// The file itself, for listening in the browser. Supports ranges.
#[utoipa::path(get, path = "/tracks/{track}/audio", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, content_type = "audio/*", body = Vec<u8>)))]
async fn audio(
    State(app): State<Arc<App>>,
    _: Auth,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult<Response> {
    let track = app.blocking(move |a| a.store.track(id)).await?;
    if track.trashed_at.is_some() {
        return Err(ApiError::not_found());
    }
    let file = ServeFile::new(app.config.media_dir.join(&track.path));
    let mut response = file.oneshot(request).await.map_err(ApiError::internal)?.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    Ok(response)
}

/// The cover as JPEG, at most 600 pixels wide.
#[utoipa::path(get, path = "/tracks/{track}/artwork", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, content_type = "image/jpeg", body = Vec<u8>)))]
async fn artwork(State(app): State<Arc<App>>, _: Auth, Path(id): Path<i64>) -> ApiResult<Response> {
    let data = app.blocking(move |a| library::artwork(a, id)).await?;
    let headers =
        [(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=300")];
    Ok((headers, data).into_response())
}

/// Store a cover in the file. JPEG, PNG or WebP, up to 20 MB.
#[utoipa::path(put, path = "/tracks/{track}/artwork", tag = "library", params(("track" = i64, Path)),
    request_body(content = Vec<u8>, content_type = "image/*"), responses((status = OK, body = Track)))]
async fn set_artwork(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    data: Bytes,
) -> ApiResult<Json<Track>> {
    change(app, auth, "track.artwork", id.to_string(), move |a| {
        library::set_artwork(a, id, Some(data.to_vec()))?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

#[utoipa::path(delete, path = "/tracks/{track}/artwork", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn delete_artwork(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Track>> {
    change(app, auth, "track.artwork", id.to_string(), move |a| {
        library::set_artwork(a, id, None)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

/// Move tracks to the trash, from where they can be restored for 30 days.
#[utoipa::path(post, path = "/tracks/trash", tag = "library", responses((status = NO_CONTENT)))]
async fn trash(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<TrackIds>,
) -> ApiResult<StatusCode> {
    let tracks = body.check()?;
    change(app, auth, "track.trash", format!("{} tracks", tracks.len()), move |a| {
        library::trash_tracks(a, &tracks)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/tracks/restore", tag = "library", responses((status = NO_CONTENT)))]
async fn restore(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<TrackIds>,
) -> ApiResult<StatusCode> {
    let tracks = body.check()?;
    change(app, auth, "track.restore", format!("{} tracks", tracks.len()), move |a| {
        library::restore_tracks(a, &tracks)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete tracks in the trash for good. Without a list, the whole trash is emptied.
#[utoipa::path(post, path = "/tracks/purge", tag = "library", responses((status = NO_CONTENT)))]
async fn purge(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<TrackIds>,
) -> ApiResult<StatusCode> {
    let tracks = body.check()?;
    change(app, auth, "track.purge", format!("{} tracks", tracks.len()), move |a| {
        let mut trashed = a.store.trashed_before(i64::MAX)?;
        if !tracks.is_empty() {
            trashed.retain(|(id, _)| tracks.contains(id));
        }
        library::purge_tracks(a, &trashed)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
struct MoveTracks {
    tracks: Vec<i64>,
    folder: String,
}

#[utoipa::path(post, path = "/tracks/move", tag = "library", responses((status = NO_CONTENT)))]
async fn move_tracks(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<MoveTracks>,
) -> ApiResult<StatusCode> {
    let tracks = TrackIds { tracks: body.tracks }.check()?;
    let detail = format!("{} tracks to /{}", tracks.len(), body.folder);
    change(app, auth, "track.move", detail, move |a| {
        library::move_tracks(a, &tracks, &body.folder)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Analyze tracks again. Points set by hand stay.
#[utoipa::path(post, path = "/tracks/analyze", tag = "library", responses((status = NO_CONTENT)))]
async fn reanalyze(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<TrackIds>,
) -> ApiResult<StatusCode> {
    let tracks = body.check()?;
    change(app, auth, "track.analyze", format!("{} tracks", tracks.len()), move |a| {
        a.store.reanalyze(&tracks)?;
        a.analyze.notify();
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Recordings that exist more than once.
#[utoipa::path(get, path = "/duplicates", tag = "library", responses((status = OK, body = Vec<DuplicateGroup>)))]
async fn duplicates(State(app): State<Arc<App>>, _: Auth) -> ApiResult<Json<Vec<DuplicateGroup>>> {
    Ok(Json(app.blocking(|a| a.store.duplicates()).await?))
}

/// These tracks are not duplicates of each other.
#[utoipa::path(post, path = "/duplicates/dismiss", tag = "library", responses((status = NO_CONTENT)))]
async fn dismiss(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<TrackIds>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    if body.tracks.len() > 100 {
        return Err(ApiError::invalid("at most 100 tracks at once"));
    }
    app.blocking(move |a| a.store.dismiss_duplicates(&body.tracks)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/library", tag = "library", responses((status = OK, body = LibraryStats)))]
async fn stats(State(app): State<Arc<App>>, _: Auth) -> ApiResult<Json<LibraryStats>> {
    Ok(Json(app.blocking(|a| a.store.library_stats()).await?))
}

/// Look for changes on the disk now.
#[utoipa::path(post, path = "/library/scan", tag = "library", responses((status = ACCEPTED)))]
async fn scan(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.scan.notify();
    Ok(StatusCode::ACCEPTED)
}
