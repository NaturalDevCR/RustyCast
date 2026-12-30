//! State shared by all parts of the server.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use ipnet::IpNet;
use rustycast_dsp::{Meters, Spectrum};
use rustycast_store::{AccessPolicy, LibraryStats, Store, WebhookEvent, now};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use utoipa::ToSchema;

use crate::access::{GeoIp, Rules, parse_networks};
use crate::config::Config;
use crate::downloads::{Module, ModuleStatus};
use crate::error::{ApiError, ApiResult};
use crate::library::{AnalysisProgress, AnalysisStatus};
use crate::live::{Live, StationStatus};
use crate::splits::Splitter;

/// Settings of the whole server, edited in the panel by an administrator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSettings {
    /// Shown in the panel and to other devices on the network.
    pub name: String,
    /// Address under which listeners reach this server, for example `https://radio.example.com`.
    pub public_url: String,
    /// Reverse proxies whose `X-Forwarded-*` headers are believed.
    pub trusted_proxies: Vec<String>,
    /// Who may open the panel and use the API.
    pub panel_access: AccessPolicy,
    /// Download a new DB-IP Lite country database every month.
    pub geoip_download: bool,
    /// Days for which history, audience and the audit log are kept.
    #[schema(minimum = 7, maximum = 3650)]
    pub keep_days: u32,
    /// Daily backups to keep. 0 turns them off.
    #[schema(maximum = 90)]
    pub keep_backups: u32,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: "RustyCast".into(),
            public_url: String::new(),
            trusted_proxies: Vec::new(),
            panel_access: AccessPolicy::default(),
            geoip_download: false,
            keep_days: 365,
            keep_backups: 7,
        }
    }
}

/// Settings in the form in which they are used.
pub struct Active {
    pub settings: ServerSettings,
    pub trusted: Vec<IpNet>,
    pub panel: Rules,
}

impl Active {
    pub fn new(mut settings: ServerSettings) -> Result<Self, String> {
        settings.public_url = settings.public_url.trim().trim_end_matches('/').to_owned();
        if !settings.public_url.is_empty() {
            let uri: axum::http::Uri = settings
                .public_url
                .parse()
                .map_err(|_| "the public address is not a URL".to_owned())?;
            let http = matches!(uri.scheme_str(), Some("http" | "https"));
            if !http || uri.authority().is_none() || uri.query().is_some() {
                return Err("the public address must look like https://radio.example.com".into());
            }
        }
        if settings.name.trim().is_empty() || settings.name.chars().count() > 60 {
            return Err("the name must have 1 to 60 characters".into());
        }
        if !(7..=3650).contains(&settings.keep_days) || settings.keep_backups > 90 {
            return Err("history is kept for 7 to 3650 days, and at most 90 backups".into());
        }
        let trusted = parse_networks(&settings.trusted_proxies)?;
        if trusted.iter().any(|n| n.prefix_len() == 0) {
            return Err(
                "a trusted proxy cannot be the whole internet: anybody could forge an address"
                    .into(),
            );
        }
        Ok(Self { trusted, panel: Rules::new(&settings.panel_access)?, settings })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    /// The media folder is empty or not mounted. Nothing was deleted.
    MediaUnavailable,
    /// A station has nothing to play.
    StationSilent,
    /// A station had to be restarted after a crash.
    StationRestarted,
    TrackFailed,
    /// There are country rules but no country database.
    GeoipMissing,
    /// Proxy headers arrive from an address that is not declared as a proxy.
    UndeclaredProxy,
    /// The port for Snapcast could not be opened.
    PortUnavailable,
    /// Something, probably Snapcast, wants raw audio from an address that is not on the list.
    RawAudioRefused,
    DiskLow,
    BackupFailed,
    /// One download after the other fails.
    DownloadsFailing,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Alert {
    /// Unique while the alert exists.
    pub key: String,
    pub kind: AlertKind,
    pub station: Option<i64>,
    /// File name, address or error message, depending on the kind.
    pub detail: String,
    pub at: i64,
}

/// Messages of the WebSocket at `/api/v1/events`.
#[derive(Clone, Debug, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The first message: the complete state.
    Hello {
        version: &'static str,
        server: String,
        /// Name of the server.
        name: String,
        stations: Vec<StationStatus>,
        alerts: Vec<Alert>,
    },
    /// Something about a station has changed. Contains its complete status.
    Station {
        station: Box<StationStatus>,
    },
    StationRemoved {
        station: i64,
    },
    /// The queue or the program has changed.
    Queue {
        station: i64,
    },
    /// The playlists of a station may have changed.
    Playlists {
        station: i64,
    },
    /// A sound preset was saved or deleted.
    Presets,
    /// The settings of the server have changed.
    Server {
        name: String,
    },
    /// A request was received or decided.
    Requests {
        station: i64,
    },
    /// Files were added, removed or analyzed.
    Library {
        stats: LibraryStats,
    },
    /// How far the analysis of songs is, at most once per second while there is one.
    Analysis {
        progress: AnalysisProgress,
    },
    Alerts {
        alerts: Vec<Alert>,
    },
    /// Only sent to clients that asked for it with `?meters=<station>`.
    Meters {
        station: i64,
        meters: Meters,
    },
    /// Only sent to clients that asked for it with `?spectrum=<station>`.
    Spectrum {
        station: i64,
        spectrum: Spectrum,
    },
    /// Something about the download module has changed. Only sent to administrators.
    Module {
        module: Box<ModuleStatus>,
    },
    /// Something about the downloads has changed. Ask for the list to see what. Only sent to those
    /// who may download, at most a few times per second.
    Downloads {
        /// `false`: only how far they are.
        list: bool,
        /// Whether the module can be used.
        ready: bool,
    },
    /// Something about a recording that is split has changed. Only sent to those who may split.
    Splits {
        split: i64,
    },
}

/// Something that webhooks may report.
#[derive(Clone, Debug)]
pub struct Hook {
    pub event: WebhookEvent,
    pub station: Option<i64>,
    pub data: serde_json::Value,
    pub at: i64,
}

pub struct App {
    pub config: Config,
    pub store: Store,
    /// Permanent identifier of this installation.
    pub server_id: String,
    active: RwLock<Arc<Active>>,
    pub geo: GeoIp,
    stations: RwLock<HashMap<i64, Arc<Live>>>,
    pub events: broadcast::Sender<Event>,
    pub hooks: broadcast::Sender<Hook>,
    alerts: Mutex<BTreeMap<String, Alert>>,
    pub attempts: Attempts,
    /// Code that allows the creation of the first account.
    pub setup_code: Mutex<Option<String>>,
    /// Wakes the scanner.
    pub scan: Signal,
    /// Wakes the analysis threads.
    pub analyze: Signal,
    pub analysis: AnalysisStatus,
    pub(crate) deep_signal: Signal,
    pub(crate) deep: Mutex<crate::library::deep::Status>,
    /// Held while a song request is checked and stored.
    pub requesting: Mutex<()>,
    /// Held while files and their database entries are changed together.
    pub files: Mutex<()>,
    pub downloads: Module,
    pub splits: Splitter,
    pub stopping: AtomicBool,
    pub started_at: i64,
}

pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A random string that cannot be guessed: 160 bits.
pub fn random_token() -> String {
    hex(&rand::random::<[u8; 20]>())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl App {
    pub fn new(config: Config) -> Result<Arc<Self>, Box<dyn std::error::Error + Send + Sync>> {
        for dir in [
            &config.data_dir,
            &config.media_dir,
            &config.cache_dir(),
            &config.backup_dir(),
            &config.trash_dir(),
        ] {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let store = Store::open(config.database())?;
        let server_id = match store.setting("server_id")? {
            Some(id) => id,
            None => {
                let id = random_token();
                store.set_setting("server_id", &id)?;
                id
            }
        };
        let settings = store.setting("server")?.unwrap_or_default();
        let active = Active::new(settings)?;
        let geo = GeoIp::new(config.data_dir.join("country.mmdb"));
        let deep = Mutex::new(crate::library::deep::Status::load(&store)?);
        let downloads = Module::new(&config, &store);
        Ok(Arc::new(Self {
            store,
            server_id,
            active: RwLock::new(Arc::new(active)),
            geo,
            stations: RwLock::default(),
            events: broadcast::Sender::new(512),
            hooks: broadcast::Sender::new(256),
            alerts: Mutex::default(),
            attempts: Attempts::default(),
            setup_code: Mutex::default(),
            scan: Signal::default(),
            analyze: Signal::default(),
            analysis: AnalysisStatus::default(),
            deep,
            deep_signal: Signal::default(),
            requesting: Mutex::default(),
            files: Mutex::default(),
            downloads,
            splits: Splitter::default(),
            stopping: AtomicBool::new(false),
            started_at: now(),
            config,
        }))
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    pub fn active(&self) -> Arc<Active> {
        self.active.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_active(&self, active: Active) {
        *self.active.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(active);
    }

    /// Runs database or file work without holding up the network.
    pub async fn blocking<T: Send + 'static, E: Into<ApiError> + Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Arc<Self>) -> Result<T, E> + Send + 'static,
    ) -> ApiResult<T> {
        let app = self.clone();
        tokio::task::spawn_blocking(move || f(&app))
            .await
            .map_err(ApiError::internal)?
            .map_err(Into::into)
    }

    pub fn live(&self, id: i64) -> Option<Arc<Live>> {
        self.stations.read().unwrap_or_else(|e| e.into_inner()).get(&id).cloned()
    }

    pub fn live_by_slug(&self, slug: &str) -> Option<Arc<Live>> {
        self.lives().into_iter().find(|l| l.slug() == slug)
    }

    /// All stations, sorted by name.
    pub fn lives(&self) -> Vec<Arc<Live>> {
        let mut all: Vec<_> =
            self.stations.read().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
        all.sort_by_key(|l| (l.name().to_lowercase(), l.id));
        all
    }

    pub fn add_live(&self, live: Arc<Live>) {
        self.stations.write().unwrap_or_else(|e| e.into_inner()).insert(live.id, live);
    }

    pub fn remove_live(&self, id: i64) -> Option<Arc<Live>> {
        self.stations.write().unwrap_or_else(|e| e.into_inner()).remove(&id)
    }

    /// The playlists of some station may contain other tracks than before.
    pub fn library_changed(&self) {
        for live in self.lives() {
            live.invalidate();
            live.check_song();
        }
        self.analysis.changed();
        if let Ok(stats) = self.store.library_stats() {
            self.emit(Event::Library { stats });
        }
    }

    pub fn emit(&self, event: Event) {
        // Fails only when nobody is connected.
        let _ = self.events.send(event);
    }

    pub fn alerts(&self) -> Vec<Alert> {
        let mut alerts: Vec<Alert> = lock(&self.alerts).values().cloned().collect();
        alerts.sort_by_key(|a| std::cmp::Reverse(a.at));
        alerts
    }

    pub fn alert(
        &self,
        key: &str,
        kind: AlertKind,
        station: Option<i64>,
        detail: impl Into<String>,
    ) {
        let detail = detail.into();
        {
            let mut alerts = lock(&self.alerts);
            if alerts.get(key).is_some_and(|a| a.detail == detail) {
                return;
            }
            if alerts.len() >= 200 {
                let oldest = alerts.values().min_by_key(|a| a.at).map(|a| a.key.clone());
                oldest.and_then(|k| alerts.remove(&k));
            }
            tracing::warn!(?kind, station, detail, "alert");
            let alert = Alert { key: key.to_owned(), kind, station, detail, at: now() };
            self.hook(
                WebhookEvent::Alert,
                station,
                serde_json::to_value(&alert).unwrap_or_default(),
            );
            alerts.insert(key.to_owned(), alert);
        }
        self.emit(Event::Alerts { alerts: self.alerts() });
    }

    pub fn clear_alert(&self, key: &str) -> bool {
        let removed = lock(&self.alerts).remove(key).is_some();
        if removed {
            self.emit(Event::Alerts { alerts: self.alerts() });
        }
        removed
    }

    /// Passes an event on to the webhooks.
    pub fn hook(&self, event: WebhookEvent, station: Option<i64>, data: serde_json::Value) {
        let _ = self.hooks.send(Hook { event, station, data, at: now() });
    }

    pub fn check_geoip(&self) {
        let needed = self.active().panel.uses_countries()
            || self.lives().iter().any(|l| l.access().rules.uses_countries());
        if needed && !self.geo.is_loaded() {
            self.alert("geoip", AlertKind::GeoipMissing, None, "");
        } else {
            self.clear_alert("geoip");
        }
    }
}

/// Wakes threads that wait for work.
#[derive(Default)]
pub struct Signal(Mutex<u64>, Condvar);

impl Signal {
    pub fn notify(&self) {
        *lock(&self.0) += 1;
        self.1.notify_all();
    }

    /// Waits until the signal was given after `seen`, which is then updated.
    pub fn wait(&self, seen: &mut u64, timeout: Duration) {
        let guard = lock(&self.0);
        let last = *seen;
        let (guard, _) = self
            .1
            .wait_timeout_while(guard, timeout, |n| *n == last)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *seen = *guard;
    }
}

/// Slows down whoever tries passwords.
#[derive(Default)]
pub struct Attempts(Mutex<HashMap<IpAddr, (u32, i64)>>);

impl Attempts {
    const FREE: u32 = 8;
    const WAIT_SECS: i64 = 60;

    /// IPv6 users usually own a whole /64.
    fn key(ip: IpAddr) -> IpAddr {
        match ip {
            IpAddr::V6(v6) => IpAddr::from((u128::from(v6) >> 64 << 64).to_be_bytes()),
            v4 => v4,
        }
    }

    /// Seconds to wait before the next attempt.
    pub fn wait(&self, ip: IpAddr) -> Option<i64> {
        let (count, last) = lock(&self.0).get(&Self::key(ip)).copied()?;
        let left = last + Self::WAIT_SECS - now();
        (count >= Self::FREE && left > 0).then_some(left)
    }

    pub fn failed(&self, ip: IpAddr) {
        let mut all = lock(&self.0);
        if all.len() > 10_000 {
            all.retain(|_, (_, last)| now() - *last < Self::WAIT_SECS);
        }
        let entry = all.entry(Self::key(ip)).or_insert((0, now()));
        if now() - entry.1 > 10 * Self::WAIT_SECS {
            entry.0 = 0;
        }
        *entry = (entry.0 + 1, now());
    }

    pub fn succeeded(&self, ip: IpAddr) {
        lock(&self.0).remove(&Self::key(ip));
    }
}
