//! Management is admin-only. Library permissions also apply to bulk analysis.
use crate::{
    app::{App, lock},
    error::{ApiError, ApiResult},
    http::auth::Auth,
    library::deep::{self, Action, DeepSettings, DeepStatus},
};
use axum::{Json, extract::State, http::StatusCode};
use rustycast_store::Role;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(deep_status, deep_settings, deep_action))
        .routes(routes!(queue_status, queue_deep))
}

#[utoipa::path(get,path="/modules/deep",tag="modules",responses((status=OK,body=DeepStatus)))]
async fn deep_status(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<DeepStatus>> {
    auth.need(Role::Admin)?;
    app.blocking(|app| deep::status(app).map(Json)).await
}

#[utoipa::path(patch,path="/modules/deep",tag="modules",responses((status=OK,body=DeepStatus)))]
async fn deep_settings(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(settings): Json<DeepSettings>,
) -> ApiResult<Json<DeepStatus>> {
    auth.need(Role::Admin)?;
    app.blocking(move |app| {
        deep::configure(app, settings)?;
        auth.audit(app, "module.deep.settings", "");
        deep::status(app).map(Json)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DeepCommand {
    action: Action,
}

#[utoipa::path(post,path="/modules/deep",tag="modules",responses((status=ACCEPTED,body=DeepStatus)))]
async fn deep_action(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(cmd): Json<DeepCommand>,
) -> ApiResult<(StatusCode, Json<DeepStatus>)> {
    auth.need(Role::Admin)?;
    app.blocking(move |app| {
        deep::launch(app, cmd.action)?;
        auth.audit(app, cmd.action.audit(), "");
        ApiResult::Ok((StatusCode::ACCEPTED, Json(deep::status(app)?)))
    })
    .await
}

#[derive(Serialize, ToSchema)]
struct DeepQueue {
    ready: bool,
    queued: usize,
    running: Option<i64>,
    current: Option<rustycast_store::DeepTrack>,
    jobs: Vec<deep::DeepJob>,
}

#[utoipa::path(get,path="/modules/deep/queue",tag="modules",responses((status=OK,body=DeepQueue)))]
async fn queue_status(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<DeepQueue>> {
    auth.need(Role::Manager)?;
    app.blocking(move |app| {
        let state = lock(&app.deep);
        let jobs = state.jobs(app, auth.limit())?;
        ApiResult::Ok(Json(DeepQueue {
            ready: state.ready(app),
            running: jobs.first().map(|j| j.id),
            current: jobs.first().map(|j| j.track.clone()),
            jobs,
            queued: app.store.deep_pending(state.ids())?,
        }))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DeepSelection {
    tracks: Option<Vec<i64>>,
    folder: Option<String>,
    all: Option<bool>,
}
#[derive(Serialize, ToSchema)]
struct DeepAdded {
    added: usize,
}

#[utoipa::path(post,path="/modules/deep/queue",tag="modules",responses((status=OK,body=DeepAdded)))]
async fn queue_deep(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<DeepSelection>,
) -> ApiResult<Json<DeepAdded>> {
    auth.need(Role::Manager)?;
    app.blocking(move |app| {
        let tracks = body.tracks.as_deref();
        let folder = body.folder.as_deref();
        match (tracks, folder, body.all) {
            (Some(ids), None, None) if (1..=10_000).contains(&ids.len()) => auth.owns(app, ids)?,
            (None, Some(path), None) if !path.is_empty() => auth.folder(app, path)?,
            (None, None, Some(true)) => {
                if auth.limit().is_some() {
                    return Err(ApiError::forbidden());
                }
            }
            _ => return Err(ApiError::invalid("select tracks, a folder or the entire library")),
        }
        let added = deep::enqueue(app, tracks, folder)?;
        auth.audit(app, "module.deep.queue", added.to_string());
        Ok(Json(DeepAdded { added }))
    })
    .await
}
