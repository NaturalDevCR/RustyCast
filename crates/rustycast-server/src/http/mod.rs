//! Everything that listens on the network.

pub mod api;
mod assets;
pub(crate) mod auth;
mod client;
mod events;
mod listen;
mod pcm;
mod public;
mod serve;

pub use auth::hash_password;
pub use pcm::PcmServers;
pub use serve::serve;

use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tower_http::compression::CompressionLayer;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

use crate::access::Verdict;
use crate::app::App;
use crate::error::ApiError;
use client::Client;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "RustyCast",
        description = "Control and monitor RustyCast stations.\n\nPrograms authenticate with \
            `Authorization: Bearer <API key>`. Times are seconds since 1970. Within `v1`, fields and \
            endpoints are only added, so ignore whatever you do not know."
    ),
    modifiers(&Security),
    components(schemas(
        crate::app::Event,
        crate::error::ErrorBody,
        rustycast_store::TrackFilter,
        rustycast_store::TrackSort
    ))
)]
struct Doc;

struct Security;

impl utoipa::Modify for Security {
    fn modify(&self, api: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{
            HttpAuthScheme, HttpBuilder, SecurityRequirement, SecurityScheme,
        };
        let scheme = HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build();
        let components = api.components.get_or_insert_default();
        components.add_security_scheme("api_key", SecurityScheme::Http(scheme));
        api.security = Some(vec![SecurityRequirement::new("api_key", Vec::<String>::new())]);
    }
}

fn api() -> (Router<Arc<App>>, utoipa::openapi::OpenApi) {
    let (router, mut doc) = OpenApiRouter::with_openapi(Doc::openapi())
        .nest("/api/v1", api::routes())
        .nest("/api/v1", public::routes())
        .split_for_parts();
    doc.info.version = env!("CARGO_PKG_VERSION").into();
    for path in doc.paths.paths.values_mut() {
        let operations =
            [&mut path.get, &mut path.post, &mut path.put, &mut path.patch, &mut path.delete];
        for operation in operations.into_iter().flatten() {
            let tag = operation.tags.iter().flatten().next().cloned().unwrap_or_default();
            // Names of functions are only unique within their file.
            operation.operation_id = operation.operation_id.take().map(|id| format!("{tag}_{id}"));
        }
    }
    (router, doc)
}

/// The description of the API, from which the client of the panel is generated.
pub fn openapi() -> String {
    api().1.to_pretty_json().expect("the description is valid JSON")
}

pub fn router(app: Arc<App>) -> Router {
    let (api, _) = api();
    let api = api
        .route(
            "/api/v1/openapi.json",
            axum::routing::get(|| async {
                ([(header::CONTENT_TYPE, "application/json")], openapi())
            }),
        )
        .route("/api/v1/events", axum::routing::get(events::connect))
        .route("/api/{*rest}", axum::routing::any(|| async { ApiError::not_found() }))
        .layer(middleware::map_response(json_errors));
    let files = api
        .route("/p/{station}", axum::routing::get(assets::station_page))
        .fallback(assets::serve)
        .layer(CompressionLayer::new());
    Router::new()
        .route("/healthz", axum::routing::get(|| async { "ok" }))
        // Not compressed: it is audio, and compression would hold it back.
        .merge(listen::routes())
        .merge(files)
        .layer(middleware::from_fn_with_state(app.clone(), panel_access))
        .layer(middleware::from_fn_with_state(app.clone(), client::identify))
        .with_state(app)
}

/// Panel and API have a policy of their own. Pages for listeners follow the rules of their station.
async fn panel_access(
    State(app): State<Arc<App>>,
    client: Client,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let for_listeners = ["/listen/", "/hls/", "/p/", "/assets/", "/api/v1/public/"];
    let exempt = for_listeners.iter().any(|p| path.starts_with(p)) || path == "/healthz";
    if !exempt {
        let verdict = app.active().panel.check(client.ip, &app.geo);
        if verdict != Verdict::Allowed {
            tracing::info!(ip = %client.ip, ?verdict, "panel access denied");
            return denied().into_response();
        }
    }
    let sensitive = path.starts_with("/api/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    if sensitive {
        headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    }
    response
}

pub fn denied() -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "access_denied", "access from this address is not allowed")
}

/// Axum rejects malformed input with plain text. Clients of the API expect JSON.
async fn json_errors(response: Response) -> Response {
    let status = response.status();
    let text = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_none_or(|t| t.as_bytes().starts_with(b"text/plain"));
    if !(status.is_client_error() && text) || status == StatusCode::SWITCHING_PROTOCOLS {
        return response;
    }
    let body = axum::body::to_bytes(response.into_body(), 10_000).await.unwrap_or_default();
    let message = String::from_utf8_lossy(&body);
    let message = if message.is_empty() {
        status.canonical_reason().unwrap_or("error").into()
    } else {
        message
    };
    ApiError::new(status, "invalid", message).into_response()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::Value;

    fn references<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::Object(map) => {
                out.extend(map.get("$ref").and_then(Value::as_str));
                map.values().for_each(|v| references(v, out));
            }
            Value::Array(list) => list.iter().for_each(|v| references(v, out)),
            _ => {}
        }
    }

    #[test]
    fn the_api_description_is_complete() {
        let doc: Value = serde_json::from_str(&super::openapi()).unwrap();
        let mut all = Vec::new();
        references(&doc, &mut all);
        for reference in all {
            assert!(doc.pointer(&reference[1..]).is_some(), "{reference} is missing");
        }
        let mut names = HashSet::new();
        for (path, methods) in doc["paths"].as_object().unwrap() {
            for (method, operation) in methods.as_object().unwrap() {
                let name = operation["operationId"].as_str().unwrap().to_owned();
                assert!(
                    names.insert(name.clone()),
                    "{method} {path}: the name {name} is used twice"
                );
            }
        }
    }
}
