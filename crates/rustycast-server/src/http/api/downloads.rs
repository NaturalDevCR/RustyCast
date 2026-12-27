//! Downloading music, with the download module.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rustycast_store::{Batch, DownloadView, Role, Which};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::App;
use crate::downloads::{self, Answer, DownloadList, NewDownload, Preview};
use crate::error::ApiResult;
use crate::http::auth::Auth;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(preview))
        .routes(routes!(list, create))
        .routes(routes!(pause))
        .routes(routes!(resume))
        .routes(routes!(cancel))
        .routes(routes!(retry))
        .routes(routes!(choose))
        .routes(routes!(cancel_batch))
        .routes(routes!(retry_batch))
}

#[derive(Deserialize, ToSchema)]
struct Wanted {
    /// A link to a song, an album or a playlist, or words to look for.
    text: String,
}

/// Find out what a link leads to, or look for songs. Can take up to a minute. Without a module that
/// is ready, all these routes answer with the code `module_not_installed`.
#[utoipa::path(post, path = "/downloads/preview", tag = "downloads",
    responses((status = OK, body = Preview)))]
async fn preview(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<Wanted>,
) -> ApiResult<Json<Preview>> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| downloads::preview(a, &auth, &body.text).map(Json)).await
}

#[derive(Deserialize, IntoParams)]
#[serde(default)]
#[into_params(parameter_in = Query)]
struct Page {
    #[param(inline)]
    view: DownloadView,
    /// At most 500.
    limit: u32,
    offset: u32,
}

impl Default for Page {
    fn default() -> Self {
        Self { view: DownloadView::default(), limit: 100, offset: 0 }
    }
}

/// The downloads in folders that you may use.
#[utoipa::path(get, path = "/downloads", tag = "downloads", params(Page),
    responses((status = OK, body = DownloadList)))]
async fn list(
    State(app): State<Arc<App>>,
    auth: Auth,
    Query(page): Query<Page>,
) -> ApiResult<Json<DownloadList>> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| downloads::list(a, &auth, page.view, page.limit, page.offset).map(Json))
        .await
}

/// Download songs of a preview.
#[utoipa::path(post, path = "/downloads", tag = "downloads",
    responses((status = CREATED, body = Batch)))]
async fn create(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewDownload>,
) -> ApiResult<(StatusCode, Json<Batch>)> {
    auth.need(Role::Manager)?;
    let batch = app.blocking(move |a| downloads::create(a, &auth, body)).await?;
    Ok((StatusCode::CREATED, Json(batch)))
}

/// Something that needs no answer.
async fn change(
    app: Arc<App>,
    auth: Auth,
    f: impl FnOnce(&Arc<App>, &Auth) -> ApiResult<()> + Send + 'static,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| f(a, &auth)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Start no more downloads. Those that have begun go on.
#[utoipa::path(post, path = "/downloads/pause", tag = "downloads",
    responses((status = NO_CONTENT)))]
async fn pause(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<StatusCode> {
    change(app, auth, |a, _| downloads::pause(a)).await
}

/// Go on, also with a site that wanted no more requests for a while.
#[utoipa::path(post, path = "/downloads/resume", tag = "downloads",
    responses((status = NO_CONTENT)))]
async fn resume(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<StatusCode> {
    change(app, auth, |a, _| downloads::resume(a)).await
}

#[utoipa::path(post, path = "/downloads/{download}/cancel", tag = "downloads",
    params(("download" = i64, Path)), responses((status = NO_CONTENT)))]
async fn cancel(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    change(app, auth, move |a, auth| downloads::cancel(a, auth, Which::One(id), None)).await
}

/// Try again what failed or was cancelled.
#[utoipa::path(post, path = "/downloads/{download}/retry", tag = "downloads",
    params(("download" = i64, Path)), responses((status = NO_CONTENT)))]
async fn retry(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    change(app, auth, move |a, auth| downloads::retry(a, auth, Which::One(id))).await
}

/// Say which song of YouTube is meant, for a song of Spotify or Deezer that waits for that or that
/// failed.
#[utoipa::path(post, path = "/downloads/{download}/choose", tag = "downloads",
    params(("download" = i64, Path)), responses((status = NO_CONTENT)))]
async fn choose(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Answer>,
) -> ApiResult<StatusCode> {
    change(app, auth, move |a, auth| downloads::choose(a, auth, id, body)).await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Part {
    /// Only what is in the queue, or only what waits for a choice. Otherwise both.
    #[param(inline)]
    view: Option<DownloadView>,
}

/// Cancel all of a group that is not over.
#[utoipa::path(post, path = "/downloads/batches/{batch}/cancel", tag = "downloads",
    params(("batch" = i64, Path), Part), responses((status = NO_CONTENT)))]
async fn cancel_batch(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(part): Query<Part>,
) -> ApiResult<StatusCode> {
    change(app, auth, move |a, auth| downloads::cancel(a, auth, Which::Batch(id), part.view)).await
}

/// Try again all of a group that failed.
#[utoipa::path(post, path = "/downloads/batches/{batch}/retry", tag = "downloads",
    params(("batch" = i64, Path)), responses((status = NO_CONTENT)))]
async fn retry_batch(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    change(app, auth, move |a, auth| downloads::retry(a, auth, Which::Batch(id))).await
}
