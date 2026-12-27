//! The optional modules of the server. There is one: the download module.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use rustycast_downloads::cookies::{CookieError, MAX_SIZE};
use rustycast_downloads::tools::{Channel, Tool};
use rustycast_store::Role;
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::App;
use crate::downloads::{self, DownloadSettings, Job, ModuleStatus, NewDownloadSettings};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(status, install, settings, uninstall))
        .routes(routes!(check))
        .routes(routes!(test))
        .routes(routes!(update))
        .routes(routes!(activate))
        .routes(routes!(rollback))
        .routes(routes!(set_cookies, delete_cookies))
        .routes(routes!(test_cookies))
}

/// Every route answers with how the module is.
type Now = ApiResult<Json<ModuleStatus>>;
/// The same for what goes on after the answer.
type Started = ApiResult<(StatusCode, Json<ModuleStatus>)>;

/// The download module: what is installed and what is being done.
#[utoipa::path(get, path = "/modules/downloader", tag = "modules",
    responses((status = OK, body = ModuleStatus)))]
async fn status(State(app): State<Arc<App>>, auth: Auth) -> Now {
    auth.need(Role::Admin)?;
    app.blocking(|a| ApiResult::Ok(Json(a.downloads.status()))).await
}

/// Starts a job, whose progress arrives as events. Recorded if there is an `action`.
async fn launch(app: Arc<App>, auth: Auth, job: Job, action: Option<&'static str>) -> Started {
    auth.need(Role::Admin)?;
    let status = app
        .blocking(move |a| {
            downloads::start(a, job)?;
            if let Some(action) = action {
                let detail = match job {
                    Job::Update(tool) => tool.name(),
                    _ => "",
                };
                auth.audit(a, action, detail);
            }
            ApiResult::Ok(a.downloads.status())
        })
        .await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

/// A job that changes what is installed.
async fn begin(app: Arc<App>, auth: Auth, job: Job, action: &'static str) -> Started {
    launch(app, auth, job, Some(action)).await
}

/// Install the module, or repair it. The progress arrives as events.
#[utoipa::path(post, path = "/modules/downloader", tag = "modules",
    responses((status = ACCEPTED, body = ModuleStatus)))]
async fn install(State(app): State<Arc<App>>, auth: Auth) -> Started {
    begin(app, auth, Job::Install, "module.install").await
}

/// Remove the module with its tools and cookies.
#[utoipa::path(delete, path = "/modules/downloader", tag = "modules",
    responses((status = ACCEPTED, body = ModuleStatus)))]
async fn uninstall(State(app): State<Arc<App>>, auth: Auth) -> Started {
    begin(app, auth, Job::Uninstall, "module.uninstall").await
}

/// Look for newer versions of the tools.
#[utoipa::path(post, path = "/modules/downloader/check", tag = "modules",
    responses((status = ACCEPTED, body = ModuleStatus)))]
async fn check(State(app): State<Arc<App>>, auth: Auth) -> Started {
    launch(app, auth, Job::Check, None).await
}

/// Ask YouTube again with the versions in use, and after a refusal also with its cookies.
#[utoipa::path(post, path = "/modules/downloader/test", tag = "modules",
    responses((status = ACCEPTED, body = ModuleStatus)))]
async fn test(State(app): State<Arc<App>>, auth: Auth) -> Started {
    launch(app, auth, Job::Test, None).await
}

/// Get the newest version of a tool, and use it if it works.
#[utoipa::path(post, path = "/modules/downloader/tools/{tool}/update", tag = "modules",
    params(("tool" = Tool, Path)), responses((status = ACCEPTED, body = ModuleStatus)))]
async fn update(State(app): State<Arc<App>>, auth: Auth, Path(tool): Path<Tool>) -> Started {
    begin(app, auth, Job::Update(tool), "module.update").await
}

/// Use the version that is waiting, although YouTube did not work with it or was not asked.
#[utoipa::path(post, path = "/modules/downloader/tools/{tool}/activate", tag = "modules",
    params(("tool" = Tool, Path)), responses((status = OK, body = ModuleStatus)))]
async fn activate(State(app): State<Arc<App>>, auth: Auth, Path(tool): Path<Tool>) -> Now {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        downloads::accept(a, tool)?;
        auth.audit(a, "module.activate", tool.name());
        ApiResult::Ok(Json(a.downloads.status()))
    })
    .await
}

/// Return to the version that was in use before.
#[utoipa::path(post, path = "/modules/downloader/tools/{tool}/rollback", tag = "modules",
    params(("tool" = Tool, Path)), responses((status = OK, body = ModuleStatus)))]
async fn rollback(State(app): State<Arc<App>>, auth: Auth, Path(tool): Path<Tool>) -> Now {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        downloads::rollback(a, tool)?;
        auth.audit(a, "module.rollback", tool.name());
        ApiResult::Ok(Json(a.downloads.status()))
    })
    .await
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(default)]
struct ModuleSettings {
    /// Which versions of yt-dlp are offered.
    channel: Option<Channel>,
    /// How downloads work.
    settings: Option<NewDownloadSettings>,
}

/// Change the settings of the module. What is left out stays as it is.
#[utoipa::path(patch, path = "/modules/downloader", tag = "modules",
    responses((status = OK, body = ModuleStatus)))]
async fn settings(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<ModuleSettings>,
) -> Now {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        // All or nothing.
        body.settings.iter().try_for_each(NewDownloadSettings::check)?;
        if let Some(channel) = body.channel {
            downloads::set_channel(a, channel)?;
            let channel = match channel {
                Channel::Stable => "stable",
                Channel::Nightly => "nightly",
            };
            auth.audit(a, "module.settings", channel);
        }
        if let Some(settings) = body.settings {
            let DownloadSettings { parallel, wait, hourly, other_sites } =
                downloads::set_settings(a, settings)?;
            let sites = if other_sites { ", other sites" } else { "" };
            let text = format!("{parallel} at once, {wait} s, {hourly} per hour{sites}");
            auth.audit(a, "module.settings", text);
        }
        ApiResult::Ok(Json(a.downloads.status()))
    })
    .await
}

fn unusable(code: &'static str, why: CookieError) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, why.to_string())
}

/// Replace the cookies with a file in Netscape format.
#[utoipa::path(put, path = "/modules/downloader/cookies", tag = "modules",
    request_body(content = String, content_type = "text/plain"),
    responses((status = OK, body = ModuleStatus)))]
async fn set_cookies(
    State(app): State<Arc<App>>,
    auth: Auth,
    body: Result<Bytes, BytesRejection>,
) -> Now {
    auth.need(Role::Admin)?;
    // No error may quote the file, so it is not left to an extractor to say what is wrong with it.
    let body = body.map_err(|e| match e.status() {
        // Far more than the module takes: it was not even read to the end.
        StatusCode::PAYLOAD_TOO_LARGE => unusable("cookies_too_large", CookieError::TooLarge),
        status => ApiError::new(status, "invalid", e.body_text()),
    })?;
    app.blocking(move |a| {
        // A file that is too large is that, whatever it holds.
        if body.len() > MAX_SIZE {
            return Err(unusable("cookies_too_large", CookieError::TooLarge));
        }
        let text = std::str::from_utf8(&body)
            .map_err(|_| unusable("cookies_format", CookieError::Format))?;
        downloads::set_cookies(a, text)?;
        // Never the contents.
        auth.audit(a, "cookies.set", "");
        ApiResult::Ok(Json(a.downloads.status()))
    })
    .await
}

/// Delete the cookies.
#[utoipa::path(delete, path = "/modules/downloader/cookies", tag = "modules",
    responses((status = OK, body = ModuleStatus)))]
async fn delete_cookies(State(app): State<Arc<App>>, auth: Auth) -> Now {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        downloads::delete_cookies(a)?;
        auth.audit(a, "cookies.delete", "");
        ApiResult::Ok(Json(a.downloads.status()))
    })
    .await
}

/// Ask YouTube whether it accepts the cookies.
#[utoipa::path(post, path = "/modules/downloader/cookies/test", tag = "modules",
    responses((status = ACCEPTED, body = ModuleStatus)))]
async fn test_cookies(State(app): State<Arc<App>>, auth: Auth) -> Started {
    launch(app, auth, Job::TestCookies, None).await
}
