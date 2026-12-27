//! Raw audio over TCP, one port per station. Snapserver connects to it as a client.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;

use crate::access::{contains, is_private, normalize};
use crate::app::{AlertKind, App};
use crate::live::Live;

/// Opens and closes ports as the settings change.
pub struct PcmServers;

impl PcmServers {
    pub async fn run(app: Weak<App>) {
        let mut open: HashMap<i64, (u16, JoinHandle<()>)> = HashMap::new();
        loop {
            {
                let Some(app) = app.upgrade() else { return };
                let wanted: HashMap<i64, u16> = app
                    .lives()
                    .iter()
                    .filter(|l| l.access().config.pcm.enabled && l.engine().is_some())
                    .map(|l| (l.id, l.access().config.pcm.port))
                    .collect();
                open.retain(|id, (port, task)| {
                    let keep = wanted.get(id) == Some(port) && !task.is_finished();
                    if !keep {
                        task.abort();
                        app.clear_alert(&refused_key(*id));
                    }
                    keep
                });
                for (id, port) in wanted {
                    if open.contains_key(&id) {
                        continue;
                    }
                    let key = format!("pcm-{id}");
                    match bind(&app, port).await {
                        Ok(listener) => {
                            app.clear_alert(&key);
                            let task = tokio::spawn(accept(Arc::downgrade(&app), id, listener));
                            open.insert(id, (port, task));
                        }
                        Err(e) => app.alert(
                            &key,
                            AlertKind::PortUnavailable,
                            Some(id),
                            format!("{port}: {e}"),
                        ),
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

/// Name of the alert for an address that is not on the list of a station.
fn refused_key(station: i64) -> String {
    format!("pcm-refused-{station}")
}

/// Snapcast only says that it is connected and tries again many times per second, so the panel has
/// to tell why nothing is heard. The first address is enough, because a new alert for each of them
/// would call the webhooks every time. Addresses of the internet could be anybody.
fn report_refused(app: &App, station: i64, ip: IpAddr) {
    let key = refused_key(station);
    if is_private(ip) && !app.alerts().iter().any(|a| a.key == key) {
        app.alert(&key, AlertKind::RawAudioRefused, Some(station), ip.to_string());
    }
}

async fn bind(app: &App, port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((app.config.listen.ip(), port)).await
}

async fn accept(app: Weak<App>, station: i64, listener: TcpListener) {
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let Some(app) = app.upgrade() else { return };
        let Some(live) = app.live(station) else { return };
        let ip = normalize(peer.ip());
        // The port has no login: only listed addresses get anything at all.
        if !contains(&live.access().pcm, ip) {
            tracing::debug!(%ip, station, "raw audio refused");
            report_refused(&app, station, ip);
            continue;
        }
        app.clear_alert(&refused_key(station));
        tokio::spawn(send(live, stream, ip));
    }
}

async fn send(live: Arc<Live>, mut stream: TcpStream, ip: IpAddr) {
    let Some(mut packets) = live.engine().and_then(|e| e.pcm().map(|hub| hub.subscribe().live))
    else {
        return;
    };
    let Ok(guard) = live.join(ip, "pcm", "TCP") else { return };
    let _ = stream.set_nodelay(true);
    loop {
        let packet = tokio::select! {
            () = guard.cancel.cancelled() => return,
            packet = packets.recv() => packet,
        };
        match packet {
            Ok(packet) => {
                let write = stream.write_all(&packet.data);
                if !matches!(tokio::time::timeout(Duration::from_secs(20), write).await, Ok(Ok(())))
                {
                    return;
                }
            }
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}
