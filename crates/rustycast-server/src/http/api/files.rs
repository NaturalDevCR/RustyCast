use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use rustycast_store::{Folder, FolderConnections, Role, TrackConnections};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::library::{self, NewUpload, UploadState};

/// Largest piece of an upload.
const PIECE: usize = 32 << 20;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(folders, create_folder))
        .routes(routes!(rename_folder))
        .routes(routes!(delete_folder))
        .routes(routes!(limit_folder))
        .routes(routes!(connections))
        .routes(routes!(begin_upload))
        .routes(routes!(upload_state, cancel_upload))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(continue_upload))
                .layer(DefaultBodyLimit::max(PIECE)),
        )
}

/// All folders, including empty ones.
#[utoipa::path(get, path = "/folders", tag = "files", params(ForStation), responses((status = OK, body = Vec<Folder>)))]
async fn folders(
    State(app): State<Arc<App>>,
    auth: Auth,
    Query(q): Query<ForStation>,
) -> ApiResult<Json<Vec<Folder>>> {
    app.blocking(move |a| {
        let mut all: BTreeMap<String, (i64, f64)> =
            library::list_folders(a)?.into_iter().map(|f| (f, (0, 0.0))).collect();
        all.extend(a.store.track_folders()?);
        all.entry(String::new()).or_default();
        let mut rules = a.store.folder_rules()?;
        all.retain(|path, _| {
            auth.limit().is_none_or(|s| rules.allow(path, s))
                && q.station.is_none_or(|s| rules.allow(path, &[s]))
        });
        let mut all: Vec<Folder> = all
            .into_iter()
            .map(|(path, (tracks, seconds))| Folder {
                stations: rules.0.remove(&path),
                path,
                tracks,
                seconds,
            })
            .collect();
        // Folders come right before those inside.
        all.sort_by_cached_key(|f| f.path.to_lowercase().replace('/', "\0"));
        ApiResult::Ok(Json(all))
    })
    .await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ForStation {
    /// Only folders that this station may use.
    station: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
struct Entries {
    #[serde(default)]
    tracks: Vec<i64>,
    #[serde(default)]
    folders: Vec<String>,
}

#[derive(Serialize, ToSchema)]
struct Connections {
    tracks: Vec<TrackConnections>,
    folders: Vec<FolderConnections>,
}

/// The playlists that songs and folders belong to, and why.
///
/// Leaves out what the login may not see. Up to 10000 entries at once.
#[utoipa::path(post, path = "/library/playlists", tag = "files", responses((status = OK, body = Connections)))]
async fn connections(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(mut body): Json<Entries>,
) -> ApiResult<Json<Connections>> {
    if body.tracks.len() + body.folders.len() > 10_000 {
        return Err(ApiError::invalid("at most 10000 entries at once"));
    }
    app.blocking(move |a| {
        let stations = auth.limit();
        if let Some(s) = stations {
            let hidden: HashSet<i64> =
                a.store.unusable_tracks(&body.tracks, s, true)?.into_iter().collect();
            body.tracks.retain(|t| !hidden.contains(t));
            let rules = a.store.folder_rules()?;
            body.folders.retain(|f| rules.allow(f, s));
        }
        ApiResult::Ok(Json(Connections {
            tracks: a.store.track_playlists(&body.tracks, stations)?,
            folders: a.store.folder_playlists(&body.folders, stations)?,
        }))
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
    app.blocking(move |a| {
        auth.target(a, &body.path)?;
        library::create_folder(a, &body.path)
    })
    .await?;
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
        auth.folder(a, &body.from)?;
        auth.target(a, &body.to)?;
        library::rename_folder(a, &body.from, &body.to)?;
        auth.audit(a, "folder.rename", format!("{} → {}", body.from, body.to));
        a.library_changed();
        ApiResult::Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
struct DeleteFolder {
    path: String,
    /// Move the tracks inside to the trash. Otherwise the folder must be empty.
    #[serde(default)]
    tracks: bool,
}

#[utoipa::path(post, path = "/folders/delete", tag = "files", responses((status = NO_CONTENT)))]
async fn delete_folder(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<DeleteFolder>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    app.blocking(move |a| {
        auth.folder(a, &body.path)?;
        let result = library::delete_folder(a, &body.path, body.tracks);
        a.library_changed();
        if result.is_ok() {
            auth.audit(a, "folder.delete", &body.path);
        }
        result
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
struct FolderLimit {
    path: String,
    /// The only stations that may use the folder and those inside. `null` shares it with all.
    stations: Option<Vec<i64>>,
}

/// Choose which stations may use a folder. Needs an account for all stations.
#[utoipa::path(put, path = "/folders/stations", tag = "files", responses((status = NO_CONTENT)))]
async fn limit_folder(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<FolderLimit>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    if auth.limit().is_some() {
        return Err(ApiError::forbidden());
    }
    app.blocking(move |a| {
        let path = library::clean_path(&body.path)?;
        if path.is_empty() {
            return Err(ApiError::invalid("the main folder is always shared"));
        }
        if !a.config.media_dir.join(&path).is_dir() {
            return Err(ApiError::not_found());
        }
        if body.stations.iter().flatten().any(|s| a.live(*s).is_none()) {
            return Err(ApiError::invalid("there is no such station"));
        }
        a.store.set_folder_stations(&path, body.stations.as_deref())?;
        auth.audit(a, "folder.stations", &path);
        a.library_changed();
        Ok(())
    })
    .await?;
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
    let state = app
        .blocking(move |a| {
            auth.target(a, &body.folder)?;
            library::begin_upload(a, body)
        })
        .await?;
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
