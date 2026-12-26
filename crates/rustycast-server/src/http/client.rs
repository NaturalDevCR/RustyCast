//! Finds out who is really asking, and under which address they see this server.

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::Response;

use super::serve::Peer;
use crate::access::{contains, is_private, normalize, real_ip};
use crate::app::{AlertKind, App};

#[derive(Clone, Debug)]
pub struct Client {
    pub ip: IpAddr,
    /// The client uses HTTPS, even if a proxy removes it on the way.
    pub https: bool,
    /// Name and port that the client uses.
    pub host: String,
    pub agent: String,
}

impl Client {
    /// The address of this server from the point of view of the client.
    pub fn origin(&self) -> String {
        format!("{}://{}", if self.https { "https" } else { "http" }, self.host)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(parts.extensions.get::<Client>().cloned().expect("the middleware runs first"))
    }
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn first(value: &str) -> &str {
    value.split(',').next().unwrap_or(value).trim()
}

pub async fn identify(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    let active = app.active();
    let peer = normalize(peer.ip());
    let trusted = contains(&active.trusted, peer);
    let headers = request.headers();
    let forwarded: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .collect();
    if !trusted && !forwarded.is_empty() && is_private(peer) {
        // The usual reason why all listeners seem to have the same address.
        app.alert("proxy", AlertKind::UndeclaredProxy, None, peer.to_string());
    }
    let host = text(headers, "x-forwarded-host").filter(|_| trusted).map(first);
    let host = host
        .or_else(|| text(headers, "host"))
        .or_else(|| request.uri().authority().map(|a| a.as_str()));
    let client = Client {
        ip: real_ip(peer, forwarded.into_iter(), &active.trusted),
        https: trusted && text(headers, "x-forwarded-proto").is_some_and(|p| first(p) == "https"),
        host: host.unwrap_or("localhost").to_owned(),
        agent: headers
            .get(header::USER_AGENT)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
            .unwrap_or_default(),
    };
    request.extensions_mut().insert(client);
    next.run(request).await
}
