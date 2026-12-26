use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use rustycast_store::{Folder, Role};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::App;
use crate::error::ApiResult;
use crate::http::auth::Auth;
use crate::library::{self, NewUpload, UploadState};

/// Largest piece of an upload.
const PIECE: usize = 32 << 20;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(folders, create_folder))
        .routes(routes!(rename_folder))
        .routes(routes!(delete_folder))
        .routes(routes!(begin_upload))
        .routes(routes!(upload_state, cancel_upload))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(continue_upload))
                .layer(DefaultBodyLimit::max(PIECE)),
        )
}

/// All folders, including empty ones.
#[utoipa::path(get, path = "/folders", tag = "files", responses((status = OK, body = Vec<Folder>)))]
async fn folders(State(app): State<Arc<App>>, _: Auth) -> ApiResult<Json<Vec<Folder>>> {
    app.blocking(|a| {
        let mut all: BTreeMap<String, i64> =
            library::list_folders(a)?.into_iter().map(|f| (f, 0)).collect();
        all.extend(a.store.folders()?.into_iter().map(|f| (f.path, f.tracks)));
        let mut all: Vec<Folder> =
            all.into_iter().map(|(path, tracks)| Folder { path, tracks }).collect();
        all.sort_by_cached_key(|f| f.path.to_lowercase());
        ApiResult::Ok(Json(all))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct FolderPath {
    path: String,
}

#[utoipa::path(post, path = "/folders", tag = "files", responses((status = NO_CONTENT)))]
async fn create_folder(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<FolderPath>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| library::create_folder(a, &body.path)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
struct RenameFolder {
    from: String,
    to: String,
}

/// Rename or move a folder with everything in it.
#[utoipa::path(post, path = "/folders/rename", tag = "files", responses((status = NO_CONTENT)))]
async fn rename_folder(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<RenameFolder>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| {
        library::rename_folder(a, &body.from, &body.to)?;
        auth.audit(a, "folder.rename", format!("{} to {}", body.from, body.to));
        a.library_changed();
        ApiResult::Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete an empty folder.
#[utoipa::path(post, path = "/folders/delete", tag = "files", responses((status = NO_CONTENT)))]
async fn delete_folder(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<FolderPath>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| library::delete_folder(a, &body.path)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Announce an upload. The file is then sent in pieces of up to 32 MB.
#[utoipa::path(post, path = "/uploads", tag = "files", responses((status = CREATED, body = UploadState)))]
async fn begin_upload(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewUpload>,
) -> ApiResult<(StatusCode, Json<UploadState>)> {
    auth.need(Role::Manager)?;
    let state = app.blocking(move |a| library::begin_upload(a, body)).await?;
    Ok((StatusCode::CREATED, Json(state)))
}

/// How much has arrived, to continue after an interruption.
#[utoipa::path(get, path = "/uploads/{upload}", tag = "files", params(("upload" = String, Path)),
    responses((status = OK, body = UploadState)))]
async fn upload_state(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<UploadState>> {
    auth.need(Role::Manager)?;
    Ok(Json(app.blocking(move |a| library::upload_state(a, &id)).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Offset {
    /// Position of this piece in the file.
    offset: u64,
}

/// Send the next piece. The last one adds the track to the library.
#[utoipa::path(patch, path = "/uploads/{upload}", tag = "files", params(("upload" = String, Path), Offset),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = OK, body = UploadState)))]
async fn continue_upload(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<String>,
    Query(q): Query<Offset>,
    data: Bytes,
) -> ApiResult<Json<UploadState>> {
    auth.need(Role::Manager)?;
    Ok(Json(app.blocking(move |a| library::continue_upload(a, &id, q.offset, &data)).await?))
}

#[utoipa::path(delete, path = "/uploads/{upload}", tag = "files", params(("upload" = String, Path)),
    responses((status = NO_CONTENT)))]
async fn cancel_upload(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| library::cancel_upload(a, &id)).await?;
    Ok(StatusCode::NO_CONTENT)
}
