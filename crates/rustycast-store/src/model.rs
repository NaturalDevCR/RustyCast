//! Settings that are stored as JSON. New fields need a default, so that older data stays valid.

use rustycast_dsp::DspSettings;
use rustycast_engine::{Format, OutputConfig};
use rustycast_scheduler::{ClockwheelStep, Order, PlaylistKind, Separation, Window};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::TrackRule;

/// Settings of a station that a manager may change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct StationSettings {
    /// IANA name, for example `America/Costa_Rica`. Empty uses the time zone of the server.
    pub timezone: String,
    #[schema(min_items = 1, max_items = 8)]
    pub outputs: Vec<OutputConfig>,
    pub hls: bool,
    #[schema(minimum = 0, maximum = 12)]
    pub crossfade_secs: f64,
    /// Loudness that every track is brought to.
    #[schema(minimum = -30, maximum = -8)]
    pub target_lufs: f32,
    /// Silent hours.
    pub closed: Vec<Window>,
    pub separation: Separation,
    pub harmonic: Harmonic,
    pub auto_dj: rustycast_scheduler::AutoDj,
    /// Match the beats of two songs while one fades into the other, if they fit together.
    pub beat_match: bool,
    pub dsp_schedule: Vec<DspSlot>,
    pub requests: RequestSettings,
    /// Listeners may like or dislike the song on air.
    pub ratings: bool,
    /// Offer a page with a player.
    pub public_page: bool,
}

impl Default for StationSettings {
    fn default() -> Self {
        Self {
            timezone: String::new(),
            outputs: vec![
                OutputConfig { id: "mp3".into(), format: Format::Mp3 { bitrate: 192 } },
                OutputConfig { id: "opus".into(), format: Format::Opus { bitrate: 128 } },
            ],
            hls: true,
            crossfade_secs: 4.0,
            target_lufs: -16.0,
            closed: Vec::new(),
            separation: Separation::default(),
            harmonic: Harmonic::default(),
            auto_dj: Default::default(),
            beat_match: false,
            dsp_schedule: Vec::new(),
            requests: RequestSettings::default(),
            ratings: false,
            public_page: true,
        }
    }
}

/// Prefer songs with a tempo and a key that fit the song before. Anti-repetition, hours and weights
/// count more.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Harmonic {
    pub enabled: bool,
    /// How much the tempo may differ. Double and half the tempo fit as well.
    #[schema(minimum = 2, maximum = 12)]
    pub tempo_percent: f32,
}

impl Default for Harmonic {
    fn default() -> Self {
        Self { enabled: false, tempo_percent: 6.0 }
    }
}

/// Uses a sound preset at certain times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DspSlot {
    pub window: Window,
    /// Name of a built-in preset, or the number of a custom one.
    pub preset: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct RequestSettings {
    pub enabled: bool,
    /// Somebody has to approve each request.
    pub moderated: bool,
    /// Listeners may also ask for songs that the station does not have.
    pub missing: bool,
    /// When requests are accepted and played. Empty means always.
    pub windows: Vec<Window>,
    /// Songs from the program between two requests.
    pub songs_between: u32,
    /// Requests that may wait at the same time.
    pub max_pending: u32,
    pub per_device_hour: u32,
    /// Higher than the limit per device, since a whole network can share one address.
    pub per_ip_hour: u32,
}

impl Default for RequestSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            moderated: false,
            missing: false,
            windows: Vec::new(),
            songs_between: 1,
            max_pending: 20,
            per_device_hour: 3,
            per_ip_hour: 30,
        }
    }
}

/// Settings of a station that only an administrator may change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
// A rule with a misspelled name must not be accepted and then do nothing.
#[serde(default, deny_unknown_fields)]
pub struct StationAccess {
    pub policy: AccessPolicy,
    /// When set, addresses of streams need `?token=`.
    pub token: String,
    /// 0 means unlimited.
    pub max_listeners: u32,
    /// 0 means unlimited.
    pub max_listeners_per_ip: u32,
    pub pcm: PcmSettings,
}

/// Raw audio over TCP, for Snapcast. The protocol has no login, so the list of addresses is
/// mandatory.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PcmSettings {
    pub depth: rustycast_engine::encode::PcmDepth,
    pub enabled: bool,
    pub port: u16,
    /// Addresses or networks in CIDR notation.
    pub allow: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CountryMode {
    #[default]
    Off,
    /// Only the listed countries.
    Allow,
    /// All but the listed countries.
    Block,
}

/// Who may connect. Evaluated in the order of the fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AccessPolicy {
    /// Always rejected.
    pub block: Vec<String>,
    /// Always accepted.
    pub allow: Vec<String>,
    /// Reject everybody who is not in `allow`.
    pub exclusive: bool,
    pub country_mode: CountryMode,
    /// Two-letter codes (ISO 3166-1).
    pub countries: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct PlaylistSettings {
    pub kind: PlaylistKind,
    pub order: Order,
    /// Empty means always.
    pub windows: Vec<Window>,
    pub priority: i32,
    pub interrupt: bool,
    /// Announcements: no anti-repetition, no crossfade, not counted as songs.
    pub jingle: bool,
    /// Guests may request tracks from this playlist.
    pub requestable: bool,
    /// Color in the calendar, `#rrggbb`.
    pub color: String,
    /// `id` of the sound preset for its tracks. Without one, the sound of the station applies.
    pub preset: Option<String>,
    /// While the station is in another mood, the playlist is left out. Empty means that it fits
    /// all moods.
    pub moods: Vec<String>,
}

impl Default for PlaylistSettings {
    fn default() -> Self {
        Self {
            kind: PlaylistKind::Rotation { weight: 5 },
            order: Order::Shuffled,
            windows: Vec::new(),
            priority: 0,
            interrupt: false,
            jingle: false,
            requestable: true,
            color: String::new(),
            preset: None,
            moods: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct ClockwheelSettings {
    pub steps: Vec<ClockwheelStep>,
    pub windows: Vec<Window>,
    pub priority: i32,
    pub interrupt: bool,
    pub color: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Station {
    pub id: i64,
    /// Part of every address of this station.
    pub slug: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub paused: bool,
    pub volume: f32,
    pub settings: StationSettings,
    #[serde(skip)]
    pub dsp: DspSettings,
    #[serde(skip)]
    pub access: StationAccess,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Playlist {
    pub id: i64,
    pub station: i64,
    pub name: String,
    pub enabled: bool,
    pub settings: PlaylistSettings,
    /// Folders whose tracks belong to the playlist automatically, including subfolders.
    pub folders: Vec<String>,
    /// Tracks that fulfil all of these belong to the playlist automatically.
    pub rules: Vec<TrackRule>,
    /// Playable tracks.
    pub tracks: i64,
    pub seconds: f64,
    /// The playlist whose tracks this one plays. They can only be changed there.
    pub source: Option<PlaylistLink>,
    /// Playlists that play the tracks of this one.
    pub shared_with: Vec<PlaylistLink>,
}

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct PlaylistLink {
    pub playlist: i64,
    pub station: i64,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Clockwheel {
    pub id: i64,
    pub station: i64,
    pub name: String,
    pub enabled: bool,
    pub settings: ClockwheelSettings,
}
