//! The part of RustyCast that makes sound: one real-time thread per station that mixes, processes
//! and encodes audio, plus the hubs from which any number of listeners read the result.

mod audition;
mod beats;
mod deck;
pub mod encode;
mod hls;
mod hub;
mod master;
mod mixer;
mod source;
mod station;
mod stems;
mod stretch;
pub use stems::Outro;
mod transition;
pub use transition::{SmartMix, Transition, TransitionKind};

pub use audition::{Audition, AuditionError, Clip};
pub use beats::{BeatMatch, BeatOutcome, Beats, beat_match, plan_beats};
pub use hls::HlsSegmenter;
pub use hub::{Hub, Packet, Subscription};
pub use mixer::{EndReason, MixerEvent};
pub use rustycast_cues::BeatMode;
pub use source::{FolderSource, StartDelay, TrackRequest, TrackSource};
pub use station::{
    Format, NowPlaying, OutputConfig, Snapshot, Station, StationConfig, StationEvent, StationState,
};

use rustycast_dsp::SAMPLE_RATE_HZ;

/// Frames per processing step: 20 ms, which is also one Opus packet.
pub const BLOCK_FRAMES: usize = 960;
pub(crate) const BLOCK_SAMPLES: usize = BLOCK_FRAMES * 2;

pub(crate) fn secs_to_frames(secs: f64) -> u64 {
    (secs.max(0.0) * SAMPLE_RATE_HZ as f64).round() as u64
}

pub(crate) fn frames_to_secs(frames: u64) -> f64 {
    frames as f64 / SAMPLE_RATE_HZ as f64
}

/// A panic in one station must not take down others that share a lock with it.
pub(crate) fn lock<T: ?Sized>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
