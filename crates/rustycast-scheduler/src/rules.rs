use std::sync::Arc;

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::Window;

/// A read-only snapshot of the beat grids. Planning never touches the database.
pub trait BeatPlanner: Send + Sync + std::fmt::Debug {
    /// None when the previous song was outside the indexed playlists.
    fn fits(&self, before: Mix, next: Mix) -> Option<bool>;
}

/// Everything that determines the program of one station.
#[derive(Clone, Debug)]
pub struct Rules {
    pub timezone: TimeZone,
    /// Closing hours, during which the station is silent.
    pub closed: Vec<Window>,
    pub separation: Separation,
    pub playlists: Vec<Playlist>,
    pub clockwheels: Vec<Clockwheel>,
    /// When requests are played. Empty means always.
    pub request_windows: Vec<Window>,
    /// Songs that must pass between two requests.
    pub songs_between_requests: u32,
    /// Prefer songs that fit the one before. The tempo may differ by this share, for example 0.06.
    pub harmonic: Option<f32>,
    pub dj: AutoDj,
    pub crossfade: f32,
    pub beat_match: bool,
    pub beat_planner: Option<Arc<dyn BeatPlanner>>,
}

/// Preferences applied only to songs the station is free to choose.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct AutoDj {
    pub beat_mode: rustycast_cues::BeatMode,
    pub entry: crate::EntrySettings,
    /// One means only the next song.
    #[schema(minimum = 1, maximum = 10)]
    pub lookahead: u8,
    pub energy: Vec<EnergyCurve>,
    pub align_hour: bool,
    pub bass_swap: bool,
    pub emergency_playlist: Option<i64>,
    pub use_votes: bool,
    #[schema(minimum = 1, maximum = 10000)]
    pub minimum_votes: u32,
}

impl Default for AutoDj {
    fn default() -> Self {
        Self {
            beat_mode: Default::default(),
            entry: Default::default(),
            lookahead: 5,
            energy: Vec::new(),
            align_hour: false,
            bass_swap: false,
            emergency_playlist: None,
            use_votes: false,
            minimum_votes: 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EnergyCurve {
    pub window: Window,
    #[schema(minimum = 1, maximum = 10)]
    pub start: f32,
    #[schema(minimum = 1, maximum = 10)]
    pub end: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub album: Arc<str>,
    pub genre: Arc<str>,
}

impl Tags {
    pub fn new(album: &str, genre: &str) -> Self {
        Self { album: crate::simplify(album).into(), genre: crate::simplify(genre).into() }
    }
}

/// What decides whether two songs fit together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mix {
    pub track: i64,
    /// A sharp automatic ending, a naturally fading outro and a confident downbeat.
    pub dry_end: bool,
    pub fading_end: bool,
    pub beat_start: bool,
    pub evidence: Option<rustycast_cues::Evidence>,
    pub opening: Option<rustycast_cues::Profile>,
    pub exit: Option<rustycast_cues::Profile>,
    /// Audible gap between the mix point and cue-out, before the station limit.
    pub overlap: Option<f32>,
    pub start: f32,
    pub vocal_in: Option<f32>,
    pub first_line: Option<f32>,
    /// Seconds of voice-free audio before cue-out.
    pub vocal_tail: Option<f32>,
    /// False at startup, after a jingle or after a gap.
    pub continuous: bool,
    pub reliable_beats: bool,
    pub energy: Option<f32>,
    /// Mix point in seconds after cue-in.
    pub mix_at: Option<f32>,
    pub bpm: Option<f32>,
    /// From 0 (1A) and 1 (1B) to 23 (12B).
    pub key: Option<u8>,
    /// From 1 (very calm) to 10, while the song begins.
    pub energy_start: Option<f32>,
    /// The same, before it ends.
    pub energy_end: Option<f32>,
}

/// A larger step in energy from one song to the next is a break.
const ENERGY_STEP: f32 = 2.0;

impl Mix {
    pub fn smart(self) -> rustycast_cues::SmartMix {
        rustycast_cues::SmartMix {
            dry_end: self.dry_end,
            fading_end: self.fading_end,
            beat_start: self.beat_start,
            overlap: self.overlap.map(f64::from),
            vocal_in: self.vocal_in.map(f64::from),
            vocal_tail: self.vocal_tail.map(f64::from),
        }
    }

    /// Whether `next` begins about as energetic as this song ends. In doubt it does, so that songs
    /// without analysis are not left out.
    pub fn energy_fits(&self, next: &Self) -> bool {
        let (Some(end), Some(start)) = (self.energy_end, next.energy_start) else { return true };
        (end - start).abs() <= ENERGY_STEP + 1e-3
    }

    /// Double and half the tempo have beats in common, too.
    pub fn tempo_fits(&self, other: &Self, tolerance: f32) -> bool {
        let (Some(a), Some(b)) = (self.bpm, other.bpm) else { return false };
        let (slow, fast) = (a.min(b), a.max(b));
        [slow, slow * 2.0].iter().any(|s| s.max(fast) / s.min(fast) <= 1.0 + tolerance + 1e-6)
    }

    /// The same key, a neighbour with the same letter, or the same number with the other letter.
    pub fn key_fits(&self, other: &Self) -> bool {
        let (Some(a), Some(b)) = (self.key, other.key) else { return false };
        let steps = (a / 2).abs_diff(b / 2);
        steps == 0 || (a % 2 == b % 2 && (steps == 1 || steps == 11))
    }
}

/// Minutes that must pass before something is heard again.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct Separation {
    #[schema(maximum = 10080)]
    pub track_minutes: u32,
    #[schema(maximum = 10080)]
    pub artist_minutes: u32,
    #[schema(maximum = 10080)]
    pub title_minutes: u32,
    #[schema(maximum = 10080)]
    pub album_minutes: u32,
    #[schema(maximum = 10080)]
    pub genre_minutes: u32,
}

impl Separation {
    /// One week.
    pub const MAX_MINUTES: u32 = 7 * 24 * 60;

    pub fn longest(&self) -> u32 {
        self.track_minutes
            .max(self.artist_minutes)
            .max(self.title_minutes)
            .max(self.album_minutes)
            .max(self.genre_minutes)
    }
}

impl Default for Separation {
    fn default() -> Self {
        Self {
            track_minutes: 120,
            artist_minutes: 30,
            title_minutes: 60,
            album_minutes: 0,
            genre_minutes: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlaylistKind {
    /// The general rotation. A playlist with weight 4 plays twice as often as one with weight 2.
    Rotation { weight: u32 },
    /// Takes over completely during its windows.
    Scheduled,
    /// One track after this many songs.
    EverySongs { songs: u32 },
    /// One track after this many minutes.
    EveryMinutes { minutes: u32 },
    /// One track per hour, at this minute.
    Hourly { minute: u8 },
    /// Never plays by itself: only by hand, in clockwheels or through requests.
    #[default]
    Manual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Every track once in random order, then again.
    #[default]
    Shuffled,
    /// Independent draws that respect the weight of each track.
    Weighted,
    /// Exactly as listed. Anti-repetition does not apply.
    Sequential,
}

#[derive(Clone, Debug)]
pub struct Playlist {
    pub id: i64,
    pub kind: PlaylistKind,
    pub order: Order,
    /// Empty means always.
    pub windows: Vec<Window>,
    /// The higher one wins when several are scheduled at the same time.
    pub priority: i32,
    /// Do not wait for the end of the current track.
    pub interrupt: bool,
    /// Jingles and announcements: no anti-repetition, and not counted as songs.
    pub jingle: bool,
    /// While a station is in another mood, the playlist is left out. Empty means always.
    pub moods: Vec<String>,
    pub tracks: Arc<[Candidate]>,
}

/// Names of moods are the same regardless of upper and lower case.
pub fn same_mood(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub entries: Arc<[rustycast_cues::Section]>,
    pub tags: Tags,
    pub id: i64,
    /// See [`crate::artist_keys`]. Empty when unknown.
    pub artists: Arc<[String]>,
    /// See [`crate::title_key`].
    pub title: Arc<str>,
    pub weight: u32,
    pub seconds: f32,
    pub mix: Mix,
}

/// A fixed sequence of steps that repeats.
#[derive(Clone, Debug)]
pub struct Clockwheel {
    pub id: i64,
    pub windows: Vec<Window>,
    pub priority: i32,
    pub interrupt: bool,
    pub steps: Vec<ClockwheelStep>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ClockwheelStep {
    #[serde(flatten)]
    pub content: StepContent,
    /// Number of tracks.
    #[schema(minimum = 1, maximum = 100)]
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepContent {
    Playlist {
        playlist: i64,
    },
    /// Plays pending requests, and is left out when there are none.
    Requests,
}
