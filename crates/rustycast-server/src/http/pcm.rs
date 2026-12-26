//! Raw audio over TCP, one port per station. Snapserver connects to it as a client.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;

use crate::access::{contains, normalize};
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

async fn bind(app: &App, port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((app.config.listen.ip(), port)).await
}

async fn accept(app: Weak<App>, station: i64, listener: TcpListener) {
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let Some(live) = app.upgrade().and_then(|a| a.live(station)) else { return };
        let ip = normalize(peer.ip());
        // The port has no login: only listed addresses get anything at all.
        if !contains(&live.access().pcm, ip) {
            tracing::info!(%ip, station, "raw audio denied");
            continue;
        }
        tokio::spawn(send(live, stream, ip));
    }
}

async fn send(live: Arc<Live>, mut stream: TcpStream, ip: std::net::IpAddr) {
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
