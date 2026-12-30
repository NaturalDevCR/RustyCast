//! The Linux installer provides a local socket. The job outlives either radio server.
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustycast_store::Role;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new().routes(routes!(migration))
}

/// Use a private IPv4 address with a pairing code, or an HTTPS origin with admin credentials.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum MigrationRequest {
    Status,
    Offer,
    Prepare { address: String, code: String, minutes: Option<u16> },
    Schedule { minutes: u16 },
    Refresh,
    ActivatePrepared { address: String, replace: bool },
    Unpair,
    Discard,
    Probe { address: String, credential: String, method: LoginMethod, name: Option<String> },
    Pull { address: String, code: String, replace: bool },
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum LoginMethod {
    Code,
    Key,
    Password,
}

#[derive(Serialize, Deserialize, ToSchema, Default)]
#[serde(default)]
struct MigrationStatus {
    phase: String,
    address: Option<String>,
    code: Option<String>,
    bytes: Option<u64>,
    total: Option<u64>,
    rollback: Option<String>,
    error: Option<String>,
    sync_peer: Option<String>,
    sync_source: Option<bool>,
    minutes: Option<u16>,
    last_sync: Option<i64>,
    next_sync: Option<i64>,
    sync_error: Option<String>,
    database_bytes: Option<u64>,
    database_at: Option<i64>,
}

#[cfg(unix)]
fn command(request: &MigrationRequest) -> ApiResult<MigrationStatus> {
    use std::io::{BufReader, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let mut stream = UnixStream::connect("/run/rustycast-migrate.sock")
        .map_err(|_| ApiError::invalid("Linux migration helper unavailable"))?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    // An older local helper interprets "pull" as permission to stop the source.
    // Keep the HTTP API compatible, but make old helpers reject the new operation.
    let mut message = serde_json::to_value(request).map_err(ApiError::internal)?;
    if matches!(request, MigrationRequest::Pull { .. }) {
        message["action"] = "activate".into();
    }
    let mut body = serde_json::to_vec(&message).map_err(ApiError::internal)?;
    if body.len() > 8192 {
        return Err(ApiError::invalid("migration request too long"));
    }
    body.push(b'\n');
    stream.write_all(&body)?;
    // The helper can stay alive during a transfer. Read exactly one JSON response.
    let mut answers = serde_json::Deserializer::from_reader(BufReader::new(stream.take(16384)))
        .into_iter::<MigrationStatus>();
    answers
        .next()
        .ok_or_else(|| ApiError::invalid("migration helper did not reply"))?
        .map_err(ApiError::internal)
}

#[cfg(not(unix))]
fn command(_: &MigrationRequest) -> ApiResult<MigrationStatus> {
    Err(ApiError::invalid("Linux migration helper unavailable"))
}

/// Prepare a one-time export, preview an incoming migration, or replace this installation.
#[utoipa::path(post, path = "/migration", tag = "administration", responses((status = OK, body = MigrationStatus)))]
async fn migration(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<MigrationRequest>,
) -> ApiResult<Response> {
    auth.need(Role::Admin)?;
    let action = match &body {
        MigrationRequest::Status => None,
        MigrationRequest::Schedule { .. } => Some("migration.schedule"),
        MigrationRequest::Refresh => Some("migration.refresh"),
        MigrationRequest::Unpair => Some("migration.unpair"),
        MigrationRequest::Prepare { .. } => Some("migration.prepare"),
        MigrationRequest::Discard => Some("migration.discard"),
        MigrationRequest::Offer => Some("migration.offer"),
        MigrationRequest::Probe { .. } => Some("migration.probe"),
        MigrationRequest::ActivatePrepared { replace: false, .. }
        | MigrationRequest::Pull { replace: false, .. } => {
            return Err(ApiError::invalid("confirm replacement first"));
        }
        MigrationRequest::ActivatePrepared { .. } | MigrationRequest::Pull { .. } => {
            Some("migration.pull")
        }
    };
    if app.config.data_dir != std::path::Path::new("/var/lib/rustycast")
        || !std::path::Path::new("/run/rustycast-migrate.sock").exists()
    {
        if action.is_some() {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "migration_unavailable",
                "Linux migration helper unavailable",
            ));
        }
        return Ok(Json(MigrationStatus { phase: "unavailable".into(), ..Default::default() })
            .into_response());
    }
    if let Some(action) = action {
        app.blocking(move |a| -> ApiResult<_> {
            auth.audit(a, action, "");
            Ok(())
        })
        .await?;
    }
    let result =
        tokio::task::spawn_blocking(move || command(&body)).await.map_err(ApiError::internal)??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response())
}
