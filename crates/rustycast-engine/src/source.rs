use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustycast_media::{Support, Tags, support};

use crate::Beats;

/// One track, with everything the mixer has to know about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackRequest {
    /// Opaque to the engine; comes back in every event about this track.
    pub id: i64,
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    /// Manual trim and analyzed loudness correction remain independent until playback.
    pub gain_db: f32,
    pub normalization_db: f32,
    /// Seconds from the start of the file where playback begins.
    pub cue_in: f64,
    /// Seconds from the start of the file where the track is over.
    pub cue_out: Option<f64>,
    /// Seconds from the start of the file where the next track comes in.
    pub mix_at: Option<f64>,
    /// Whether this track may overlap with its neighbours. Off for jingles and announcements.
    pub crossfade: bool,
    /// Mode selected when this track was prepared, even when analysis is missing.
    pub beat_mode: crate::BeatMode,
    /// Known and reliable beats, to match those of the neighbours.
    pub beats: Option<Beats>,
    pub smart: Option<crate::SmartMix>,
    pub outro: Option<std::sync::Arc<crate::Outro>>,
}

/// Time left until the next song can mix in, or until a jingle can start.
#[derive(Clone, Copy, Debug, Default)]
pub struct StartDelay {
    pub mix: Duration,
    pub end: Duration,
}

impl TrackRequest {
    pub fn playback_gain_db(&self, dsp: &rustycast_dsp::DspSettings) -> f32 {
        let manual = if dsp.manual_gain { self.gain_db } else { 0.0 };
        let normalization = if dsp.normalize_tracks { self.normalization_db } else { 0.0 };
        (manual + normalization).clamp(-40.0, 24.0)
    }

    /// Mirror the ordinary transition in the mixer. A beat match needs both tracks and
    /// can still move this estimate by a few beats.
    pub fn next_start(&self, position: f64, remaining: Option<f64>, crossfade: f64) -> StartDelay {
        let left = remaining
            .or_else(|| self.cue_out.map(|end| end - position))
            .or_else(|| self.mix_point().map(|at| at - position))
            .unwrap_or_default()
            .clamp(0.0, 36_000.0);
        let mix = if !self.crossfade || crossfade <= 0.0 {
            left
        } else if let Some(at) = self.mix_point() {
            (at - position).clamp(0.0, left)
        } else {
            let length = (position - self.cue_in).max(0.0) + left;
            (left - crossfade.min(length / 2.0)).max(0.0)
        };
        StartDelay { mix: Duration::from_secs_f64(mix), end: Duration::from_secs_f64(left) }
    }
}

/// Decides what a station plays. Called from a helper thread, so it may take its time.
pub trait TrackSource: Send {
    /// The next track, or `None` when there is nothing to play at the moment.
    fn next_track(&mut self) -> Option<TrackRequest>;
    /// Called while the outgoing track may still be playing.
    fn next_track_in(&mut self, _delay: StartDelay) -> Option<TrackRequest> {
        self.next_track()
    }
    /// The track could not be played.
    fn track_failed(&mut self, _track: &TrackRequest, _reason: &str) {}
    /// The track was prepared but something else took its place before it started.
    fn track_dropped(&mut self, _track: &TrackRequest) {}
}

/// Plays a folder in random order, each file once per round.
pub struct FolderSource {
    folder: PathBuf,
    queue: Vec<PathBuf>,
    last: Option<PathBuf>,
    random: u64,
}

impl FolderSource {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self {
            folder: folder.into(),
            queue: Vec::new(),
            last: None,
            random: now.as_nanos() as u64 | 1,
        }
    }

    fn next_random(&mut self) -> usize {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 16) as usize
    }

    fn refill(&mut self) {
        collect(&self.folder, &mut self.queue, 0);
        for i in (1..self.queue.len()).rev() {
            let j = self.next_random() % (i + 1);
            self.queue.swap(i, j);
        }
        // The queue is used from the end. Do not start a round with what just played.
        if self.queue.len() > 1 && self.queue.last() == self.last.as_ref() {
            let last = self.queue.len() - 1;
            self.queue.swap(0, last);
        }
    }
}

fn collect(folder: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 32 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            collect(&path, out, depth + 1);
        } else if support(&path) != Support::NotAudio {
            out.push(path);
        }
    }
}

impl TrackSource for FolderSource {
    fn next_track(&mut self) -> Option<TrackRequest> {
        if self.queue.is_empty() {
            self.refill();
        }
        let path = self.queue.pop()?;
        self.last = Some(path.clone());
        let tags = Tags::read(&path).unwrap_or_default();
        let (guessed_artist, guessed_title) = Tags::guess_from_name(&path);
        let artist =
            if tags.title.is_some() { tags.artist } else { tags.artist.or(guessed_artist) };
        Some(TrackRequest {
            title: tags.title.unwrap_or(guessed_title),
            artist,
            path,
            crossfade: true,
            ..Default::default()
        })
    }

    fn track_failed(&mut self, track: &TrackRequest, reason: &str) {
        tracing::warn!(file = %track.path.display(), reason, "track skipped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_start_uses_the_mix_point_or_a_bounded_overlap() {
        let mut song = TrackRequest {
            cue_in: 5.0,
            cue_out: Some(15.0),
            crossfade: true,
            ..Default::default()
        };
        let start = |song: &TrackRequest, fade| song.next_start(7.0, None, fade).mix.as_secs_f64();
        assert_eq!(start(&song, 4.0), 4.0);
        assert_eq!(start(&song, 12.0), 3.0);
        song.mix_at = Some(12.0);
        assert_eq!(start(&song, 4.0), 5.0);
        assert_eq!(start(&song, 0.0), 8.0);
        song.crossfade = false;
        assert_eq!(start(&song, 4.0), 8.0);
    }
}
