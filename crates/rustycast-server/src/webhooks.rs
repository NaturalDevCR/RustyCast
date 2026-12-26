//! Tells other programs what happens, for example Home Assistant or n8n.

use std::sync::{Arc, Weak};
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use rustycast_store::{Webhook, WebhookEvent, now};
use serde_json::json;
use sha2::Sha256;
use tokio::sync::Semaphore;
use tokio::sync::broadcast::error::RecvError;

use crate::app::{App, Hook, hex, random_token};
use crate::error::ApiResult;
use crate::web_client;

/// Waiting times between attempts.
const RETRIES: [u64; 3] = [5, 30, 180];

/// `X-RustyCast-Signature` is this value, computed over the body with the secret of the webhook.
fn signature(secret: &str, body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any length is fine");
    mac.update(body.as_bytes());
    format!("sha256={}", hex(&mac.finalize().into_bytes()))
}

fn event_name(event: WebhookEvent) -> String {
    serde_json::to_value(event).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn body(app: &App, hook: &Hook) -> String {
    let station = hook.station.and_then(|id| app.live(id)).map(|l| {
        let s = l.station();
        json!({ "id": s.id, "slug": s.slug, "name": s.name })
    });
    let body = json!({
        "event": event_name(hook.event),
        "at": hook.at,
        "server": app.server_id,
        "station": station,
        "data": hook.data,
    });
    body.to_string()
}

fn deliver(webhook: &Webhook, event: WebhookEvent, id: &str, body: &str) -> Result<String, String> {
    let response = web_client(10)
        .post(&webhook.url)
        .header("Content-Type", "application/json")
        .header("X-RustyCast-Event", event_name(event))
        .header("X-RustyCast-Delivery", id)
        .header("X-RustyCast-Signature", signature(&webhook.secret, body))
        .send(body);
    match response {
        Ok(r) if r.status().is_success() => Ok(r.status().to_string()),
        Ok(r) => Err(r.status().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn test(app: &App, id: i64) -> ApiResult<Result<String, String>> {
    let webhook = app.store.webhooks()?.into_iter().find(|w| w.id == id);
    let webhook = webhook.ok_or_else(crate::error::ApiError::not_found)?;
    let hook = Hook {
        event: webhook.events.first().copied().unwrap_or(WebhookEvent::Alert),
        station: app.lives().first().map(|l| l.id),
        data: json!({ "test": true }),
        at: now(),
    };
    let result = deliver(&webhook, hook.event, &random_token(), &body(app, &hook));
    app.store.set_webhook_result(id, result.as_ref().unwrap_or_else(|e| e))?;
    Ok(result)
}

pub async fn run(app: Weak<App>) {
    let Some(mut hooks) = app.upgrade().map(|a| a.hooks.subscribe()) else { return };
    // One slow receiver must not collect connections without end.
    let slots = Arc::new(Semaphore::new(32));
    loop {
        let hook = match hooks.recv().await {
            Ok(hook) => hook,
            Err(RecvError::Lagged(n)) => {
                tracing::warn!("{n} webhook events were lost");
                continue;
            }
            Err(RecvError::Closed) => return,
        };
        let Some(app) = app.upgrade() else { return };
        let Ok((targets, body)) = app
            .blocking(move |a| {
                let mut targets = a.store.webhooks()?;
                targets.retain(|w| w.enabled && w.events.contains(&hook.event));
                Ok::<_, rustycast_store::StoreError>((targets, (hook.event, body(a, &hook))))
            })
            .await
        else {
            continue;
        };
        for webhook in targets {
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                tracing::warn!(
                    webhook = webhook.name,
                    "too many deliveries are waiting, event dropped"
                );
                continue;
            };
            let (app, body) = (Arc::downgrade(&app), body.clone());
            tokio::spawn(async move {
                let _slot = slot;
                send(app, webhook, body).await;
            });
        }
    }
}

async fn send(app: Weak<App>, webhook: Webhook, (event, body): (WebhookEvent, String)) {
    let id = random_token();
    let mut waits = RETRIES.iter();
    loop {
        let (w, i, b) = (webhook.clone(), id.clone(), body.clone());
        let result = tokio::task::spawn_blocking(move || deliver(&w, event, &i, &b)).await;
        let Some(app) = app.upgrade() else { return };
        let result = result.unwrap_or_else(|e| Err(e.to_string()));
        let status = result.clone().unwrap_or_else(|e| e);
        let hook = webhook.id;
        // Fails if the webhook was deleted in the meantime: then nobody waits for it any more.
        let known = app.blocking(move |a| a.store.set_webhook_result(hook, &status)).await.is_ok();
        drop(app);
        let Some(wait) = waits.next().filter(|_| result.is_err() && known) else { return };
        tokio::time::sleep(Duration::from_secs(*wait)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_follows_the_standard() {
        // RFC 4231, test case 2.
        assert_eq!(
            signature("Jefe", "what do ya want for nothing?"),
            "sha256=5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
