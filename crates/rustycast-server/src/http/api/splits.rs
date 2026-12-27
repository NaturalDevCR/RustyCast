//! Cutting long recordings into songs.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustycast_store::Role;
use serde::Deserialize;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::splits::{self, NewTrackSplit, SplitChange, SplitDetect, SplitList, SplitView};

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(create))
        .routes(routes!(list))
        .routes(routes!(get, change, discard))
        .routes(routes!(detect))
        .routes(routes!(apply))
        .routes(routes!(retry))
        .routes(routes!(levels))
        .routes(routes!(audio))
}

async fn answer<T: Send + 'static>(
    app: Arc<App>,
    auth: Auth,
    f: impl FnOnce(&Arc<App>, &Auth) -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| f(a, &auth)).await
}

/// Look for the songs in a file of the library. If somebody has begun already, gives what there is.
/// Without FFmpeg, answers with the code `ffmpeg_missing`.
#[utoipa::path(post, path = "/tracks/{track}/split", tag = "splits",
    params(("track" = i64, Path)),
    responses((status = CREATED, body = SplitView), (status = OK, body = SplitView)))]
async fn create(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(track): Path<i64>,
    Json(body): Json<NewTrackSplit>,
) -> ApiResult<(StatusCode, Json<SplitView>)> {
    let (split, new) =
        answer(app, auth, move |a, auth| splits::create(a, auth, track, body)).await?;
    Ok((if new { StatusCode::CREATED } else { StatusCode::OK }, Json(split)))
}

/// All recordings that wait or are being split, and the last ones that are finished.
#[utoipa::path(get, path = "/splits", tag = "splits",
    responses((status = OK, body = SplitList)))]
async fn list(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<SplitList>> {
    answer(app, auth, |a, auth| splits::list(a, auth).map(Json)).await
}

/// One recording with its parts.
#[utoipa::path(get, path = "/splits/{split}", tag = "splits", params(("split" = i64, Path)),
    responses((status = OK, body = SplitView)))]
async fn get(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<SplitView>> {
    answer(app, auth, move |a, auth| splits::get(a, auth, id).map(Json)).await
}

/// Change the parts, or what the songs have in common. Answers with the code `split_changed` if
/// somebody else has changed something since `version`.
#[utoipa::path(patch, path = "/splits/{split}", tag = "splits", params(("split" = i64, Path)),
    responses((status = OK, body = SplitView)))]
async fn change(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<SplitChange>,
) -> ApiResult<Json<SplitView>> {
    answer(app, auth, move |a, auth| splits::change(a, auth, id, body).map(Json)).await
}

/// Give it up. A file of the library stays as it is, a downloaded recording is deleted.
#[utoipa::path(delete, path = "/splits/{split}", tag = "splits", params(("split" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn discard(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    answer(app, auth, move |a, auth| splits::discard(a, auth, id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Look for the parts in another way. Replaces the parts.
#[utoipa::path(post, path = "/splits/{split}/detect", tag = "splits",
    params(("split" = i64, Path)), responses((status = OK, body = SplitView)))]
async fn detect(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<SplitDetect>,
) -> ApiResult<Json<SplitView>> {
    answer(app, auth, move |a, auth| splits::detect(a, auth, id, body).map(Json)).await
}

#[derive(Deserialize, ToSchema)]
struct SplitVersion {
    version: i64,
}

/// Cut the selected parts and put them into the library.
#[utoipa::path(post, path = "/splits/{split}/apply", tag = "splits",
    params(("split" = i64, Path)), responses((status = OK, body = SplitView)))]
async fn apply(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<SplitVersion>,
) -> ApiResult<Json<SplitView>> {
    answer(app, auth, move |a, auth| splits::apply(a, auth, id, body.version).map(Json)).await
}

/// Try again what failed. Songs that were saved already are not made again.
#[utoipa::path(post, path = "/splits/{split}/retry", tag = "splits",
    params(("split" = i64, Path)), responses((status = OK, body = SplitView)))]
async fn retry(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<SplitView>> {
    answer(app, auth, move |a, auth| splits::retry(a, auth, id).map(Json)).await
}

/// How loud the recording is: one byte for every 100 ms, which stands for `value / 2 - 100` LUFS.
#[utoipa::path(get, path = "/splits/{split}/levels", tag = "splits",
    params(("split" = i64, Path)),
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>)))]
async fn levels(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let levels = answer(app, auth, move |a, auth| splits::levels(a, auth, id)).await?;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (header::CACHE_CONTROL, "private, no-cache"),
    ];
    Ok((headers, levels).into_response())
}

/// The whole recording, also in ranges.
#[utoipa::path(get, path = "/splits/{split}/audio", tag = "splits",
    params(("split" = i64, Path)),
    responses((status = OK, content_type = "audio/*", body = Vec<u8>)))]
async fn audio(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult<Response> {
    let file = answer(app, auth, move |a, auth| splits::audio(a, auth, id)).await?;
    let file = ServeFile::new(file).oneshot(request).await.map_err(ApiError::internal)?;
    let mut response = file.into_response();
    let cache = HeaderValue::from_static("private, no-cache");
    response.headers_mut().insert(header::CACHE_CONTROL, cache);
    Ok(response)
}
