use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustycast_store::{ApiKey, AuditEntry, Role, User, Webhook, WebhookEvent};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::access::{GeoIpInfo, Verdict};
use crate::app::{Active, Alert, App, Event, ServerSettings, random_token};
use crate::backup::{self, BackupInfo};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::{Auth, hash_password, new_api_key, valid_name};
use crate::http::events::visible_alerts;
use crate::system::{self, SystemInfo};
use crate::{geoip, webhooks};

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(users, create_user))
        .routes(routes!(update_user, delete_user))
        .routes(routes!(api_keys, create_api_key))
        .routes(routes!(delete_api_key))
        .routes(routes!(list_webhooks, create_webhook))
        .routes(routes!(update_webhook, delete_webhook))
        .routes(routes!(test_webhook))
        .routes(routes!(settings, update_settings))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(geoip_status, geoip_upload))
                .layer(DefaultBodyLimit::max(200 << 20)),
        )
        .routes(routes!(geoip_download))
        .routes(routes!(audit))
        .routes(routes!(backups, create_backup))
        .routes(routes!(download_backup, delete_backup))
        .routes(routes!(system_info))
        .routes(routes!(alerts))
        .routes(routes!(dismiss_alert))
}

/// An administrator always has access to all stations.
fn check_stations(
    app: &App,
    role: Role,
    stations: Option<Vec<i64>>,
) -> ApiResult<Option<Vec<i64>>> {
    if role == Role::Admin {
        return Ok(None);
    }
    if stations.iter().flatten().any(|s| app.live(*s).is_none()) {
        return Err(ApiError::invalid("one of the stations does not exist"));
    }
    Ok(stations)
}

#[utoipa::path(get, path = "/users", tag = "administration", responses((status = OK, body = Vec<User>)))]
async fn users(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<Vec<User>>> {
    auth.need(Role::Admin)?;
    Ok(Json(app.blocking(|a| a.store.users()).await?))
}

#[derive(Deserialize, ToSchema)]
struct NewUser {
    name: String,
    password: String,
    role: Role,
    /// `null` means all stations.
    stations: Option<Vec<i64>>,
}

#[utoipa::path(post, path = "/users", tag = "administration", responses((status = CREATED, body = User)))]
async fn create_user(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewUser>,
) -> ApiResult<(StatusCode, Json<User>)> {
    auth.need(Role::Admin)?;
    let name = valid_name(&body.name)?.to_owned();
    let stations = check_stations(&app, body.role, body.stations)?;
    let user = app
        .blocking(move |a| -> ApiResult<_> {
            let user = a.store.create_user(
                &name,
                &hash_password(&body.password)?,
                body.role,
                &stations,
            )?;
            auth.audit(a, "user.create", &name);
            Ok(user)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(user)))
}

#[derive(Deserialize, ToSchema)]
struct UserUpdate {
    name: String,
    role: Role,
    stations: Option<Vec<i64>>,
    /// Only if it should change. Ends all sessions of the user.
    password: Option<String>,
}

#[utoipa::path(put, path = "/users/{user}", tag = "administration", params(("user" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn update_user(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<UserUpdate>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Admin)?;
    let name = valid_name(&body.name)?.to_owned();
    let stations = check_stations(&app, body.role, body.stations)?;
    app.blocking(move |a| -> ApiResult<_> {
        let password =
            body.password.filter(|p| !p.is_empty()).map(|p| hash_password(&p)).transpose()?;
        a.store.update_user(id, &name, body.role, &stations)?;
        if let Some(hash) = password {
            a.store.set_password(id, &hash)?;
        }
        auth.audit(a, "user.update", &name);
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/users/{user}", tag = "administration", params(("user" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn delete_user(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| -> ApiResult<_> {
        a.store.delete_user(id)?;
        auth.audit(a, "user.delete", id.to_string());
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api-keys", tag = "administration", responses((status = OK, body = Vec<ApiKey>)))]
async fn api_keys(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<Vec<ApiKey>>> {
    auth.need(Role::Admin)?;
    Ok(Json(app.blocking(|a| a.store.api_keys()).await?))
}

#[derive(Deserialize, ToSchema)]
struct NewApiKey {
    name: String,
    role: Role,
    stations: Option<Vec<i64>>,
}

#[derive(Serialize, ToSchema)]
struct CreatedApiKey {
    /// Shown only once.
    key: String,
    info: ApiKey,
}

/// Create a key for a program, for example Home Assistant.
#[utoipa::path(post, path = "/api-keys", tag = "administration", responses((status = CREATED, body = CreatedApiKey)))]
async fn create_api_key(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewApiKey>,
) -> ApiResult<(StatusCode, Json<CreatedApiKey>)> {
    auth.need(Role::Admin)?;
    let name = valid_name(&body.name)?.to_owned();
    let stations = check_stations(&app, body.role, body.stations)?;
    let (key, hash, hint) = new_api_key();
    let info = app
        .blocking(move |a| -> ApiResult<_> {
            let info = a.store.create_api_key(&name, &hash, &hint, body.role, &stations)?;
            auth.audit(a, "api_key.create", &name);
            Ok(info)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(CreatedApiKey { key, info })))
}

#[utoipa::path(delete, path = "/api-keys/{key}", tag = "administration", params(("key" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn delete_api_key(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| -> ApiResult<_> {
        a.store.delete_api_key(id)?;
        auth.audit(a, "api_key.delete", id.to_string());
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/webhooks", tag = "administration", responses((status = OK, body = Vec<Webhook>)))]
async fn list_webhooks(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<Vec<Webhook>>> {
    auth.need(Role::Admin)?;
    Ok(Json(app.blocking(|a| a.store.webhooks()).await?))
}

#[derive(Deserialize, ToSchema)]
struct WebhookBody {
    name: String,
    url: String,
    events: Vec<WebhookEvent>,
    #[serde(default = "enabled")]
    enabled: bool,
}

fn enabled() -> bool {
    true
}

impl WebhookBody {
    fn check(&self) -> ApiResult<()> {
        valid_name(&self.name)?;
        let uri: axum::http::Uri =
            self.url.parse().map_err(|_| ApiError::invalid("this is not a URL"))?;
        if !matches!(uri.scheme_str(), Some("http" | "https")) || uri.host().is_none() {
            return Err(ApiError::invalid("webhooks need an http or https address"));
        }
        if self.events.is_empty() {
            return Err(ApiError::invalid("choose at least one event"));
        }
        Ok(())
    }
}

#[utoipa::path(post, path = "/webhooks", tag = "administration", responses((status = CREATED, body = Webhook)))]
async fn create_webhook(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<WebhookBody>,
) -> ApiResult<(StatusCode, Json<Webhook>)> {
    auth.need(Role::Admin)?;
    body.check()?;
    let hook = app
        .blocking(move |a| -> ApiResult<_> {
            let name = body.name.trim();
            let hook = a.store.create_webhook(name, &body.url, &random_token(), &body.events)?;
            auth.audit(a, "webhook.create", name);
            Ok(hook)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(hook)))
}

#[utoipa::path(put, path = "/webhooks/{webhook}", tag = "administration", params(("webhook" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn update_webhook(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<WebhookBody>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Admin)?;
    body.check()?;
    app.blocking(move |a| -> ApiResult<_> {
        a.store.update_webhook(id, body.name.trim(), &body.url, &body.events, body.enabled)?;
        auth.audit(a, "webhook.update", body.name.trim());
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/webhooks/{webhook}", tag = "administration", params(("webhook" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn delete_webhook(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| -> ApiResult<_> {
        a.store.delete_webhook(id)?;
        auth.audit(a, "webhook.delete", id.to_string());
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
struct TestResult {
    ok: bool,
    /// Status of the answer, or the reason why there was none.
    status: String,
}

/// Send an example and wait for the result.
#[utoipa::path(post, path = "/webhooks/{webhook}/test", tag = "administration", params(("webhook" = i64, Path)),
    responses((status = OK, body = TestResult)))]
async fn test_webhook(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<TestResult>> {
    auth.need(Role::Admin)?;
    let result = app.blocking(move |a| webhooks::test(a, id)).await?;
    Ok(Json(TestResult { ok: result.is_ok(), status: result.unwrap_or_else(|e| e) }))
}

#[utoipa::path(get, path = "/settings", tag = "administration", responses((status = OK, body = ServerSettings)))]
async fn settings(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<ServerSettings>> {
    auth.need(Role::Admin)?;
    Ok(Json(app.active().settings.clone()))
}

/// Change the settings of the server. Rules that would lock out the sender are refused.
#[utoipa::path(put, path = "/settings", tag = "administration", responses((status = OK, body = ServerSettings)))]
async fn update_settings(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<ServerSettings>,
) -> ApiResult<Json<ServerSettings>> {
    auth.need(Role::Admin)?;
    let active = Active::new(body).map_err(ApiError::invalid)?;
    if active.panel.check(auth.ip, &app.geo) != Verdict::Allowed {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "lockout",
            format!("these rules would lock you out: your address is {}", auth.ip),
        ));
    }
    let settings = active.settings.clone();
    let stored = settings.clone();
    app.blocking(move |a| -> ApiResult<_> {
        a.store.set_setting("server", &stored)?;
        a.set_active(active);
        a.clear_alert("proxy");
        a.check_geoip();
        auth.audit(a, "settings.update", "");
        // Addresses may have changed.
        a.lives().iter().for_each(|l| l.announce());
        a.emit(Event::Server { name: stored.name });
        Ok(())
    })
    .await?;
    Ok(Json(settings))
}

#[derive(Serialize, ToSchema)]
struct GeoIpStatus {
    /// `null` if there is no database.
    database: Option<GeoIpInfo>,
}

/// The database that tells the country of an address.
#[utoipa::path(get, path = "/geoip", tag = "administration", responses((status = OK, body = GeoIpStatus)))]
async fn geoip_status(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<GeoIpStatus>> {
    auth.need(Role::Admin)?;
    Ok(Json(GeoIpStatus { database: app.geo.info() }))
}

fn geoip_changed(app: &App) -> Json<GeoIpStatus> {
    app.check_geoip();
    app.lives().iter().for_each(|l| l.recheck());
    Json(GeoIpStatus { database: app.geo.info() })
}

/// Install a database in MaxMind format (`.mmdb`).
#[utoipa::path(put, path = "/geoip", tag = "administration",
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = OK, body = GeoIpStatus)))]
async fn geoip_upload(
    State(app): State<Arc<App>>,
    auth: Auth,
    data: Bytes,
) -> ApiResult<Json<GeoIpStatus>> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        a.geo.install(&data).map_err(ApiError::invalid)?;
        auth.audit(a, "geoip.install", "");
        ApiResult::Ok(geoip_changed(a))
    })
    .await
}

/// Download the current DB-IP Lite database.
#[utoipa::path(post, path = "/geoip/download", tag = "administration", responses((status = OK, body = GeoIpStatus)))]
async fn geoip_download(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<GeoIpStatus>> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        geoip::download(a)
            .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, "download_failed", e))?;
        auth.audit(a, "geoip.install", "DB-IP Lite");
        ApiResult::Ok(geoip_changed(a))
    })
    .await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Page {
    /// Continue after the entry with this id.
    before: Option<i64>,
    #[param(minimum = 1, maximum = 500)]
    limit: Option<u32>,
}

/// Who changed what.
#[utoipa::path(get, path = "/audit", tag = "administration", params(Page),
    responses((status = OK, body = Vec<AuditEntry>)))]
async fn audit(
    State(app): State<Arc<App>>,
    auth: Auth,
    Query(q): Query<Page>,
) -> ApiResult<Json<Vec<AuditEntry>>> {
    auth.need(Role::Admin)?;
    Ok(Json(
        app.blocking(move |a| a.store.audit_log(q.before, q.limit.unwrap_or(100).clamp(1, 500)))
            .await?,
    ))
}

#[utoipa::path(get, path = "/backups", tag = "administration", responses((status = OK, body = Vec<BackupInfo>)))]
async fn backups(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<Vec<BackupInfo>>> {
    auth.need(Role::Admin)?;
    Ok(Json(app.blocking(|a| backup::list(&a.config)).await?))
}

/// Save everything except the music files.
#[utoipa::path(post, path = "/backups", tag = "administration", responses((status = CREATED, body = BackupInfo)))]
async fn create_backup(
    State(app): State<Arc<App>>,
    auth: Auth,
) -> ApiResult<(StatusCode, Json<BackupInfo>)> {
    auth.need(Role::Admin)?;
    let info = app
        .blocking(move |a| {
            let info = backup::create(&a.store, &a.config)?;
            auth.audit(a, "backup.create", &info.name);
            ApiResult::Ok(info)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(info)))
}

#[utoipa::path(get, path = "/backups/{name}", tag = "administration", params(("name" = String, Path)),
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>)))]
async fn download_backup(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(name): Path<String>,
    request: Request,
) -> ApiResult<Response> {
    auth.need(Role::Admin)?;
    let path = backup::path(&app.config, &name)?;
    let mut response =
        ServeFile::new(path).oneshot(request).await.map_err(ApiError::internal)?.into_response();
    let disposition = format!("attachment; filename=\"{name}\"");
    let disposition = HeaderValue::from_str(&disposition).map_err(ApiError::internal)?;
    response.headers_mut().insert(header::CONTENT_DISPOSITION, disposition);
    app.blocking(move |a| {
        auth.audit(a, "backup.download", &name);
        ApiResult::Ok(())
    })
    .await?;
    Ok(response)
}

#[utoipa::path(delete, path = "/backups/{name}", tag = "administration", params(("name" = String, Path)),
    responses((status = NO_CONTENT)))]
async fn delete_backup(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(name): Path<String>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        std::fs::remove_file(backup::path(&a.config, &name)?)?;
        auth.audit(a, "backup.delete", &name);
        ApiResult::Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Resources in use.
#[utoipa::path(get, path = "/system", tag = "administration", responses((status = OK, body = SystemInfo)))]
async fn system_info(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<SystemInfo>> {
    auth.need(Role::Admin)?;
    app.blocking(|a| ApiResult::Ok(Json(system::info(a)))).await
}

/// Current problems.
#[utoipa::path(get, path = "/alerts", tag = "server", responses((status = OK, body = Vec<Alert>)))]
async fn alerts(State(app): State<Arc<App>>, auth: Auth) -> Json<Vec<Alert>> {
    Json(visible_alerts(&auth, app.alerts()))
}

/// Hide a problem. It comes back if it happens again.
#[utoipa::path(delete, path = "/alerts/{key}", tag = "server", params(("key" = String, Path)),
    responses((status = NO_CONTENT)))]
async fn dismiss_alert(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(key): Path<String>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Operator)?;
    if visible_alerts(&auth, app.alerts()).iter().all(|a| a.key != key) {
        return Err(ApiError::not_found());
    }
    app.clear_alert(&key);
    Ok(StatusCode::NO_CONTENT)
}
