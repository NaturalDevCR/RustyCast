//! Live updates over a WebSocket.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use rustycast_store::Role;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use super::auth::{Auth, authenticate};
use super::client::Client;
use crate::access::Verdict;
use crate::app::{App, Event};
use crate::error::ApiResult;

#[derive(Default, Deserialize)]
pub struct Options {
    /// Also send level meters of this station, ten times per second.
    meters: Option<i64>,
    /// Also send the spectrum of this station, about 17 times per second.
    spectrum: Option<i64>,
}

/// Other websites can open a WebSocket with the cookies of a visitor. The browser tells who asks.
fn same_origin(app: &App, client: &Client, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) else {
        // Not a browser, so there are no cookies to abuse.
        return true;
    };
    let host = origin.split_once("://").map_or(origin, |o| o.1);
    host == client.host || origin == app.active().settings.public_url
}

pub async fn connect(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
    Query(options): Query<Options>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    let auth = authenticate(&app, &client, &headers, same_origin(&app, &client, &headers)).await?;
    let options = Options {
        meters: options.meters.filter(|id| auth.sees(*id)),
        spectrum: options.spectrum.filter(|id| auth.sees(*id)),
    };
    // Clients have nothing to say.
    let upgrade = upgrade.max_message_size(4096);
    Ok(upgrade.on_upgrade(move |socket| async move {
        run(app, client, headers, auth, options, socket).await;
    }))
}

fn visible(auth: &Auth, event: &Event) -> bool {
    match event {
        Event::Station { station } => auth.sees(station.id),
        Event::StationRemoved { station }
        | Event::Queue { station }
        | Event::Playlists { station }
        | Event::Requests { station }
        | Event::Meters { station, .. }
        | Event::Spectrum { station, .. } => auth.sees(*station),
        Event::Module { .. } => auth.role == Role::Admin,
        Event::Downloads { .. } | Event::Splits { .. } => auth.role >= Role::Manager,
        Event::Hello { .. }
        | Event::Library { .. }
        | Event::Analysis { .. }
        | Event::Alerts { .. }
        | Event::Presets
        | Event::Server { .. } => true,
    }
}

pub fn visible_alerts(auth: &Auth, alerts: Vec<crate::app::Alert>) -> Vec<crate::app::Alert> {
    alerts.into_iter().filter(|a| a.station.is_none_or(|s| auth.sees(s))).collect()
}

fn hello(app: &App, auth: &Auth) -> Event {
    Event::Hello {
        version: env!("CARGO_PKG_VERSION"),
        server: app.server_id.clone(),
        name: app.active().settings.name.clone(),
        stations: app.lives().iter().filter(|l| auth.sees(l.id)).map(|l| l.status()).collect(),
        alerts: visible_alerts(auth, app.alerts()),
    }
}

async fn send(socket: &mut WebSocket, event: &Event) -> bool {
    let Ok(text) = serde_json::to_string(event) else { return true };
    let sent = tokio::time::timeout(Duration::from_secs(20), socket.send(Message::text(text)));
    matches!(sent.await, Ok(Ok(())))
}

async fn run(
    app: Arc<App>,
    client: Client,
    headers: HeaderMap,
    mut auth: Auth,
    options: Options,
    mut socket: WebSocket,
) {
    let mut events = app.events.subscribe();
    if !send(&mut socket, &hello(&app, &auth)).await {
        return;
    }
    let mut meter_timer = tokio::time::interval(Duration::from_millis(100));
    meter_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut spectrum_timer = tokio::time::interval(Duration::from_millis(50));
    spectrum_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut spectrum = None;
    let mut check = tokio::time::interval(Duration::from_secs(20));
    check.tick().await;
    loop {
        let event = tokio::select! {
            event = events.recv() => match event {
                Ok(Event::Alerts { alerts }) => Event::Alerts { alerts: visible_alerts(&auth, alerts) },
                Ok(Event::Analysis { progress }) => {
                    Event::Analysis { progress: progress.visible_to(&auth) }
                }
                Ok(event) if visible(&auth, &event) => event,
                Ok(_) => continue,
                // Missed something: start over with the complete state.
                Err(RecvError::Lagged(_)) => hello(&app, &auth),
                Err(RecvError::Closed) => return,
            },
            _ = meter_timer.tick(), if options.meters.is_some() => {
                let Some(id) = options.meters else { continue };
                let Some(engine) = app.live(id).and_then(|l| l.engine()) else { continue };
                let meters = *engine.meters().borrow();
                Event::Meters { station: id, meters }
            }
            _ = spectrum_timer.tick(), if options.spectrum.is_some() => {
                let Some(id) = options.spectrum else { continue };
                let Some(engine) = app.live(id).and_then(|l| l.engine()) else {
                    spectrum = None;
                    continue;
                };
                // Settings of a station can replace its engine.
                let new = engine.spectrum();
                let receiver = match &mut spectrum {
                    Some(old) if new.same_channel(old) => old,
                    other => other.insert(new),
                };
                if !receiver.has_changed().unwrap_or(false) {
                    continue;
                }
                Event::Spectrum { station: id, spectrum: receiver.borrow_and_update().clone() }
            }
            _ = check.tick() => {
                // Accounts and rules can change while a page stays open for days.
                let allowed = app.active().panel.check(client.ip, &app.geo) == Verdict::Allowed;
                match authenticate(&app, &client, &headers, true).await {
                    Ok(new) if allowed && !app.is_stopping() => auth = new,
                    _ => return,
                }
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    return;
                }
                continue;
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => continue,
            },
        };
        if !send(&mut socket, &event).await {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn only_administrators_hear_about_modules() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Config::load(dir.path(), |_| None).unwrap()).unwrap();
        let event = Event::Module { module: Box::new(app.downloads.status()) };
        for role in [Role::Viewer, Role::Operator, Role::Manager, Role::Admin] {
            let ip = std::net::Ipv4Addr::LOCALHOST.into();
            let auth =
                Auth { name: String::new(), role, stations: None, user: None, key: None, ip };
            assert_eq!(visible(&auth, &event), role == Role::Admin, "{role:?}");
        }
    }
}
