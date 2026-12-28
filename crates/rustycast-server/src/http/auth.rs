//! Accounts, sessions and API keys.

use std::sync::Arc;

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use axum::Json;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustycast_store::{Role, now};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use super::client::Client;
use crate::app::{App, lock, random_token};
use crate::error::{ApiError, ApiResult};
use crate::library::clean_path;

pub const COOKIE: &str = "rustycast_session";
/// Browsers only send this header to other sites after asking for permission, which is never
/// given. Its presence proves that a request comes from the panel itself.
const CSRF_HEADER: &str = "x-rustycast";
const SESSION_SECS: i64 = 30 * 86_400;
const KEY_PREFIX: &str = "rc_";

/// Tokens are random, so a fast hash is enough to make a stolen database useless.
pub fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

pub fn hash_password(password: &str) -> ApiResult<String> {
    let length = password.chars().count();
    if !(8..=200).contains(&length) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "weak_password",
            "the password needs at least 8 characters",
        ));
    }
    let hash = Argon2::default().hash_password(password.as_bytes()).map_err(ApiError::internal)?;
    Ok(hash.to_string())
}

fn verify_password(password: &str, hash: &str) -> bool {
    argon2::PasswordHash::new(hash)
        .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Somebody who has identified themselves.
#[derive(Clone, Debug)]
pub struct Auth {
    pub name: String,
    pub role: Role,
    /// `None` means all stations.
    pub stations: Option<Vec<i64>>,
    pub user: Option<i64>,
    pub key: Option<i64>,
    pub ip: std::net::IpAddr,
}

impl Auth {
    pub fn need(&self, role: Role) -> ApiResult<()> {
        if self.role >= role { Ok(()) } else { Err(ApiError::forbidden()) }
    }

    pub fn sees(&self, station: i64) -> bool {
        self.role == Role::Admin || self.stations.as_ref().is_none_or(|s| s.contains(&station))
    }

    /// Stations that somebody may not see look as if they did not exist.
    pub fn station(&self, role: Role, station: i64) -> ApiResult<()> {
        if !self.sees(station) {
            return Err(ApiError::not_found());
        }
        self.need(role)
    }

    /// The stations that somebody is limited to.
    pub fn limit(&self) -> Option<&[i64]> {
        if self.role == Role::Admin { None } else { self.stations.as_deref() }
    }

    /// Tracks in folders of other stations look as if they did not exist.
    pub fn hears(&self, app: &App, tracks: &[i64]) -> ApiResult<()> {
        self.tracks(app, tracks, true)
    }

    /// Like `hears`, but without tracks that only come from a playlist of another station.
    pub fn owns(&self, app: &App, tracks: &[i64]) -> ApiResult<()> {
        self.tracks(app, tracks, false)
    }

    fn tracks(&self, app: &App, tracks: &[i64], playing: bool) -> ApiResult<()> {
        match self.limit() {
            Some(s) if !app.store.unusable_tracks(tracks, s, playing)?.is_empty() => {
                Err(ApiError::not_found())
            }
            _ => Ok(()),
        }
    }

    /// Checks access to a folder and everything inside.
    pub fn folder(&self, app: &App, folder: &str) -> ApiResult<()> {
        match self.limit() {
            Some(s) if !app.store.folder_rules()?.allow_all(&clean_path(folder)?, s) => {
                Err(ApiError::not_found())
            }
            _ => Ok(()),
        }
    }

    /// Checks whether somebody may put something into a folder, or see what is put there.
    pub fn may_put(&self, app: &App, folder: &str) -> ApiResult<()> {
        match self.limit() {
            Some(s) if !app.store.folder_rules()?.allow(&clean_path(folder)?, s) => {
                Err(ApiError::not_found())
            }
            _ => Ok(()),
        }
    }

    /// Prepares a folder that something is put into. A new one at the top belongs to the stations of
    /// whoever creates it.
    pub fn target(&self, app: &App, folder: &str) -> ApiResult<()> {
        self.may_put(app, folder)?;
        let folder = clean_path(folder)?;
        let Some(stations) = self.limit() else { return Ok(()) };
        let top = folder.split('/').next().unwrap_or_default();
        if !top.is_empty() && !app.config.media_dir.join(top).exists() {
            app.store.set_folder_stations(top, Some(stations))?;
        }
        Ok(())
    }

    pub fn audit(&self, app: &App, action: &str, detail: impl AsRef<str>) {
        if let Err(e) = app.store.audit(&self.name, &self.ip.to_string(), action, detail.as_ref()) {
            tracing::error!("audit log: {e}");
        }
    }
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v)
}

pub fn unauthorized() -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "log in or use an API key")
}

fn too_many(wait: i64) -> ApiError {
    ApiError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "too_many_attempts",
        format!("too many attempts, wait {wait} seconds"),
    )
}

/// Identifies a request. `from_page` tells whether it certainly comes from the panel.
pub async fn authenticate(
    app: &Arc<App>,
    client: &Client,
    headers: &HeaderMap,
    from_page: bool,
) -> ApiResult<Auth> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
    if let Some((_, key)) = bearer {
        if let Some(wait) = app.attempts.wait(client.ip) {
            return Err(too_many(wait));
        }
        let hash = token_hash(key.trim());
        let Some(key) = app.blocking(move |a| a.store.api_key(&hash)).await? else {
            app.attempts.failed(client.ip);
            return Err(unauthorized());
        };
        return Ok(Auth {
            name: format!("API: {}", key.name),
            role: key.role,
            stations: key.stations,
            user: None,
            key: Some(key.id),
            ip: client.ip,
        });
    }
    let hash = token_hash(cookie(headers, COOKIE).ok_or_else(unauthorized)?);
    if !from_page {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "csrf",
            format!("requests with a session need the header `{CSRF_HEADER}`"),
        ));
    }
    let user = app.blocking(move |a| a.store.session(&hash)).await?.ok_or_else(unauthorized)?;
    Ok(Auth {
        name: user.name,
        role: user.role,
        stations: user.stations,
        user: Some(user.id),
        key: None,
        ip: client.ip,
    })
}

impl FromRequestParts<Arc<App>> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> ApiResult<Self> {
        let client = parts.extensions.get::<Client>().cloned().expect("the middleware runs first");
        let safe = matches!(parts.method, Method::GET | Method::HEAD);
        authenticate(app, &client, &parts.headers, safe || parts.headers.contains_key(CSRF_HEADER))
            .await
    }
}

#[derive(Serialize, ToSchema)]
pub struct Account {
    pub name: String,
    pub role: Role,
    /// `null` means all stations.
    pub stations: Option<Vec<i64>>,
}

#[derive(Serialize, ToSchema)]
pub struct ServerStatus {
    pub name: String,
    pub version: &'static str,
    /// Permanent identifier of this installation.
    pub id: String,
    /// There is no account yet. Create one with the code from the server log.
    pub setup_needed: bool,
    pub account: Option<Account>,
    /// Whether you can download music. That needs the download module and a manager.
    pub downloads: bool,
}

/// Information about the server and the current login.
#[utoipa::path(get, path = "/status", tag = "server", security(()), responses((status = OK, body = ServerStatus)))]
pub async fn status(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
) -> ApiResult<Json<ServerStatus>> {
    let auth = authenticate(&app, &client, &headers, true).await.ok();
    let manager = auth.as_ref().is_some_and(|a| a.role >= Role::Manager);
    let state =
        move |a: &Arc<App>| ApiResult::Ok((a.store.has_users()?, manager && a.downloads.is_open()));
    let (has_users, downloads) = app.blocking(state).await?;
    Ok(Json(ServerStatus {
        name: app.active().settings.name.clone(),
        version: env!("CARGO_PKG_VERSION"),
        id: app.server_id.clone(),
        setup_needed: !has_users,
        account: auth.map(|a| Account { name: a.name, role: a.role, stations: a.stations }),
        downloads,
    }))
}

#[derive(Deserialize, ToSchema)]
pub struct Setup {
    /// The code shown when the server starts.
    code: String,
    name: String,
    password: String,
}

#[derive(Deserialize, ToSchema)]
pub struct Login {
    name: String,
    password: String,
}

pub fn valid_name(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    if (1..=60).contains(&name.chars().count()) && !name.chars().any(char::is_control) {
        Ok(name)
    } else {
        Err(ApiError::invalid("the name must have 1 to 60 characters"))
    }
}

/// Create the first administrator.
#[utoipa::path(post, path = "/setup", tag = "server", security(()), responses((status = OK, body = Account)))]
pub async fn setup(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<Setup>,
) -> ApiResult<Response> {
    if let Some(wait) = app.attempts.wait(client.ip) {
        return Err(too_many(wait));
    }
    let code = lock(&app.setup_code).clone();
    let given = body.code.trim().to_ascii_uppercase();
    if code.is_none_or(|c| token_hash(&c) != token_hash(&given)) {
        app.attempts.failed(client.ip);
        return Err(ApiError::new(StatusCode::FORBIDDEN, "wrong_code", "the setup code is wrong"));
    }
    let name = valid_name(&body.name)?.to_owned();
    let user = app
        .blocking(move |a| -> ApiResult<_> {
            let hash = hash_password(&body.password)?;
            Ok(a.store.create_first_user(&name, &hash)?)
        })
        .await?;
    *lock(&app.setup_code) = None;
    let _ = std::fs::remove_file(app.config.data_dir.join("setup-code"));
    start_session(&app, &client, user).await
}

/// Log in and receive a session cookie. Programs should use API keys instead.
#[utoipa::path(post, path = "/login", tag = "server", security(()), responses((status = OK, body = Account)))]
pub async fn login(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<Login>,
) -> ApiResult<Response> {
    if let Some(wait) = app.attempts.wait(client.ip) {
        return Err(too_many(wait));
    }
    // Counted in advance, so that parallel attempts do not slip through.
    app.attempts.failed(client.ip);
    let name = body.name.trim().to_owned();
    let user = app
        .blocking(move |a| -> ApiResult<_> {
            match a.store.credentials(&name)? {
                Some((user, hash)) => Ok(verify_password(&body.password, &hash).then_some(user)),
                None => {
                    // Takes as long as a real check, so the time does not reveal who has an account.
                    let _ = hash_password("not a password");
                    Ok(None)
                }
            }
        })
        .await?;
    let Some(user) = user else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "wrong_login",
            "wrong name or password",
        ));
    };
    app.attempts.succeeded(client.ip);
    start_session(&app, &client, user).await
}

fn session_cookie(value: &str, seconds: i64, client: &Client) -> HeaderValue {
    let secure = if client.https { "; Secure" } else { "" };
    let text =
        format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}");
    HeaderValue::from_str(&text).expect("only ASCII")
}

async fn start_session(
    app: &Arc<App>,
    client: &Client,
    user: rustycast_store::User,
) -> ApiResult<Response> {
    let token = random_token();
    let hash = token_hash(&token);
    let ip = client.ip.to_string();
    let account = Account { name: user.name.clone(), role: user.role, stations: user.stations };
    app.blocking(move |a| {
        a.store.create_session(&hash, user.id, now() + SESSION_SECS)?;
        a.store.audit(&user.name, &ip, "login", "")
    })
    .await?;
    let mut response = Json(account).into_response();
    response.headers_mut().insert(header::SET_COOKIE, session_cookie(&token, SESSION_SECS, client));
    Ok(response)
}

/// End the current session.
#[utoipa::path(post, path = "/logout", tag = "server", responses((status = NO_CONTENT)))]
pub async fn logout(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
    _: Auth,
) -> ApiResult<Response> {
    if let Some(token) = cookie(&headers, COOKIE) {
        let hash = token_hash(token);
        app.blocking(move |a| a.store.end_session(&hash)).await?;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(header::SET_COOKIE, session_cookie("", 0, &client));
    Ok(response)
}

#[derive(Deserialize, ToSchema)]
pub struct PasswordChange {
    current: String,
    new: String,
}

/// Change the own password. All other sessions end.
#[utoipa::path(put, path = "/password", tag = "server", responses((status = OK, body = Account)))]
pub async fn change_password(
    State(app): State<Arc<App>>,
    client: Client,
    auth: Auth,
    Json(body): Json<PasswordChange>,
) -> ApiResult<Response> {
    if let Some(wait) = app.attempts.wait(client.ip) {
        return Err(too_many(wait));
    }
    let name = auth.name.clone();
    let user = app
        .blocking(move |a| -> ApiResult<_> {
            let (user, hash) = match auth.user {
                Some(_) => a.store.credentials(&name)?.ok_or_else(unauthorized)?,
                None => return Err(ApiError::invalid("API keys have no password")),
            };
            if !verify_password(&body.current, &hash) {
                a.attempts.failed(auth.ip);
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "wrong_login",
                    "the current password is wrong",
                ));
            }
            a.store.set_password(user.id, &hash_password(&body.new)?)?;
            Ok(user)
        })
        .await?;
    start_session(&app, &client, user).await
}

/// A new API key and what is stored of it.
pub fn new_api_key() -> (String, [u8; 32], String) {
    let key = format!("{KEY_PREFIX}{}", random_token());
    let hint = key[..KEY_PREFIX.len() + 6].to_owned();
    (key.clone(), token_hash(&key), hint)
}
