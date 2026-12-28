//! Resources, and chores that are done regularly.

use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

use rustycast_store::now;
use serde::Serialize;
use utoipa::ToSchema;

use crate::app::{AlertKind, App};
use crate::{backup, downloads, geoip, library, splits};

/// Below this, uploads are refused.
const LOW_DISK: u64 = 1 << 30;

#[derive(Serialize, ToSchema)]
pub struct SystemInfo {
    pub version: &'static str,
    /// For example `linux-aarch64`.
    pub platform: String,
    pub started_at: i64,
    /// In bytes. Only known on Linux.
    pub memory: Option<u64>,
    /// Computing time since the start. Only known on Linux.
    pub cpu_seconds: Option<f64>,
    pub cores: usize,
    pub media: Disk,
    pub data: Disk,
    pub database_bytes: u64,
    /// Without ffmpeg, some rare formats cannot be played.
    pub ffmpeg: bool,
    pub listeners: u32,
}

#[derive(Serialize, ToSchema)]
pub struct Disk {
    pub path: String,
    pub free: Option<u64>,
    pub total: Option<u64>,
}

fn disk(path: &Path) -> Disk {
    let stat = rustix::fs::statvfs(path).ok();
    Disk {
        path: path.display().to_string(),
        free: stat.as_ref().map(|s| s.f_bavail * s.f_frsize),
        total: stat.as_ref().map(|s| s.f_blocks * s.f_frsize),
    }
}

fn memory() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = text.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

fn cpu_seconds() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The name of the program in front can contain spaces.
    let fields: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
    let ticks: f64 = fields.get(11)?.parse::<f64>().ok()? + fields.get(12)?.parse::<f64>().ok()?;
    Some(ticks / 100.0)
}

pub fn info(app: &App) -> SystemInfo {
    SystemInfo {
        version: env!("CARGO_PKG_VERSION"),
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        started_at: app.started_at,
        memory: memory(),
        cpu_seconds: cpu_seconds(),
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
        media: disk(&app.config.media_dir),
        data: disk(&app.config.data_dir),
        database_bytes: ["", "-wal"]
            .map(|end| {
                let mut path = app.store.path().as_os_str().to_owned();
                path.push(end);
                std::fs::metadata(path).map_or(0, |m| m.len())
            })
            .iter()
            .sum(),
        ffmpeg: rustycast_media::ffmpeg_available(),
        listeners: app.lives().iter().map(|l| l.listeners.count()).sum(),
    }
}

/// Does the regular chores once.
pub fn tidy_up(app: &Arc<App>) {
    let log = |what: &str, e: &str| tracing::error!("{what}: {e}");
    let settings = app.active().settings.clone();
    library::expire_uploads(app);
    if let Err(e) = library::empty_old_trash(app) {
        log("emptying the trash", &e.message);
    }
    if let Err(e) = app.store.prune(settings.keep_days as i64) {
        log("deleting old history", &e.to_string());
    }

    if settings.keep_backups > 0 {
        let newest = backup::list(&app.config).ok().and_then(|l| l.first().map(|b| b.created_at));
        if newest.is_none_or(|t| now() - t > 86_400 - 1800) {
            let done = backup::create(&app.store, &app.config)
                .and_then(|_| backup::rotate(&app.config, settings.keep_backups as usize));
            match done {
                Ok(()) => {
                    app.clear_alert("backup");
                }
                Err(e) => app.alert("backup", AlertKind::BackupFailed, None, e.message),
            }
        }
    }

    let old = app.geo.info().is_none_or(|i| now() - i.built_at > 33 * 86_400);
    if settings.geoip_download && old {
        match geoip::download(app) {
            Ok(()) => app.lives().iter().for_each(|l| l.recheck()),
            Err(e) => log("downloading the country database", &e),
        }
    }
    app.check_geoip();
    splits::daily(app);
    downloads::daily(app);
    downloads::watch::wake(app);

    for (key, path) in [("disk-data", &app.config.data_dir), ("disk-media", &app.config.media_dir)]
    {
        if library::free_space(path).is_some_and(|free| free < LOW_DISK) {
            app.alert(key, AlertKind::DiskLow, None, path.display().to_string());
        } else {
            app.clear_alert(key);
        }
    }
}

/// Songs leave playlists such as "added in the last 30 days" without anybody changing something.
fn follow_time(app: &Arc<App>) {
    for live in app.lives() {
        match app.store.has_moving_rules(live.id) {
            Ok(true) => live.invalidate(),
            Ok(false) => {}
            Err(e) => tracing::error!(station = live.id, "reading the rules of playlists: {e}"),
        }
    }
}

pub fn housekeeping(app: &Weak<App>) {
    // Not in the first minute, when everything starts.
    std::thread::sleep(Duration::from_secs(60));
    loop {
        {
            let Some(app) = app.upgrade().filter(|a| !a.is_stopping()) else { return };
            follow_time(&app);
            tidy_up(&app);
        }
        std::thread::sleep(Duration::from_secs(3600));
    }
}
