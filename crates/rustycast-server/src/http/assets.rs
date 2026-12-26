//! The web interface, which is part of the executable.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::app::App;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Assets;

const PANEL_POLICY: &str = "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; \
    style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; worker-src 'self' blob:; \
    object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";
/// The player may be shown inside another website.
const PUBLIC_POLICY: &str = "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; \
    style-src 'self' 'unsafe-inline'; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; \
    form-action 'self'";
/// For pages with CSS or JavaScript of their own, which may use files from elsewhere.
const CUSTOM_POLICY: &str = "default-src 'self'; img-src 'self' https: data: blob:; \
    media-src 'self' https: blob:; style-src 'self' 'unsafe-inline' https:; \
    font-src 'self' https: data:; connect-src 'self' https: wss:; frame-src 'self' https:; \
    worker-src 'self' blob:; object-src 'none'; base-uri 'self'; form-action 'self'";
const SCRIPT_POLICY: &str = "default-src 'self'; script-src 'self' https:; \
    img-src 'self' https: data: blob:; media-src 'self' https: blob:; \
    style-src 'self' 'unsafe-inline' https:; font-src 'self' https: data:; \
    connect-src 'self' https: wss:; frame-src 'self' https:; worker-src 'self' blob:; \
    object-src 'none'; base-uri 'self'; form-action 'self'";

/// The page of a station. The editor shows it with `?preview`, with styles that are not saved yet.
pub async fn station_page(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    method: Method,
    uri: Uri,
) -> Response {
    let live = app.live_by_slug(&slug);
    let design = match live {
        Some(live) => app.blocking(move |a| a.store.page(live.id)).await.unwrap_or_default(),
        None => Default::default(),
    };
    let preview = uri.query().is_some_and(|q| q.split('&').any(|p| p == "preview"));
    let mut response = serve(method, uri).await;
    let policy = if !design.js.is_empty() && !preview {
        SCRIPT_POLICY
    } else if !design.css.is_empty() || preview {
        CUSTOM_POLICY
    } else {
        PUBLIC_POLICY
    };
    if response.headers().contains_key(header::CONTENT_SECURITY_POLICY) {
        let policy = HeaderValue::from_static(policy);
        response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    response
}

pub async fn serve(method: Method, uri: Uri) -> Response {
    if !matches!(method, Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    let public = path.starts_with("p/");
    let page = if public { "public.html" } else { "index.html" };
    let (name, asset) = match Assets::get(path).filter(|_| !path.is_empty()) {
        Some(asset) => (path, Some(asset)),
        // A page of the application, not a file.
        None if !path.starts_with("assets/") => (page, Assets::get(page)),
        None => (path, None),
    };
    let Some(asset) = asset else {
        let text =
            "This build of RustyCast does not contain the web interface. The API is at /api/v1.";
        return (StatusCode::NOT_FOUND, text).into_response();
    };
    // Names under assets/ change with their content.
    let cache = if name.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut response = asset.data.into_response();
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(asset.metadata.mimetype())
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if name.ends_with(".html") {
        let policy = if public { PUBLIC_POLICY } else { PANEL_POLICY };
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy));
    }
    response
}
