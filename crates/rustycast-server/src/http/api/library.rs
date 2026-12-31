use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustycast_media::{MusicalKey, SoundInfo, TagEdit};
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
use crate::library::{self, AnalysisProgress};

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(tracks))
        .routes(routes!(track))
        .routes(routes!(set_tags))
        .routes(routes!(bulk_tags))
        .routes(routes!(set_comment))
        .routes(routes!(set_cue))
        .routes(routes!(set_rhythm))
        .routes(routes!(rename))
        .routes(routes!(rename_many))
        .routes(routes!(waveform))
        .routes(routes!(structure, correct_structure, select_analysis))
        .routes(routes!(audio))
        .routes(routes!(sound))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(artwork, set_artwork, delete_artwork))
                .layer(DefaultBodyLimit::max(20 << 20)),
        )
        .merge(
            OpenApiRouter::new()
                .routes(routes!(undo_names))
                // Two paths for each of up to 10000 files.
                .layer(DefaultBodyLimit::max(16 << 20)),
        )
        .merge(
            OpenApiRouter::new()
                .routes(routes!(import_comments))
                .layer(DefaultBodyLimit::max(8 << 20)),
        )
        .routes(routes!(trash))
        .routes(routes!(restore))
        .routes(routes!(purge))
        .routes(routes!(move_tracks))
        .routes(routes!(reanalyze))
        .routes(routes!(duplicates))
        .routes(routes!(dismiss))
        .routes(routes!(stats))
        .routes(routes!(analysis))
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
    auth: Auth,
    Query(mut q): Query<TrackQuery>,
) -> ApiResult<Json<TrackPage>> {
    if let Some(key) = &q.key {
        parse_key(key)?;
    }
    if [q.bpm_min, q.bpm_max].into_iter().flatten().any(|bpm| !bpm.is_finite()) {
        return Err(ApiError::invalid("the tempo must be between 20 and 300"));
    }
    if let (Some(min), Some(max)) = (q.bpm_min, q.bpm_max)
        && min > max
    {
        return Err(ApiError::invalid("the lowest tempo must not be above the highest"));
    }
    app.blocking(move |a| {
        match q.playlist {
            // May contain tracks of another station.
            Some(id) => auth.station(Role::Viewer, a.store.playlist(id)?.station)?,
            None => q.visible_to = auth.limit().map(<[i64]>::to_vec),
        }
        use rustycast_store::TrackFilter;
        if matches!(
            q.filter,
            TrackFilter::DeepRunning | TrackFilter::DeepQueued | TrackFilter::DeepEligible
        ) {
            if q.filter == TrackFilter::DeepRunning {
                auth.need(Role::Manager)?;
            }
            q.deep_running = crate::app::lock(&a.deep).ids();
        }
        let (tracks, total) = a.store.tracks(&q)?;
        ApiResult::Ok(Json(TrackPage { tracks, total }))
    })
    .await
}

#[utoipa::path(get, path = "/tracks/{track}", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn track(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Track>> {
    app.blocking(move |a| {
        auth.hears(a, &[id])?;
        ApiResult::Ok(Json(a.store.track(id)?))
    })
    .await
}

/// Estimated musical sections, local energy and voice intervals, in file time.
#[utoipa::path(get, path = "/tracks/{track}/structure", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = rustycast_cues::Structure)))]
async fn structure(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<rustycast_cues::Structure>> {
    app.blocking(move |a| {
        auth.hears(a, &[id])?;
        a.store.track(id)?;
        ApiResult::Ok(Json(library::deep::view(a, id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Corrections {
    marks: Vec<rustycast_cues::Mark>,
}

/// Replace the track's section corrections. An empty list restores the current detector.
#[utoipa::path(put,path="/tracks/{track}/structure",tag="library",params(("track"=i64,Path)),responses((status=OK,body=rustycast_cues::Structure)))]
async fn correct_structure(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(mut edit): Json<Corrections>,
) -> ApiResult<Json<rustycast_cues::Structure>> {
    change(app, auth, vec![id], "track.sections", id.to_string(), move |a| {
        let duration = a
            .store
            .track(id)?
            .duration
            .ok_or_else(|| ApiError::conflict("the track has not been analyzed yet"))?;
        edit.marks.sort_by(|a, b| a.time.total_cmp(&b.time));
        if edit.marks.len() > 64
            || edit.marks.iter().any(|m| {
                !(0.0..duration).contains(&f64::from(m.time))
                    || m.kind == Some(rustycast_cues::SectionKind::LeadIn)
            })
            || edit.marks.windows(2).any(|p| p[1].time - p[0].time < 0.75)
        {
            return Err(ApiError::invalid(
                "use up to 64 marks within the song, at least 0.75 seconds apart",
            ));
        }
        a.store.mark_sections(id, &edit.marks)?;
        Ok(Json(library::deep::view(a, id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct AnalysisMode {
    deep: bool,
}

/// Start deep analysis or select a cached result. Poll GET while processing is true.
#[utoipa::path(post,path="/tracks/{track}/structure",tag="library",params(("track"=i64,Path)),responses((status=OK,body=rustycast_cues::Structure)))]
async fn select_analysis(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(mode): Json<AnalysisMode>,
) -> ApiResult<Json<rustycast_cues::Structure>> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| {
        auth.owns(a, &[id])?;
        library::deep::select(a, id, mode.deep)?;
        a.library_changed();
        auth.audit(a, "track.analysis_mode", id.to_string());
        ApiResult::Ok(Json(library::deep::view(a, id)?))
    })
    .await
}

/// Runs a change of some tracks and tells everybody about it.
pub(super) async fn change<T: Send + 'static>(
    app: Arc<App>,
    auth: Auth,
    tracks: Vec<i64>,
    action: &'static str,
    detail: String,
    f: impl FnOnce(&App) -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| {
        auth.owns(a, &tracks)?;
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
    change(app, auth, vec![id], "track.tags", id.to_string(), move |a| {
        library::edit_tags(a, id, &edit)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CommentEdit {
    #[serde(default)]
    #[schema(max_length = 2000)]
    comment: String,
}

/// Set or clear the editorial comment of a track. The audio file and the public page stay untouched.
#[utoipa::path(put, path = "/tracks/{track}/comment", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn set_comment(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<CommentEdit>,
) -> ApiResult<Json<Track>> {
    let comment = library::clean_comment(&body.comment)?;
    change(app, auth, vec![id], "track.comment", id.to_string(), move |a| {
        a.store.set_comment(id, &comment)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CommentImport {
    /// CSV content with columns for track ID, artist, title and editorial comment.
    csv: String,
    /// Only preview what would happen without changing the database.
    #[serde(default)]
    dry_run: bool,
    /// Replace existing editorial comments that differ from the CSV.
    #[serde(default)]
    overwrite: bool,
    /// Import valid rows even when other rows fail validation.
    #[serde(default)]
    skip_invalid: bool,
}

/// Preview or import editorial comments from a CSV file.
#[utoipa::path(post, path = "/tracks/comments", tag = "library",
    responses((status = OK, body = library::CommentImportReport)))]
async fn import_comments(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<CommentImport>,
) -> ApiResult<Json<library::CommentImportReport>> {
    auth.need(Role::Manager)?;
    let limit = auth.limit().map(<[i64]>::to_vec);
    if body.dry_run {
        return app
            .blocking(move |a| {
                library::import_comments_csv(
                    &a.store,
                    &body.csv,
                    limit.as_deref(),
                    true,
                    body.overwrite,
                    body.skip_invalid,
                )
                .map(Json)
            })
            .await;
    }
    app.blocking(move |a| {
        let report = library::import_comments_csv(
            &a.store,
            &body.csv,
            limit.as_deref(),
            false,
            body.overwrite,
            body.skip_invalid,
        )?;
        if report.changed > 0 {
            a.library_changed();
            auth.audit(a, "track.comments_import", format!("{} tracks", report.changed));
        }
        ApiResult::Ok(Json(report))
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
    change(app, auth, tracks.clone(), "track.tags", format!("{} tracks", tracks.len()), move |a| {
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
    change(app, auth, vec![id], "track.cue", id.to_string(), move |a| {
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

fn parse_key(text: &str) -> ApiResult<MusicalKey> {
    MusicalKey::parse(text)
        .ok_or_else(|| ApiError::invalid("the key must be a code from 1A to 12B"))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct RhythmEdit {
    /// Beats per minute. `null` returns to the value of the file or the analysis.
    #[schema(minimum = 20, maximum = 300)]
    bpm: Option<f64>,
    /// Camelot code, for example `8A`. `null` returns to the value of the file or the analysis.
    key: Option<String>,
    /// From 1 (very calm) to 10. `null` returns to the value of the analysis.
    #[schema(minimum = 1, maximum = 10)]
    energy: Option<f32>,
}

/// Correct tempo, key and energy by hand. The file stays as it is.
///
/// All values are replaced: a field that is missing means the same as `null`.
#[utoipa::path(put, path = "/tracks/{track}/rhythm", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn set_rhythm(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<RhythmEdit>,
) -> ApiResult<Json<Track>> {
    change(app, auth, vec![id], "track.rhythm", id.to_string(), move |a| {
        if body.bpm.is_some_and(|bpm| !(20.0..=300.0).contains(&bpm)) {
            return Err(ApiError::invalid("the tempo must be between 20 and 300"));
        }
        let bpm = body.bpm.map(|bpm| (bpm * 100.0).round() / 100.0);
        let key = body.key.as_deref().map(parse_key).transpose()?;
        if body.energy.is_some_and(|energy| !(1.0..=10.0).contains(&energy)) {
            return Err(ApiError::invalid("the energy must be between 1 and 10"));
        }
        let energy = body.energy.map(|energy| (energy * 10.0).round() / 10.0);
        a.store.set_rhythm(id, bpm, key, energy)?;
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
    change(app, auth, vec![id], "track.rename", body.name.clone(), move |a| {
        library::rename_track(a, id, &body.name)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}

fn one() -> u32 {
    1
}

#[derive(Deserialize, ToSchema)]
struct NewNames {
    /// In the order of their numbers.
    tracks: Vec<i64>,
    /// Made of `{n}`, `{artist}`, `{title}`, `{album}`, `{year}` and other text, with at least the
    /// number or the title. Without the extension, which stays.
    pattern: String,
    /// The number of the first one.
    #[serde(default = "one")]
    #[schema(default = 1, maximum = 99999)]
    first: u32,
    /// Only tell what would happen.
    #[serde(default)]
    dry_run: bool,
}

/// Rename many files after their tags. Those that cannot be renamed say why and stop no others.
#[utoipa::path(post, path = "/tracks/names", tag = "library",
    responses((status = OK, body = Vec<library::NewName>)))]
async fn rename_many(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewNames>,
) -> ApiResult<Json<Vec<library::NewName>>> {
    let tracks = TrackIds { tracks: body.tracks }.check()?;
    let pattern = library::pattern(&body.pattern)?;
    if body.first > 99_999 {
        return Err(ApiError::invalid("the first number can be up to 99999"));
    }
    let first = body.first as usize;
    if body.dry_run {
        auth.need(Role::Manager)?;
        return app
            .blocking(move |a| {
                auth.owns(a, &tracks)?;
                library::rename_tracks(a, &tracks, &pattern, first, true).map(Json)
            })
            .await;
    }
    let detail = format!("{} tracks: {}", tracks.len(), body.pattern.trim());
    change(app, auth, tracks.clone(), "track.rename", detail, move |a| {
        library::rename_tracks(a, &tracks, &pattern, first, false).map(Json)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct UndoNames {
    /// As `/tracks/names` answered them.
    names: Vec<library::Renamed>,
}

/// Give files back the names they had before renaming many. Those that have changed since then, or
/// whose old name is taken, say why and stop no others.
#[utoipa::path(post, path = "/tracks/names/undo", tag = "library",
    responses((status = OK, body = Vec<library::NewName>)))]
async fn undo_names(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<UndoNames>,
) -> ApiResult<Json<Vec<library::NewName>>> {
    let tracks = TrackIds { tracks: body.names.iter().map(|n| n.track).collect() }.check()?;
    let detail = format!("{} tracks: undo", tracks.len());
    let limit = auth.limit().map(<[i64]>::to_vec);
    // Those that were moved out of the folders of somebody do not stop the others.
    change(app, auth, Vec::new(), "track.rename", detail, move |a| {
        let hidden = match limit {
            Some(stations) => a.store.unusable_tracks(&tracks, &stations, false)?,
            None => Vec::new(),
        };
        Ok(Json(library::undo_names(a, &body.names, &hidden.into_iter().collect())))
    })
    .await
}

/// Loudness over time: one byte per point, spread evenly over the whole track.
#[utoipa::path(get, path = "/tracks/{track}/waveform", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>)))]
async fn waveform(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let data = app
        .blocking(move |a| -> ApiResult<_> {
            auth.hears(a, &[id])?;
            Ok(a.store.waveform(id)?)
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], data).into_response())
}

/// The file itself, for listening in the browser. Supports ranges.
#[utoipa::path(get, path = "/tracks/{track}/audio", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, content_type = "audio/*", body = Vec<u8>)))]
async fn audio(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult<Response> {
    let track = app
        .blocking(move |a| -> ApiResult<_> {
            auth.hears(a, &[id])?;
            Ok(a.store.track(id)?)
        })
        .await?;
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

/// Format and quality, as the file itself tells them.
#[utoipa::path(get, path = "/tracks/{track}/sound", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = SoundInfo)))]
async fn sound(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<SoundInfo>> {
    app.blocking(move |a| {
        auth.hears(a, &[id])?;
        let track = a.store.track(id)?;
        if track.trashed_at.is_some() {
            return Err(ApiError::not_found());
        }
        match SoundInfo::read(&a.config.media_dir.join(&track.path)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(ApiError::not_found()),
            info => Ok(Json(info?)),
        }
    })
    .await
}

/// The cover as JPEG, at most 600 pixels wide.
#[utoipa::path(get, path = "/tracks/{track}/artwork", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, content_type = "image/jpeg", body = Vec<u8>)))]
async fn artwork(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let data = app
        .blocking(move |a| {
            auth.hears(a, &[id])?;
            library::artwork(a, id)
        })
        .await?;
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
    change(app, auth, vec![id], "track.artwork", id.to_string(), move |a| {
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
    change(app, auth, vec![id], "track.artwork", id.to_string(), move |a| {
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
    change(
        app,
        auth,
        tracks.clone(),
        "track.trash",
        format!("{} tracks", tracks.len()),
        move |a| library::trash_tracks(a, &tracks),
    )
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
    change(
        app,
        auth,
        tracks.clone(),
        "track.restore",
        format!("{} tracks", tracks.len()),
        move |a| library::restore_tracks(a, &tracks),
    )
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
    let limit = auth.limit().map(<[i64]>::to_vec);
    change(
        app,
        auth,
        tracks.clone(),
        "track.purge",
        format!("{} tracks", tracks.len()),
        move |a| {
            let mut trashed = a.store.trashed_before(i64::MAX)?;
            if !tracks.is_empty() {
                trashed.retain(|(id, _)| tracks.contains(id));
            } else if let Some(stations) = limit {
                let all: Vec<i64> = trashed.iter().map(|t| t.0).collect();
                let others = a.store.unusable_tracks(&all, &stations, false)?;
                trashed.retain(|(id, _)| !others.contains(id));
            }
            library::purge_tracks(a, &trashed)
        },
    )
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
    let detail = format!("{} tracks → /{}", tracks.len(), body.folder);
    let target = auth.clone();
    change(app, auth, tracks.clone(), "track.move", detail, move |a| {
        target.target(a, &body.folder)?;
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
    change(
        app,
        auth,
        tracks.clone(),
        "track.analyze",
        format!("{} tracks", tracks.len()),
        move |a| {
            a.store.reanalyze(&tracks)?;
            a.analyze.notify();
            Ok(())
        },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Recordings that exist more than once.
#[utoipa::path(get, path = "/duplicates", tag = "library", responses((status = OK, body = Vec<DuplicateGroup>)))]
async fn duplicates(
    State(app): State<Arc<App>>,
    auth: Auth,
) -> ApiResult<Json<Vec<DuplicateGroup>>> {
    app.blocking(move |a| {
        let mut groups = a.store.duplicates()?;
        if let Some(stations) = auth.limit() {
            let all: Vec<i64> = groups.iter().flat_map(|g| &g.tracks).map(|t| t.id).collect();
            let others = a.store.unusable_tracks(&all, stations, false)?;
            for group in &mut groups {
                group.tracks.retain(|t| !others.contains(&t.id));
            }
            groups.retain(|g| g.tracks.len() > 1);
        }
        ApiResult::Ok(Json(groups))
    })
    .await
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
    app.blocking(move |a| -> ApiResult<_> {
        auth.owns(a, &body.tracks)?;
        Ok(a.store.dismiss_duplicates(&body.tracks)?)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/library", tag = "library", responses((status = OK, body = LibraryStats)))]
async fn stats(State(app): State<Arc<App>>, _: Auth) -> ApiResult<Json<LibraryStats>> {
    Ok(Json(app.blocking(|a| a.store.library_stats()).await?))
}

/// How far the analysis of songs is. The WebSocket tells about changes.
#[utoipa::path(get, path = "/library/analysis", tag = "library",
    responses((status = OK, body = AnalysisProgress)))]
async fn analysis(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<AnalysisProgress>> {
    let progress = app.blocking(|a| a.analysis_progress()).await?;
    Ok(Json(progress.visible_to(&auth)))
}

/// Look for changes on the disk now.
#[utoipa::path(post, path = "/library/scan", tag = "library", responses((status = ACCEPTED)))]
async fn scan(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.scan.notify();
    Ok(StatusCode::ACCEPTED)
}
