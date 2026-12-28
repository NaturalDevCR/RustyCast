use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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
    pub gain_db: f32,
    /// Seconds from the start of the file where playback begins.
    pub cue_in: f64,
    /// Seconds from the start of the file where the track is over.
    pub cue_out: Option<f64>,
    /// Seconds from the start of the file where the next track comes in.
    pub mix_at: Option<f64>,
    /// Whether this track may overlap with its neighbours. Off for jingles and announcements.
    pub crossfade: bool,
    /// Known and reliable beats, to match those of the neighbours.
    pub beats: Option<Beats>,
}

/// Decides what a station plays. Called from a helper thread, so it may take its time.
pub trait TrackSource: Send {
    /// The next track, or `None` when there is nothing to play at the moment.
    fn next_track(&mut self) -> Option<TrackRequest>;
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
