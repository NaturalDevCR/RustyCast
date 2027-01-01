//! A station on air: connects the engine with the program, the database and the listeners.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use jiff::{Timestamp, tz::TimeZone};
use rustycast_dsp::{DspSettings, Preset};
use rustycast_engine::{
    self as engine, Beats, EndReason, Format, MixerEvent, StartDelay, StationConfig, StationEvent,
    StationState, TrackRequest, TrackSource, beat_match,
};
use rustycast_media::Energy;
use rustycast_scheduler::{
    Decision, Inputs, Planner, Played, Relaxed, Rules, Source, State, TrackFacts, same_mood,
};
use rustycast_store::{
    NewHistory, Station, StationAccess, Store, StoreError, Track, WebhookEvent, now,
};
use serde::Serialize;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;

use crate::access::{self, Verdict};
use crate::app::{AlertKind, App, Event, lock};
use crate::error::{ApiError, ApiResult};

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StationStatus {
    /// Active matching mode. Disabled stations keep their previous counts.
    pub beat_mode: Option<engine::BeatMode>,
    /// Persisted song transitions per mode. Skips, jingles and previews are excluded.
    pub beat_stats_by_mode: BTreeMap<engine::BeatMode, BTreeMap<engine::BeatOutcome, u64>>,
    /// Combined totals for clients predating the per-mode breakdown.
    pub beat_stats: BTreeMap<engine::BeatOutcome, u64>,
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    #[schema(value_type = String, example = "playing")]
    pub state: StationState,
    /// Paused by hand.
    pub paused: bool,
    /// Silent because of its closing hours.
    pub closed: bool,
    pub volume: f32,
    /// Name of the sound preset of the station, if it has not been modified.
    pub preset: Option<String>,
    /// Takes the place of the sound of the station while a playlist with its own preset plays.
    pub playlist_sound: Option<PlaylistSound>,
    pub listeners: u32,
    pub now: Option<NowPlaying>,
    /// Playlist that somebody switched to.
    pub manual: Option<ManualPlaylist>,
    /// Only playlists of this mood, and those without any, are used. `null` means all.
    pub mood: Option<String>,
    /// Moods that can be chosen, from the playlists of the station.
    pub moods: Vec<String>,
    pub streams: Vec<StreamInfo>,
    /// Address of the HLS playlist.
    pub hls: Option<String>,
    /// Address of the public player.
    pub page: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct PlaylistSound {
    pub playlist: i64,
    /// Name of the playlist.
    pub name: String,
    /// Name of the preset.
    pub preset: String,
    #[serde(skip)]
    pub dsp: DspSettings,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct NowPlaying {
    /// Id of the history entry.
    pub history: i64,
    pub track: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Address of the cover, if there is one.
    pub artwork: Option<String>,
    /// Seconds from the beginning of the file.
    pub position: f64,
    /// Actual entry chosen for this play, in file seconds.
    pub cue_in: f64,
    pub duration: Option<f64>,
    pub bpm: Option<f64>,
    /// For example `8A`.
    pub key: Option<String>,
    /// From 1 (very calm) to 10.
    pub energy: Option<f32>,
    pub started_at: i64,
    pub source: Source,
    pub playlist: String,
    pub jingle: bool,
    pub relaxed: Relaxed,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ManualPlaylist {
    pub playlist: i64,
    pub name: String,
    /// `null` means until it is canceled.
    pub until: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StreamInfo {
    pub output: String,
    /// `mp3`, `opus` or `flac`.
    pub format: &'static str,
    /// In kbit/s.
    pub bitrate: Option<u32>,
    pub mime: &'static str,
    /// Relative to the server unless a public address is configured.
    pub url: String,
}

/// Forecast for the panel. The server renders the transition itself on demand.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct TransitionPreview {
    pub kind: engine::TransitionKind,
    pub fade_in: f64,
    pub fade_out: f64,
    pub stem_vocal: bool,
    pub stem_bass: bool,
    pub from_track: i64,
    pub from_time: f64,
    pub overlap: f64,
    pub speed: f64,
    pub outgoing_speed: f64,
    pub bass_swap: bool,
    /// The sound of the station or of a playlist differs between the two songs.
    pub sound_change: bool,
    /// Another value means that the processing before or after the transition is no longer the
    /// same. Says nothing else, and differs after a restart.
    pub sound: String,
    pub from_gain: f32,
    pub to_gain: f32,
}

/// An entry of the upcoming queue.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UpcomingTrack {
    /// Forecast only. The live counters advance when the transition actually happens.
    pub beat_outcome: Option<engine::BeatOutcome>,
    pub selection: rustycast_scheduler::Selection,
    /// Effective start in file time. The library cue is never overwritten.
    pub cue_in: f64,
    pub entry: Option<rustycast_cues::SectionKind>,
    pub transition_confidence: Option<f32>,
    pub preview: Option<TransitionPreview>,
    pub reason: rustycast_scheduler::Reason,
    /// Expected start, in seconds since 1970.
    pub at: i64,
    pub track: i64,
    pub title: String,
    pub artist: String,
    pub artwork: Option<String>,
    pub seconds: f64,
    pub bpm: Option<f64>,
    /// For example `8A`.
    pub key: Option<String>,
    /// From 1 (very calm) to 10.
    pub energy: Option<f32>,
    /// Its beats are going to match those of the song before.
    pub beat_match: bool,
    pub source: Source,
    pub playlist: String,
    pub jingle: bool,
    pub relaxed: Relaxed,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListenerInfo {
    pub id: u64,
    pub ip: String,
    pub country: Option<String>,
    /// Output name, `hls` or `pcm`.
    pub output: String,
    pub agent: String,
    pub since: i64,
}

/// Access settings in the form in which they are used.
pub struct LiveAccess {
    pub config: StationAccess,
    pub rules: access::Rules,
    pub pcm: Vec<ipnet::IpNet>,
}

impl LiveAccess {
    pub fn new(config: StationAccess) -> Result<Self, String> {
        let pcm = access::parse_networks(&config.pcm.allow)?;
        if config.pcm.enabled && pcm.is_empty() {
            return Err("raw audio has no login, so it needs a list of allowed addresses".into());
        }
        if config.pcm.enabled && config.pcm.port < 1024 {
            return Err("the port for raw audio must be 1024 or higher".into());
        }
        if !config.token.chars().all(|c| c.is_ascii_alphanumeric()) || config.token.len() > 64 {
            return Err("the token may only contain letters and digits".into());
        }
        Ok(Self { rules: access::Rules::new(&config.policy)?, pcm, config })
    }

    /// Without rules, caches in front of the server may keep copies.
    pub fn is_open(&self) -> bool {
        self.rules.is_open() && self.config.token.is_empty()
    }
}

struct ListenerEntry {
    ip: IpAddr,
    info: ListenerInfo,
    cancel: CancellationToken,
    /// HLS players come back regularly instead of staying connected.
    seen: Option<Instant>,
}

/// Longer than two segments: after that, an HLS player is gone.
const HLS_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Listeners {
    next: AtomicU64,
    map: Mutex<HashMap<u64, ListenerEntry>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Full;

impl Listeners {
    pub fn count(&self) -> u32 {
        lock(&self.map).len() as u32
    }

    pub fn list(&self) -> Vec<ListenerInfo> {
        let mut all: Vec<_> = lock(&self.map).values().map(|e| e.info.clone()).collect();
        all.sort_by_key(|l| std::cmp::Reverse(l.since));
        all
    }

    pub fn kick(&self, id: u64) -> bool {
        lock(&self.map).remove(&id).map(|e| e.cancel.cancel()).is_some()
    }

    fn add(
        &self,
        limits: &StationAccess,
        ip: IpAddr,
        country: Option<String>,
        output: &str,
        agent: &str,
    ) -> Result<(u64, CancellationToken), Full> {
        let mut map = lock(&self.map);
        let hls = output == "hls";
        if hls
            && let Some((id, e)) = map
                .iter_mut()
                .find(|(_, e)| e.seen.is_some() && e.ip == ip && e.info.agent == agent)
        {
            e.seen = Some(Instant::now());
            return Ok((*id, e.cancel.clone()));
        }
        let same = map.values().filter(|e| e.ip == ip).count() as u32;
        let full = |limit: u32, n: u32| limit > 0 && n >= limit;
        if output != "pcm"
            && (full(limits.max_listeners, map.len() as u32)
                || full(limits.max_listeners_per_ip, same))
        {
            return Err(Full);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let cancel = CancellationToken::new();
        let info = ListenerInfo {
            id,
            ip: ip.to_string(),
            country,
            output: output.into(),
            agent: agent.chars().take(200).collect(),
            since: now(),
        };
        let seen = hls.then(Instant::now);
        map.insert(id, ListenerEntry { ip, info, cancel: cancel.clone(), seen });
        Ok((id, cancel))
    }

    fn expire(&self) {
        lock(&self.map).retain(|_, e| e.seen.is_none_or(|t| t.elapsed() < HLS_TIMEOUT));
    }

    /// Disconnects everybody for whom `allowed` is false.
    fn recheck(&self, allowed: impl Fn(IpAddr, &str) -> bool) {
        lock(&self.map).retain(|_, e| {
            let keep = allowed(e.ip, &e.info.output);
            if !keep {
                e.cancel.cancel();
            }
            keep
        });
    }

    fn clear(&self) {
        self.recheck(|_, _| false);
    }
}

/// Takes the listener off the list when the connection ends.
pub struct ListenerGuard {
    live: Arc<Live>,
    id: u64,
    pub cancel: CancellationToken,
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        lock(&self.live.listeners.map).remove(&self.id);
    }
}

#[derive(Clone)]
struct Play {
    track: Track,
    decision: Decision,
    playlist: String,
}

struct Program {
    rules: Arc<Rules>,
    names: Arc<HashMap<i64, String>>,
    planner: Planner,
    /// The latest choice. It remains here while it is on air, until the next one is made.
    prepared: Option<Prepared>,
}

struct Prepared {
    instance: i64,
    /// The planner as it was before this choice.
    before: Planner,
    /// The queue has changed, so the engine is about to give this track back.
    stale: bool,
}

struct Current {
    now: NowPlaying,
    instance: i64,
}

pub struct Live {
    beat_stats: Mutex<rustycast_store::BeatStats>,
    pub id: i64,
    app: Weak<App>,
    station: RwLock<Arc<Station>>,
    access: RwLock<Arc<LiveAccess>>,
    engine: RwLock<Option<Arc<engine::Station>>>,
    program: Mutex<Option<Program>>,
    /// The rules have to be read again.
    dirty: AtomicBool,
    plays: Mutex<VecDeque<(i64, Play)>>,
    instance: AtomicU64,
    current: Mutex<Option<Current>>,
    manual: Mutex<Option<ManualPlaylist>>,
    closed: AtomicBool,
    pub listeners: Listeners,
    /// Last number of listeners that was announced.
    announced: AtomicU32,
    mood: Mutex<Option<String>>,
    /// All that the playlists have.
    moods: Mutex<Vec<String>>,
    /// Sound of the station, which can come from the schedule.
    sound: Mutex<(DspSettings, Option<String>)>,
    playlist_sound: Mutex<Option<PlaylistSound>>,
    slot: Mutex<Option<usize>>,
}

/// The panel waits a little longer before it makes a preview of its own.
const AUDITION_TIMEOUT: Duration = Duration::from_secs(45);

/// To notice that a sound has changed without sending all of its settings.
fn fingerprint(sounds: &[DspSettings]) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    format!("{sounds:?}").hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// For changes that do not come with a new track.
const SOUND_FADE_SECS: f32 = 2.0;

pub fn preset_id(preset: Preset) -> String {
    serde_json::to_value(preset)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Finds a preset by the name of a built-in one or the number of a custom one.
pub fn find_preset(store: &Store, id: &str) -> Result<Option<(String, DspSettings)>, StoreError> {
    if let Some(p) = Preset::ALL.into_iter().find(|p| preset_id(*p) == id) {
        return Ok(Some((id.to_owned(), DspSettings::preset(p))));
    }
    let custom = store.presets()?.into_iter().find(|p| p.0.to_string() == id);
    Ok(custom.map(|(_, name, dsp)| (name, dsp)))
}

fn preset_name(store: &Store, dsp: &DspSettings) -> Option<String> {
    let builtin = Preset::ALL.into_iter().find(|p| DspSettings::preset(*p) == *dsp).map(preset_id);
    builtin.or_else(|| store.presets().ok()?.into_iter().find(|p| p.2 == *dsp).map(|p| p.1))
}

pub fn timezone(name: &str) -> Result<TimeZone, String> {
    if name.is_empty() {
        return Ok(TimeZone::system());
    }
    TimeZone::get(name).map_err(|_| format!("`{name}` is not a time zone"))
}

/// The own sound of a playlist, if it has any.
fn find_playlist_sound(app: &App, playlist: Option<i64>) -> Option<PlaylistSound> {
    let id = playlist?;
    let playlist = app.store.playlist(id).ok()?;
    let (preset, dsp) = find_preset(&app.store, &playlist.settings.preset?).ok()??;
    Some(PlaylistSound { playlist: id, name: playlist.name, preset, dsp })
}

/// Whether the sound follows this track. A short announcement between two songs is no reason to
/// change the sound twice.
fn decides_sound(app: &App, d: Decision) -> bool {
    !d.jingle
        || d.source
            .playlist()
            .and_then(|p| app.store.playlist(p).ok())
            .is_some_and(|p| p.settings.preset.is_some())
}

/// The sound changes along with the songs.
fn sound_fade_secs(crossfade: f64) -> f32 {
    (crossfade as f32).clamp(0.3, 12.0)
}

/// The entry of the sound schedule that applies.
fn sound_slot(station: &Station, time: Timestamp) -> Option<usize> {
    let tz = timezone(&station.settings.timezone).unwrap_or(TimeZone::UTC);
    station
        .settings
        .dsp_schedule
        .iter()
        .position(|s| rustycast_scheduler::is_active(std::slice::from_ref(&s.window), time, &tz))
}

/// The sound that the schedule turns on. Without an entry it is that of the settings.
fn slot_sound(store: &Store, station: &Station, slot: Option<usize>) -> DspSettings {
    match slot.map(|i| find_preset(store, &station.settings.dsp_schedule[i].preset)) {
        Some(Ok(Some((_, dsp)))) => dsp,
        _ => station.dsp,
    }
}

#[derive(Debug)]
struct BeatLibrary {
    data: HashMap<i64, rustycast_store::BeatData>,
    mode: engine::BeatMode,
    adaptive: bool,
    phrases: bool,
    fade: f64,
}

impl rustycast_scheduler::BeatPlanner for BeatLibrary {
    fn fits(
        &self,
        before: rustycast_scheduler::Mix,
        next: rustycast_scheduler::Mix,
    ) -> Option<bool> {
        let request = |m: rustycast_scheduler::Mix| {
            let data = self.data.get(&m.track)?;
            let energy = m
                .energy
                .zip(m.energy_start)
                .zip(m.energy_end)
                .map(|((whole, start), end)| Energy { whole, start, end });
            Some(TrackRequest {
                cue_in: f64::from(m.start),
                cue_out: data.end,
                mix_at: data.mix_at,
                crossfade: true,
                smart: self.adaptive.then(|| m.smart()),
                beat_mode: self.mode,
                beats: Some(Beats {
                    profiles: data.profiles.clone(),
                    phrases: if self.phrases && data.beats.bars {
                        data.phrases.clone()
                    } else {
                        vec![]
                    },
                    grid: data.beats.grid.clone(),
                    bars: data.beats.bars,
                    key: rustycast_media::MusicalKey::from_index(i64::from(m.key?))?,
                    energy,
                    mix_at: data.manual,
                }),
                ..Default::default()
            })
        };
        if before.key.is_none() || next.key.is_none() || !before.energy_fits(&next) {
            return Some(false);
        }
        Some(beat_match(&request(before)?, &request(next)?, self.fade).is_some())
    }
}

fn load_rules(
    store: &Store,
    station: &Station,
) -> Result<(Rules, HashMap<i64, String>), StoreError> {
    let mut names = HashMap::new();
    let mut playlists = Vec::new();
    for p in store.playlists(station.id)?.into_iter().filter(|p| p.enabled) {
        names.insert(p.id, p.name);
        playlists.push(rustycast_scheduler::Playlist {
            id: p.id,
            kind: p.settings.kind,
            order: p.settings.order,
            windows: p.settings.windows,
            priority: p.settings.priority,
            interrupt: p.settings.interrupt,
            jingle: p.settings.jingle,
            moods: p.settings.moods,
            tracks: store
                .personalized_candidates(
                    p.id,
                    !p.settings.jingle
                        && station.settings.auto_dj.entry.mode
                            != rustycast_scheduler::EntryMode::Original,
                    station.settings.auto_dj.entry.learn,
                )?
                .into(),
        });
    }
    let clockwheels = store.clockwheels(station.id)?.into_iter().filter(|w| w.enabled);
    let settings = &station.settings;
    let dj = &settings.auto_dj;
    let beat_planner = if settings.beat_match
        && settings.crossfade_secs > 0.
        && dj.beat_mode != engine::BeatMode::Conservative
    {
        let mut ids: Vec<_> = playlists
            .iter()
            .filter(|p| !p.jingle)
            .flat_map(|p| p.tracks.iter())
            .filter(|t| t.mix.reliable_beats && t.mix.key.is_some())
            .map(|t| t.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        Some(Arc::new(BeatLibrary {
            data: store.beat_library(&ids)?,
            mode: dj.beat_mode,
            fade: settings.crossfade_secs,
            adaptive: dj.entry.mode.adaptive(),
            phrases: dj.entry.mode != rustycast_scheduler::EntryMode::Original
                && dj.entry.align_phrases,
        }) as Arc<dyn rustycast_scheduler::BeatPlanner>)
    } else {
        None
    };
    let rules = Rules {
        beat_planner,
        timezone: timezone(&settings.timezone).unwrap_or(TimeZone::UTC),
        closed: settings.closed.clone(),
        separation: settings.separation,
        playlists,
        clockwheels: clockwheels
            .map(|w| rustycast_scheduler::Clockwheel {
                id: w.id,
                windows: w.settings.windows,
                priority: w.settings.priority,
                interrupt: w.settings.interrupt,
                steps: w.settings.steps,
            })
            .collect(),
        request_windows: settings.requests.windows.clone(),
        songs_between_requests: settings.requests.songs_between,
        dj: settings.auto_dj.clone(),
        crossfade: settings.crossfade_secs as f32,
        beat_match: settings.beat_match,
        harmonic: settings.harmonic.enabled.then_some(settings.harmonic.tempo_percent / 100.0),
    };
    Ok((rules, names))
}

fn load_planner(store: &Store, id: i64) -> Result<Planner, StoreError> {
    let time = Timestamp::now();
    let state = store.planner_state(id)?.unwrap_or_else(|| State::new(rand::random(), time));
    let week = rustycast_scheduler::Separation::MAX_MINUTES as i64 * 60;
    let recent = store.recent_plays(id, now() - week)?.into_iter().map(|p| Played {
        tags: p.tags,
        at: Timestamp::from_second(p.at).unwrap_or(time),
        track: p.track,
        artists: p.artists,
        title: p.title.into(),
    });
    let mut planner = Planner::new(state, recent);
    planner.restarted(time);
    Ok(planner)
}

impl Program {
    /// Applies a change that has to survive if the prepared track is given back.
    fn change(&mut self, f: impl Fn(&mut Planner)) {
        f(&mut self.planner);
        if let Some(prepared) = &mut self.prepared {
            f(&mut prepared.before);
        }
    }

    /// The choice that has not started yet.
    fn waiting(&self, on_air: Option<i64>) -> Option<&Prepared> {
        self.prepared.as_ref().filter(|p| Some(p.instance) != on_air)
    }
}

impl Live {
    /// Loads a station and starts it if it is enabled. Blocks on the database.
    pub fn open(app: &Arc<App>, id: i64) -> ApiResult<Arc<Self>> {
        let station = app.store.station(id)?;
        let access = LiveAccess::new(station.access.clone()).map_err(ApiError::internal)?;
        let sound = (station.dsp, preset_name(&app.store, &station.dsp));
        let mood = app.store.planner_state(id)?.and_then(|s| s.mood);
        let moods = app.store.moods(id)?;
        let live = Arc::new(Self {
            beat_stats: Mutex::new(app.store.beat_stats(id)?),
            id,
            app: Arc::downgrade(app),
            station: RwLock::new(Arc::new(station)),
            access: RwLock::new(Arc::new(access)),
            engine: RwLock::default(),
            program: Mutex::default(),
            dirty: AtomicBool::new(true),
            plays: Mutex::default(),
            instance: AtomicU64::new(1),
            current: Mutex::default(),
            manual: Mutex::default(),
            mood: Mutex::new(mood),
            moods: Mutex::new(moods),
            closed: AtomicBool::new(false),
            listeners: Listeners::default(),
            announced: AtomicU32::new(0),
            sound: Mutex::new(sound),
            playlist_sound: Mutex::default(),
            slot: Mutex::default(),
        });
        app.add_live(live.clone());
        live.tick();
        live.start()?;
        live.announce();
        Ok(live)
    }

    fn app(&self) -> Option<Arc<App>> {
        self.app.upgrade()
    }

    pub fn station(&self) -> Arc<Station> {
        self.station.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn slug(&self) -> String {
        self.station().slug.clone()
    }

    pub fn name(&self) -> String {
        self.station().name.clone()
    }

    pub fn access(&self) -> Arc<LiveAccess> {
        self.access.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn engine(&self) -> Option<Arc<engine::Station>> {
        self.engine.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn start(self: &Arc<Self>) -> ApiResult<()> {
        let station = self.station();
        if !station.enabled {
            return Ok(());
        }
        let config = StationConfig {
            name: station.name.clone(),
            outputs: station.settings.outputs.clone(),
            hls: station.settings.hls,
            pcm: station.access.pcm.enabled.then_some(station.access.pcm.depth),
            crossfade_secs: station.settings.crossfade_secs,
            beat_match: station.settings.beat_match,
            bass_swap: station.settings.auto_dj.bass_swap,
            dsp: self.heard(),
            volume: station.volume,
        };
        let engine = engine::Station::start(config, Box::new(ProgramSource(self.clone())))
            .map_err(|e| ApiError::invalid(e.to_string()))?;
        if station.paused || self.closed.load(Ordering::Acquire) {
            engine.pause();
        }
        let events = engine.events();
        *self.engine.write().unwrap_or_else(|e| e.into_inner()) = Some(engine);
        let live = self.clone();
        tokio::spawn(live.follow(events));
        Ok(())
    }

    /// Ends the audio and disconnects all listeners.
    pub fn stop(&self) {
        let engine = self.engine.write().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(engine) = engine {
            engine.stop();
        }
        self.listeners.clear();
        *lock(&self.current) = None;
        *lock(&self.program) = None;
        if let Some(app) = self.app() {
            app.clear_alert(&format!("silent-{}", self.id));
        }
    }

    /// Adopts new settings from the database. Restarts the audio only if that is unavoidable.
    pub fn reload(self: &Arc<Self>) -> ApiResult<()> {
        let Some(app) = self.app() else { return Ok(()) };
        let new = app.store.station(self.id)?;
        let access = LiveAccess::new(new.access.clone()).map_err(ApiError::invalid)?;
        let old = self.station();
        let restart = old.enabled != new.enabled
            || old.settings.outputs != new.settings.outputs
            || old.settings.hls != new.settings.hls
            || old.access.pcm != new.access.pcm;
        if old.settings.dsp_schedule != new.settings.dsp_schedule {
            *lock(&self.slot) = None;
        }
        let bass_swap = new.settings.auto_dj.bass_swap;
        let (crossfade, beats) = (new.settings.crossfade_secs, new.settings.beat_match);
        *self.station.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(new);
        *self.access.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(access);
        self.recheck();
        if restart {
            self.stop();
            self.dirty.store(true, Ordering::Release);
            self.tick();
            self.start()?;
        } else {
            if let Some(engine) = self.engine() {
                engine.set_mixing(crossfade, beats, bass_swap);
            }
            self.invalidate();
        }
        app.check_geoip();
        self.announce();
        Ok(())
    }

    /// Disconnects listeners who are no longer allowed.
    pub fn recheck(&self) {
        let Some(app) = self.app() else { return };
        let access = self.access();
        self.listeners.recheck(|ip, output| match output {
            "pcm" => access::contains(&access.pcm, ip),
            _ => access.rules.check(ip, &app.geo) == Verdict::Allowed,
        });
    }

    /// The program has changed: decide again what comes next.
    pub fn invalidate(&self) {
        self.dirty.store(true, Ordering::Release);
        self.check_moods();
        self.refresh();
        if let Some(app) = self.app() {
            app.emit(Event::Playlists { station: self.id });
        }
    }

    /// The song on air may have been analyzed or corrected since it began.
    pub fn check_song(&self) {
        let Some(app) = self.app() else { return };
        let Some(id) = lock(&self.current).as_ref().map(|c| c.now.track) else { return };
        let Ok(track) = app.store.track(id) else { return };
        let new = (track.tempo.value, track.key.value.map(String::from), track.energy.value);
        let changed = match &mut *lock(&self.current) {
            Some(Current { now, .. }) if now.track == id => {
                let old = (now.bpm, now.key.clone(), now.energy);
                (now.bpm, now.key, now.energy) = new.clone();
                old != new
            }
            _ => false,
        };
        if changed {
            self.announce();
        }
    }

    /// The playlists decide which moods there are.
    fn check_moods(&self) {
        let Some(moods) = self.app().and_then(|a| a.store.moods(self.id).ok()) else { return };
        let changed = std::mem::replace(&mut *lock(&self.moods), moods.clone()) != moods;
        // A mood that nobody can choose any more would only hide playlists.
        let had = lock(&self.mood).is_some();
        let gone = had && self.mood().is_none();
        if gone && let Err(e) = self.set_mood(None) {
            tracing::error!(station = self.id, "ending a mood: {}", e.message);
        } else if changed && !gone {
            self.announce();
        }
    }

    /// The current mood, spelled as in the list.
    fn mood(&self) -> Option<String> {
        let mood = lock(&self.mood).clone()?;
        lock(&self.moods).iter().find(|m| same_mood(m, &mood)).cloned()
    }

    /// The queue or the requests have changed.
    pub fn refresh(&self) {
        if let Some(prepared) = lock(&self.program).as_mut().and_then(|p| p.prepared.as_mut()) {
            prepared.stale = true;
        }
        if let Some(engine) = self.engine() {
            engine.refresh();
        }
        if let Some(app) = self.app() {
            app.emit(Event::Queue { station: self.id });
        }
    }

    pub fn join(
        self: &Arc<Self>,
        ip: IpAddr,
        output: &str,
        agent: &str,
    ) -> Result<ListenerGuard, Full> {
        let country = self.app().and_then(|a| a.geo.country(ip));
        let access = self.access();
        let (id, cancel) = self.listeners.add(&access.config, ip, country, output, agent)?;
        Ok(ListenerGuard { live: self.clone(), id, cancel })
    }

    /// Notes that an HLS player is still there.
    pub fn touch(&self, ip: IpAddr, agent: &str) -> Result<(), Full> {
        let country = self.app().and_then(|a| a.geo.country(ip));
        self.listeners.add(&self.access().config, ip, country, "hls", agent).map(|_| ())
    }

    pub fn status(&self) -> StationStatus {
        let station = self.station();
        let access = self.access();
        let engine = self.engine();
        let base = self.app().map(|a| a.active().settings.public_url.clone()).unwrap_or_default();
        let token = match access.config.token.as_str() {
            "" => String::new(),
            token => format!("?token={token}"),
        };
        let state = engine.as_ref().map_or(StationState::Stopped, |e| e.now().borrow().state);
        let position = engine.as_ref().map(|e| e.now().borrow().position);
        let now = lock(&self.current).as_ref().map(|c| {
            let mut now = c.now.clone();
            now.position = position.unwrap_or(now.position);
            now
        });
        let slug = &station.slug;
        let streams = station.settings.outputs.iter().map(|o| StreamInfo {
            output: o.id.clone(),
            format: match o.format {
                Format::Mp3 { .. } => "mp3",
                Format::Opus { .. } => "opus",
                Format::Flac => "flac",
            },
            bitrate: match o.format {
                Format::Mp3 { bitrate } | Format::Opus { bitrate } => Some(bitrate),
                Format::Flac => None,
            },
            mime: o.format.mime(),
            url: format!("{base}/listen/{slug}/{}{token}", o.id),
        });
        let has_mp3 =
            station.settings.outputs.iter().any(|o| matches!(o.format, Format::Mp3 { .. }));
        let beat_stats_by_mode = lock(&self.beat_stats).clone();
        let mut beat_stats = BTreeMap::new();
        for (&outcome, &count) in beat_stats_by_mode.values().flatten() {
            *beat_stats.entry(outcome).or_default() += count;
        }
        StationStatus {
            beat_mode: station.settings.beat_match.then_some(station.settings.auto_dj.beat_mode),
            beat_stats_by_mode,
            beat_stats,
            id: self.id,
            slug: slug.clone(),
            name: station.name.clone(),
            description: station.description.clone(),
            enabled: station.enabled,
            state,
            paused: station.paused,
            closed: self.closed.load(Ordering::Acquire),
            volume: station.volume,
            preset: lock(&self.sound).1.clone(),
            playlist_sound: lock(&self.playlist_sound).clone(),
            listeners: self.listeners.count(),
            now: if state == StationState::Playing { now } else { None },
            manual: lock(&self.manual).clone(),
            mood: self.mood(),
            moods: lock(&self.moods).clone(),
            streams: streams.collect(),
            hls: (station.settings.hls && has_mp3)
                .then(|| format!("{base}/hls/{slug}/live.m3u8{token}")),
            page: station.settings.public_page.then(|| format!("{base}/p/{slug}{token}")),
        }
    }

    /// Tells all connected clients about the current state.
    pub fn announce(&self) {
        if let Some(app) = self.app() {
            app.emit(Event::Station { station: Box::new(self.status()) });
        }
    }

    pub fn set_paused(&self, paused: bool) -> ApiResult<()> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        app.store.set_station_paused(self.id, paused)?;
        self.edit(|s| s.paused = paused);
        self.apply_pause();
        self.announce();
        Ok(())
    }

    fn edit(&self, f: impl FnOnce(&mut Station)) {
        let mut guard = self.station.write().unwrap_or_else(|e| e.into_inner());
        let mut station = (**guard).clone();
        f(&mut station);
        *guard = Arc::new(station);
    }

    fn apply_pause(&self) {
        if let Some(engine) = self.engine() {
            if self.station().paused || self.closed.load(Ordering::Acquire) {
                engine.pause();
            } else {
                engine.resume();
            }
        }
    }

    pub fn set_volume(&self, volume: f32) -> ApiResult<()> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        app.store.set_station_volume(self.id, volume)?;
        self.edit(|s| s.volume = volume);
        if let Some(engine) = self.engine() {
            engine.set_volume(volume);
        }
        self.announce();
        Ok(())
    }

    pub fn dsp(&self) -> DspSettings {
        lock(&self.sound).0
    }

    /// What is heard: the sound of the playlist on air, or else that of the station.
    fn heard(&self) -> DspSettings {
        let playlist = lock(&self.playlist_sound).as_ref().map(|p| p.dsp);
        playlist.unwrap_or_else(|| self.dsp())
    }

    /// Changes the sound of the station immediately. With `save` it also becomes the permanent
    /// setting. Whoever does that wants to hear it: a playlist with its own sound gets it back
    /// with its next track.
    pub fn set_dsp(&self, dsp: DspSettings, save: bool) -> ApiResult<()> {
        self.change_sound(dsp, save)?;
        if let Some(engine) = self.engine() {
            engine.set_dsp(dsp);
        }
        if lock(&self.playlist_sound).take().is_some() {
            self.announce();
        }
        Ok(())
    }

    fn change_sound(&self, dsp: DspSettings, save: bool) -> ApiResult<()> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        dsp.validate().map_err(|e| ApiError::invalid(e.to_string()))?;
        if save {
            app.store.set_station_dsp(self.id, &dsp)?;
            self.edit(|s| s.dsp = dsp);
        }
        let name = preset_name(&app.store, &dsp);
        let renamed = {
            let mut sound = lock(&self.sound);
            let renamed = sound.1 != name;
            *sound = (dsp, name);
            renamed
        };
        if renamed {
            self.announce();
        }
        Ok(())
    }

    /// Uses the preset of a playlist, or the sound of the station if there is none.
    fn use_playlist_sound(&self, app: &App, playlist: Option<i64>, fade_secs: f32) {
        let wanted = find_playlist_sound(app, playlist);
        let changed = {
            let mut sound = lock(&self.playlist_sound);
            let changed = *sound != wanted;
            *sound = wanted;
            changed
        };
        if changed {
            if let Some(engine) = self.engine() {
                engine.fade_dsp(self.heard(), fade_secs);
            }
            self.announce();
        }
    }

    /// The settings of a playlist or a preset have changed.
    pub fn refresh_sound(&self) {
        let playlist = lock(&self.playlist_sound).as_ref().map(|p| p.playlist);
        let on_air = lock(&self.current).as_ref().filter(|c| !c.now.jingle).map(|c| c.now.source);
        if let Some(app) = self.app() {
            let playlist = on_air.and_then(|s| s.playlist()).or(playlist);
            self.use_playlist_sound(&app, playlist, SOUND_FADE_SECS);
        }
    }

    /// Plays one playlist until `until`, or indefinitely. `None` returns to the program.
    pub fn set_manual(&self, choice: Option<(i64, String, Option<i64>)>) -> ApiResult<()> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        let state = choice
            .as_ref()
            .map(|(id, _, until)| (*id, until.and_then(|t| Timestamp::from_second(t).ok())));
        self.with_program(&app, |p| {
            p.change(|planner| planner.state.manual = state);
            Ok(app.store.set_planner_state(self.id, &p.planner.state)?)
        })?;
        *lock(&self.manual) =
            choice.map(|(playlist, name, until)| ManualPlaylist { playlist, name, until });
        self.refresh();
        self.announce();
        Ok(())
    }

    /// Uses only the playlists of a mood and those without any. `None` uses all.
    pub fn set_mood(&self, mood: Option<&str>) -> ApiResult<()> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        let mood = match mood {
            Some(mood) => {
                let known = lock(&self.moods).iter().find(|m| same_mood(m, mood)).cloned();
                Some(known.ok_or_else(|| ApiError::invalid("no playlist has this mood"))?)
            }
            None => None,
        };
        self.with_program(&app, |p| {
            p.change(|planner| planner.state.mood.clone_from(&mood));
            Ok(app.store.set_planner_state(self.id, &p.planner.state)?)
        })?;
        *lock(&self.mood) = mood;
        self.refresh();
        self.announce();
        Ok(())
    }

    /// Keeps a track from playing in the near future.
    pub fn exclude(&self, track: i64) -> ApiResult<()> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        self.with_program(&app, |p| {
            p.change(|planner| planner.veto(track, Timestamp::now()));
            Ok(())
        })?;
        self.refresh();
        Ok(())
    }

    /// Why anti-repetition forbids a request, if it does.
    pub fn conflict(&self, facts: &TrackFacts) -> ApiResult<Option<Relaxed>> {
        let app = self.app().ok_or_else(ApiError::not_found)?;
        let on_air = lock(&self.current).as_ref().map(|c| c.instance);
        self.with_program(&app, |p| {
            // What is only prepared has not been heard, and gives way to a request.
            let planner = p.waiting(on_air).map_or(&p.planner, |w| &w.before);
            Ok(planner.conflict(&p.rules, facts, Timestamp::now()))
        })
    }

    /// Runs `f` with an up-to-date program.
    fn with_program<T>(
        &self,
        app: &App,
        f: impl FnOnce(&mut Program) -> ApiResult<T>,
    ) -> ApiResult<T> {
        let mut guard = lock(&self.program);
        let stale = self.dirty.swap(false, Ordering::AcqRel);
        if stale || guard.is_none() {
            let loaded = load_rules(&app.store, &self.station()).and_then(|(rules, names)| {
                let (rules, names) = (Arc::new(rules), Arc::new(names));
                match &mut *guard {
                    Some(program) => (program.rules, program.names) = (rules, names),
                    None => {
                        let planner = load_planner(&app.store, self.id)?;
                        let manual = planner.state.manual;
                        *lock(&self.manual) = manual.and_then(|(playlist, until)| {
                            let name = names.get(&playlist)?.clone();
                            Some(ManualPlaylist {
                                playlist,
                                name,
                                until: until.map(|t| t.as_second()),
                            })
                        });
                        *guard = Some(Program { rules, names, planner, prepared: None });
                    }
                }
                Ok(())
            });
            if let Err(e) = loaded {
                self.dirty.store(true, Ordering::Release);
                // The rules from before are better than silence.
                if guard.is_none() {
                    return Err(e.into());
                }
                tracing::error!(station = self.id, "using the previous program: {e}");
            }
        }
        f(guard.as_mut().expect("just loaded"))
    }

    /// What is going to play. Blocks on the database.
    pub fn upcoming(&self, count: usize) -> ApiResult<Vec<UpcomingTrack>> {
        Ok(self.forecast(count, None)?.0)
    }

    /// Renders the transition into an entry of the upcoming queue, as long as it is still the one
    /// between these two tracks. Only reads: the program, the sound and the history stay as they
    /// are. Blocks for as long as that takes.
    pub(crate) fn audition(
        &self,
        index: usize,
        (from, to): (i64, i64),
        canceled: impl Fn() -> bool,
    ) -> ApiResult<engine::Clip> {
        let (_, plan) = self.forecast(index + 1, Some((from, to)))?;
        let mut plan = plan.ok_or_else(ApiError::not_found)?;
        // Forecasts have no number of their own, unlike what the engine has been given.
        if plan.old.id != 0
            && let Some(live) = self.engine().and_then(|e| e.snapshot())
        {
            if live.track() != plan.old.id {
                return Err(ApiError::not_found());
            }
            plan.live = Some(live);
        }
        plan.render(AUDITION_TIMEOUT, canceled).map_err(|e| {
            tracing::debug!(station = self.id, "preview: {e}");
            ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "preview_failed", e.to_string())
        })
    }

    /// What is going to play, and everything about the transition into the last entry if it is the
    /// one between the tracks `wanted`.
    fn forecast(
        &self,
        count: usize,
        wanted: Option<(i64, i64)>,
    ) -> ApiResult<(Vec<UpcomingTrack>, Option<Box<engine::Audition>>)> {
        let mut audition = None;
        let app = self.app().ok_or_else(ApiError::not_found)?;
        let station = self.station();
        let settings = &station.settings;
        let slot = *lock(&self.slot);
        // The sound changes with the playlists and with the hours, as in `started` and `tick`.
        let station_sound = |at| match sound_slot(&station, at) {
            now if now == slot => self.dsp(),
            later => slot_sound(&app.store, &station, later),
        };
        let mut playlist_sound = lock(&self.playlist_sound).as_ref().map(|p| p.dsp);
        let mut playlist_sounds = HashMap::new();
        let mut at = Timestamp::now();
        let mut delay = StartDelay::default();
        let mut before = None;
        let mut on_air = None;
        let mut previous_id = None;
        if let Some(engine) = self.engine() {
            let now = engine.now().borrow().clone();
            if let Some(track) = &now.track {
                on_air = Some(track.id);
                let left = lock(&self.current)
                    .as_ref()
                    .filter(|c| c.instance == track.id)
                    .and_then(|c| {
                        previous_id = Some(c.now.track);
                        c.now.duration
                    })
                    .map(|end| end - now.position);
                delay = track.next_start(
                    now.position,
                    track.cue_out.map(|end| end - now.position).or(left),
                    settings.crossfade_secs,
                );
                before = Some((track.clone(), now.position));
            }
        }
        let (mut planner, rules, names, mut prepared) = self.with_program(&app, |p| {
            let waiting = p.waiting(on_air);
            let planner = waiting.filter(|w| w.stale).map_or(&p.planner, |w| &w.before);
            let prepared = waiting.filter(|w| !w.stale).and_then(|w| {
                lock(&self.plays)
                    .iter()
                    .find(|(i, _)| *i == w.instance)
                    .map(|(_, play)| play.decision)
            });
            Ok((planner.clone(), p.rules.clone(), p.names.clone(), prepared))
        })?;
        let mut inputs = inputs(&app.store, self.id);
        update_ratings(&app.store, &rules, &mut planner);
        let mut result = Vec::with_capacity(count);
        for _ in 0..count {
            let previous = at;
            let (mix, end) = start_times(previous, delay);
            let d = if let Some(d) = prepared.take() {
                // What is prepared is still in the database until it starts.
                match d.source {
                    Source::Queue { item } => inputs.queue.retain(|q| q.id != item),
                    Source::Request { request } => inputs.requests.retain(|r| r.id != request),
                    _ => {}
                }
                at = if d.jingle { end } else { mix };
                d
            } else {
                let Some(f) = planner.next_at(&rules, &mut inputs, mix, end) else { break };
                at = f.at;
                f.decision
            };
            let Ok(track) = app.store.track(d.track) else { break };
            let seconds = f64::from(d.seconds).clamp(1.0, 36_000.0);
            let next = self.request(&app, 0, track.clone(), d);
            let cue_in = next.cue_in;
            // Once both songs are known use the same match as playback.
            let decision = before
                .as_ref()
                .filter(|(b, _)| {
                    settings.beat_match
                        && settings.crossfade_secs > 0.
                        && b.crossfade
                        && next.crossfade
                })
                .map(|(b, position)| {
                    let m = engine::plan_beats(b, &next, settings.crossfade_secs)?;
                    if m.start < *position {
                        return Err(engine::BeatOutcome::Late);
                    }
                    Ok(m)
                });
            let matched = decision.and_then(Result::ok);
            if let (Some(m), Some((_, position))) = (matched, &before) {
                at = previous + Duration::from_secs_f64(m.starts_in(*position));
            }
            let usual = station_sound(at);
            let sound_before = playlist_sound.unwrap_or(usual);
            if decides_sound(&app, d) {
                let playlist = d.source.playlist();
                playlist_sound = *playlist_sounds
                    .entry(playlist)
                    .or_insert_with(|| find_playlist_sound(&app, playlist).map(|p| p.dsp));
            }
            let sound_after = playlist_sound.unwrap_or(usual);
            let preview = before.as_ref().and_then(|(old, position)| {
                if !old.crossfade || !next.crossfade {
                    return None;
                }
                let overlap = matched.map_or_else(
                    || {
                        delay
                            .end
                            .saturating_sub(delay.mix)
                            .as_secs_f64()
                            .min(settings.crossfade_secs)
                    },
                    |m| m.secs,
                );
                if overlap <= 0. {
                    return None;
                }
                let from_track = previous_id?;
                let from_time = matched.map_or(position + delay.mix.as_secs_f64(), |m| m.start);
                let swap = settings.auto_dj.bass_swap;
                let plan = old.forecast_transition(&next, from_time, overlap, matched, swap);
                if wanted == Some((from_track, d.track))
                    && result.len() + 1 == count
                    && track.trashed_at.is_none()
                {
                    // Revalidate against both the library and the cache, including
                    // a song which was already loaded when this request arrived.
                    let original = app.store.track(from_track).ok()?;
                    if original.trashed_at.is_some()
                        || app.config.media_dir.join(original.path) != old.path
                    {
                        return None;
                    }
                    let mut outgoing = old.as_ref().clone();
                    // The forecast only knows their place. Without the stems themselves the
                    // engine mixes without them, on air as well as here.
                    outgoing.outro = old
                        .outro
                        .is_some()
                        .then(|| crate::library::deep::outro(&app, from_track, &old.path))
                        .flatten();
                    audition = Some(Box::new(engine::Audition {
                        old: outgoing,
                        new: next.clone(),
                        at: from_time,
                        matched,
                        crossfade_secs: settings.crossfade_secs,
                        beat_match: settings.beat_match,
                        bass_swap: swap,
                        before: sound_before,
                        after: sound_after,
                        sound_fade_secs: sound_fade_secs(settings.crossfade_secs),
                        volume: station.volume,
                        live: None,
                    }));
                }
                Some(TransitionPreview {
                    stem_vocal: plan.stem_vocal.is_some(),
                    stem_bass: plan.stem_bass,
                    kind: plan.kind,
                    fade_in: plan.fade_in,
                    fade_out: plan.fade_out,
                    from_track,
                    from_time,
                    overlap,
                    speed: matched.map_or(1., |m| m.speed),
                    outgoing_speed: matched.map_or(1., |m| m.outgoing),
                    bass_swap: plan.bass_swap,
                    sound_change: sound_before != sound_after,
                    sound: fingerprint(&[sound_before, sound_after]),
                    from_gain: old.playback_gain_db(&sound_before),
                    to_gain: next.playback_gain_db(&sound_after),
                })
            });
            delay = next.next_start(cue_in, Some(seconds), settings.crossfade_secs);
            previous_id = Some(d.track);
            before = Some((Arc::new(next), cue_in));
            result.push(UpcomingTrack {
                selection: d.selection,
                cue_in,
                entry: d.entry.map(|e| e.kind),
                transition_confidence: d.entry.and_then(|e| e.transition),
                preview,
                reason: d.reason,
                at: at.as_second(),
                track: d.track,
                title: track.title,
                artist: track.artist,
                artwork: track.has_artwork.then(|| artwork_url(d.track)),
                seconds: (d.seconds as f64 * 10.0).round() / 10.0,
                bpm: track.tempo.value,
                key: track.key.value.map(String::from),
                energy: track.energy.value,
                beat_match: matched.is_some(),
                beat_outcome: decision.map(|d| d.map_or_else(|e| e, engine::BeatMatch::outcome)),
                source: d.source,
                playlist: d
                    .source
                    .playlist()
                    .and_then(|p| names.get(&p).cloned())
                    .unwrap_or_default(),
                jingle: d.jingle,
                relaxed: d.relaxed,
            });
        }
        Ok((result, audition))
    }

    /// Called every second.
    pub fn tick(&self) {
        let Some(app) = self.app() else { return };
        let station = self.station();
        let time = Timestamp::now();
        let tz = timezone(&station.settings.timezone).unwrap_or(TimeZone::UTC);

        let closed = !station.settings.closed.is_empty()
            && rustycast_scheduler::is_active(&station.settings.closed, time, &tz);
        if self.closed.swap(closed, Ordering::AcqRel) != closed {
            self.apply_pause();
            self.announce();
        }

        let slot = sound_slot(&station, time);
        let changed = std::mem::replace(&mut *lock(&self.slot), slot) != slot;
        if changed {
            let _ = self.change_sound(slot_sound(&app.store, &station, slot), false);
            if let Some(engine) = self.engine() {
                engine.fade_dsp(self.heard(), SOUND_FADE_SECS);
            }
        }

        let expired =
            lock(&self.manual).as_ref().is_some_and(|m| m.until.is_some_and(|t| t <= now()));
        if expired {
            let _ = self.set_manual(None);
        }

        if let Some(engine) = self.engine()
            && !station.paused
            && !closed
        {
            let interrupt = self.with_program(&app, |p| Ok(p.planner.interrupts(&p.rules, time)));
            if interrupt.unwrap_or(false) {
                engine.skip(true);
            }
        }

        self.listeners.expire();
        let listeners = self.listeners.count();
        if self.announced.swap(listeners, Ordering::AcqRel) != listeners {
            self.announce();
        }
    }

    /// Records what the engine reports.
    async fn follow(self: Arc<Self>, mut events: tokio::sync::broadcast::Receiver<StationEvent>) {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let ended = matches!(event, StationEvent::State(StationState::Stopped));
            let live = self.clone();
            let _ = tokio::task::spawn_blocking(move || live.record(event)).await;
            if ended {
                return;
            }
        }
    }

    fn record(&self, event: StationEvent) {
        let Some(app) = self.app() else { return };
        let silent = format!("silent-{}", self.id);
        match event {
            StationEvent::Mixer(MixerEvent::Started { track }) => self.started(&app, track.id),
            StationEvent::Mixer(MixerEvent::Ended { track, played_secs, reason }) => {
                let mut current = lock(&self.current);
                if let Some(c) = current.take_if(|c| c.instance == track.id) {
                    let ending = match reason {
                        EndReason::Finished => "finished",
                        EndReason::Skipped => "skipped",
                        EndReason::Broken => "broken",
                    };
                    if let Err(e) = app.store.end_history(c.now.history, played_secs, ending) {
                        tracing::error!("history: {e}");
                    }
                }
            }
            StationEvent::Mixer(MixerEvent::Silence) => {}
            StationEvent::Mixer(MixerEvent::Beat { mode, outcome }) => {
                // This runs on the event worker, outside the audio thread.
                if let Err(e) = app.store.count_beat(self.id, mode, outcome) {
                    tracing::error!(station = self.id, "saving beat statistics: {e}");
                } else {
                    *lock(&self.beat_stats).entry(mode).or_default().entry(outcome).or_default() +=
                        1;
                }
            }
            StationEvent::State(state) => {
                if state == StationState::Idle {
                    app.alert(&silent, AlertKind::StationSilent, Some(self.id), self.name());
                } else {
                    app.clear_alert(&silent);
                }
                self.announce();
                app.hook(
                    WebhookEvent::StationState,
                    Some(self.id),
                    serde_json::json!({ "state": state }),
                );
            }
            StationEvent::Restarted => {
                let key = format!("restarted-{}", self.id);
                app.alert(&key, AlertKind::StationRestarted, Some(self.id), self.name());
            }
        }
    }

    fn started(&self, app: &Arc<App>, instance: i64) {
        let Some(play) =
            lock(&self.plays).iter().find(|(i, _)| *i == instance).map(|p| p.1.clone())
        else {
            return;
        };
        let d = play.decision;
        let entry = app.store.start_history(&NewHistory {
            station: self.id,
            track: d.track,
            source: d.source,
            playlist: &play.playlist,
            jingle: d.jingle,
            relaxed: d.relaxed,
            listeners: self.listeners.count(),
        });
        let state = lock(&self.program).as_ref().map(|p| match &p.prepared {
            // Something newer is prepared already; it has not started yet.
            Some(newer) if newer.instance != instance => newer.before.state.clone(),
            _ => p.planner.state.clone(),
        });
        if let Some(state) = state
            && let Err(e) = app.store.set_planner_state(self.id, &state)
        {
            tracing::error!("program state: {e}");
        }
        let history = match &entry {
            Ok(entry) => entry.id,
            Err(e) => {
                tracing::error!("history: {e}");
                0
            }
        };
        let now = NowPlaying {
            position: entry_time(&play.track, d),
            cue_in: entry_time(&play.track, d),
            history,
            track: d.track,
            title: play.track.title,
            artist: play.track.artist,
            album: play.track.album,
            artwork: play.track.has_artwork.then(|| artwork_url(d.track)),
            duration: play.track.duration,
            bpm: play.track.tempo.value,
            key: play.track.key.value.map(String::from),
            energy: play.track.energy.value,
            started_at: now(),
            source: d.source,
            playlist: play.playlist,
            jingle: d.jingle,
            relaxed: d.relaxed,
        };
        if !d.jingle {
            app.hook(
                WebhookEvent::TrackChanged,
                Some(self.id),
                serde_json::to_value(&now).unwrap_or_default(),
            );
        }
        *lock(&self.current) = Some(Current { now, instance });
        if decides_sound(app, d) {
            let secs = sound_fade_secs(self.station().settings.crossfade_secs);
            self.use_playlist_sound(app, d.source.playlist(), secs);
        }
        self.announce();
        app.emit(Event::Queue { station: self.id });
        if matches!(d.source, Source::Request { .. }) {
            app.emit(Event::Requests { station: self.id });
        }
    }

    /// Text for players that show titles.
    pub fn stream_title(&self) -> String {
        match &*lock(&self.current) {
            Some(c) if c.now.jingle => self.name(),
            Some(c) if c.now.artist.is_empty() => c.now.title.clone(),
            Some(c) => format!("{} - {}", c.now.artist, c.now.title),
            None => self.name(),
        }
    }

    /// Everything the engine has to know about a track.
    fn request(&self, app: &App, id: i64, track: Track, d: Decision) -> TrackRequest {
        let settings = &self.station().settings;
        let cue = track.cue();
        let jingle = d.jingle;
        // A track without analysis is left to the AGC.
        let gain = track.lufs.map_or(0.0, |lufs| (settings.target_lufs - lufs).clamp(-24.0, 12.0));
        let beats = || {
            let key = track.key.value?;
            let beats = app.store.beats(&track).unwrap_or_else(|e| {
                tracing::error!(station = self.id, "reading beats: {e}");
                None
            })?;
            let e = track.energy;
            let energy = e.value.zip(d.entry.map(|point| point.energy).or(e.start)).zip(e.end);
            let cfg = settings.auto_dj.entry;
            let mode = settings.auto_dj.beat_mode;
            let structure = if mode != engine::BeatMode::Conservative
                || cfg.align_phrases && cfg.mode != rustycast_scheduler::EntryMode::Original
            {
                app.store.structure(track.id).unwrap_or_default()
            } else {
                Default::default()
            };
            let phrases = if cfg.mode != rustycast_scheduler::EntryMode::Original
                && cfg.align_phrases
                && beats.bars
            {
                structure.phrases
            } else {
                Vec::new()
            };
            Some(Beats {
                profiles: structure.profiles.into(),
                phrases,
                grid: beats.grid,
                bars: beats.bars,
                key,
                energy: energy.map(|((whole, start), end)| Energy { whole, start, end }),
                mix_at: track.manual.mix_at,
            })
        };
        let path = app.config.media_dir.join(&track.path);
        let outro = if jingle || !settings.auto_dj.entry.mode.adaptive() {
            None
        } else if id == 0 {
            crate::library::deep::forecast_outro(app, track.id)
        } else {
            crate::library::deep::outro(app, track.id, &path)
        };
        TrackRequest {
            id,
            path,
            outro,
            gain_db: track.gain_db,
            normalization_db: gain,
            cue_in: entry_time(&track, d),
            cue_out: cue.cue_out,
            mix_at: cue.mix_at,
            crossfade: !jingle,
            smart: (settings.auto_dj.entry.mode.adaptive() && !jingle).then(|| d.mix.smart()),
            beat_mode: settings.auto_dj.beat_mode,
            beats: if jingle || !settings.beat_match { None } else { beats() },
            title: track.title,
            artist: (!track.artist.is_empty()).then_some(track.artist),
        }
    }

    fn choose(&self, delay: StartDelay) -> ApiResult<Option<(i64, Play)>> {
        let Some(app) = self.app() else { return Ok(None) };
        let (mix, end) = start_times(Timestamp::now(), delay);
        self.with_program(&app, |p| {
            // Being asked again means that the previous choice went on air.
            p.prepared = None;
            let mut inputs = inputs(&app.store, self.id);
            // A queue entry disappears when it starts, which is recorded with a small delay.
            let used: Vec<Source> =
                lock(&self.plays).iter().map(|(_, p)| p.decision.source).collect();
            inputs.queue.retain(|q| !used.contains(&Source::Queue { item: q.id }));
            inputs.requests.retain(|r| !used.contains(&Source::Request { request: r.id }));
            update_ratings(&app.store, &p.rules, &mut p.planner);
            let before = p.planner.clone();
            let Some(choice) = p.planner.next_at(&p.rules, &mut inputs, mix, end) else {
                return Ok(None);
            };
            let decision = choice.decision;
            let track = app.store.track(decision.track)?;
            let playlist = decision.source.playlist().and_then(|id| p.names.get(&id)).cloned();
            let play = Play { track, decision, playlist: playlist.unwrap_or_default() };
            let instance = self.instance.fetch_add(1, Ordering::Relaxed) as i64;
            p.prepared = Some(Prepared { instance, before, stale: false });
            let mut plays = lock(&self.plays);
            plays.push_back((instance, play.clone()));
            if plays.len() > 8 {
                plays.pop_front();
            }
            Ok(Some((instance, play)))
        })
    }
}

fn update_ratings(store: &Store, rules: &Rules, planner: &mut Planner) {
    if rules.dj.use_votes {
        planner.set_ratings(store.dj_ratings(rules.dj.minimum_votes).unwrap_or_else(|e| {
            tracing::warn!("ignoring ratings: {e}");
            HashMap::new()
        }));
    }
}

fn start_times(at: Timestamp, delay: StartDelay) -> (Timestamp, Timestamp) {
    (at + delay.mix, at + delay.end)
}

fn entry_time(track: &Track, d: Decision) -> f64 {
    track
        .manual
        .cue_in
        .or_else(|| d.entry.map(|point| f64::from(point.time)))
        .or(track.auto.cue_in)
        .unwrap_or_default()
}

fn artwork_url(track: i64) -> String {
    format!("/api/v1/tracks/{track}/artwork")
}

fn inputs(store: &Store, station: i64) -> Inputs {
    let log = |e: StoreError| tracing::error!("queue: {e}");
    Inputs {
        queue: store.queue(station).map_err(log).unwrap_or_default().into(),
        requests: store.approved_requests(station).map_err(log).unwrap_or_default().into(),
    }
}

/// The program of a station, as the engine sees it.
struct ProgramSource(Arc<Live>);

impl TrackSource for ProgramSource {
    fn next_track(&mut self) -> Option<TrackRequest> {
        self.next_track_in(StartDelay::default())
    }

    fn next_track_in(&mut self, delay: StartDelay) -> Option<TrackRequest> {
        let live = &self.0;
        let app = live.app()?;
        let (id, play) = live.choose(delay).unwrap_or_else(|e| {
            tracing::error!(station = live.id, "choosing a track: {}", e.message);
            None
        })?;
        app.emit(Event::Queue { station: live.id });
        Some(live.request(&app, id, play.track, play.decision))
    }

    fn track_failed(&mut self, request: &TrackRequest, reason: &str) {
        let live = &self.0;
        let Some(app) = live.app() else { return };
        if let Some(p) = &mut *lock(&live.program) {
            p.prepared = None;
        }
        let play = lock(&live.plays).iter().find(|(i, _)| *i == request.id).map(|p| p.1.clone());
        let Some(play) = play else { return };
        let (id, path) = (play.track.id, &play.track.path);
        // Both leave it alone if it was renamed after it was chosen. The files are not locked: this
        // thread prepares the next track, and renaming many files can take a while.
        let result = if request.path.exists() {
            app.alert(&format!("track-{id}"), AlertKind::TrackFailed, Some(live.id), path.clone());
            app.store.mark_failed(id, path, reason)
        } else if crate::library::media_available(&app.config.media_dir) {
            app.store.mark_missing(&[(id, path)])
        } else {
            app.alert(
                "media",
                AlertKind::MediaUnavailable,
                None,
                app.config.media_dir.display().to_string(),
            );
            Ok(())
        };
        if let Err(e) = result {
            tracing::error!("marking a track: {e}");
        }
        // It would otherwise block the head of the queue forever.
        let _ = match play.decision.source {
            Source::Queue { item } => app.store.dequeue(live.id, item),
            Source::Request { request } => {
                app.store.set_request_status(request, rustycast_store::RequestStatus::Rejected)
            }
            _ => Ok(()),
        };
        live.dirty.store(true, Ordering::Release);
    }

    fn track_dropped(&mut self, request: &TrackRequest) {
        let live = &self.0;
        if let Some(p) = &mut *lock(&live.program)
            && let Some(dropped) = p.prepared.take_if(|w| w.instance == request.id)
        {
            p.planner = dropped.before;
        }
        lock(&live.plays).retain(|(i, _)| *i != request.id);
    }
}

/// Runs everything that happens at certain times.
pub fn clock(app: &Weak<App>) {
    let mut seconds = 0u32;
    let mut next = Instant::now();
    loop {
        next += Duration::from_secs(1);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let Some(app) = app.upgrade().filter(|a| !a.is_stopping()) else { return };
        seconds += 1;
        for live in app.lives() {
            live.tick();
            if seconds.is_multiple_of(30) {
                let _ = app.store.add_audience(live.id, live.listeners.count(), 30);
            }
        }
    }
}
