//! A deck decodes one track ahead of time in its own thread.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;

use rustycast_dsp::db_to_gain;
use rustycast_media::{AbortHandle, Decoder};

use crate::stretch::{Glide, Stretch};
use crate::{BLOCK_SAMPLES, BeatMatch, TrackRequest, frames_to_secs, lock, secs_to_frames};

/// Up to here, decoding from the start is fast, and right even if the file is damaged.
const FAR_SECS: f64 = 300.0;

#[derive(Default)]
struct Shared {
    /// Frames handed over so far, not counting what was cut off before the cue point.
    decoded: AtomicU64,
    // The worker reserves input blocks before stretching them. Never rewrite queued PCM.
    exit: Mutex<ExitQueue>,
    // First steady output frame and the exact source offset after WSOLA.
    steady: std::sync::OnceLock<(u64, i64)>,
    finished: AtomicBool,
    /// Nobody listens any more.
    dropped: AtomicBool,
    failure: Mutex<Option<String>>,
    abort: Mutex<AbortHandle>,
}

#[derive(Default)]
struct ExitQueue {
    reserved: u64,
    scheduled: Option<(u64, f64)>,
}

pub(crate) struct Deck {
    pub outcome: Option<crate::BeatOutcome>,
    exit: Option<(u64, f64)>,
    pub track: TrackRequest,
    /// How it comes in after the song it was prepared for.
    pub beat_match: Option<BeatMatch>,
    glide: Option<Glide>,
    shared: Arc<Shared>,
    blocks: Receiver<Vec<f32>>,
    current: Vec<f32>,
    offset: usize,
    consumed: u64,
    gain: Option<f32>,
    handoff: Option<crate::stems::Handoff>,
}

impl Deck {
    /// Starts decoding. At most `lookahead_secs` of audio are kept in memory.
    /// With `jump`, a late cue point is reached without decoding everything before it.
    pub fn open(
        track: TrackRequest,
        beat_match: Option<BeatMatch>,
        lookahead_secs: f64,
        jump: bool,
    ) -> Self {
        let glide = beat_match.map(|m| m.glide());
        let capacity = (secs_to_frames(lookahead_secs) as usize * 2 / BLOCK_SAMPLES).max(4);
        let (sender, blocks) = sync_channel(capacity);
        let shared = Arc::new(Shared::default());
        let thread = {
            let (shared, track) = (shared.clone(), track.clone());
            move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    decode(&track, glide, jump, &shared, &sender)
                }));
                let failure = match result {
                    Ok(Ok(())) => None,
                    Ok(Err(reason)) => Some(reason),
                    Err(_) => Some("the decoder crashed on this file".into()),
                };
                *lock(&shared.failure) = failure;
                // Set last: whoever sees `finished` also sees the final counters.
                shared.finished.store(true, Ordering::Release);
            }
        };
        if let Err(e) = thread::Builder::new().name("rc-deck".into()).spawn(thread) {
            *lock(&shared.failure) = Some(e.to_string());
            shared.finished.store(true, Ordering::Release);
        }
        Self {
            track,
            beat_match,
            exit: None,
            outcome: None,
            glide,
            shared,
            blocks,
            current: Vec::new(),
            offset: 0,
            consumed: 0,
            gain: None,
            handoff: None,
        }
    }

    fn finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    pub fn buffered(&self) -> u64 {
        self.shared.decoded.load(Ordering::Acquire).saturating_sub(self.consumed)
    }

    /// Enough audio to start without a gap.
    pub fn is_ready(&self) -> bool {
        self.buffered() >= secs_to_frames(0.5) || (self.finished() && self.buffered() > 0)
    }

    /// Why nothing can be played at all.
    pub fn failure(&self) -> Option<String> {
        if !self.finished() || self.shared.decoded.load(Ordering::Acquire) > 0 {
            return None;
        }
        Some(
            lock(&self.shared.failure)
                .clone()
                .unwrap_or_else(|| "nothing to play after the cue point".into()),
        )
    }

    /// Frames until the end, known once the file has been decoded completely.
    pub fn remaining(&self) -> Option<u64> {
        self.finished().then(|| self.buffered())
    }

    pub fn is_over(&self) -> bool {
        self.remaining() == Some(0)
    }

    /// Seconds played, not counting the part before the cue point.
    pub fn played_secs(&self) -> f64 {
        frames_to_secs(self.consumed)
    }

    /// Position in the file, in seconds.
    pub fn position(&self) -> f64 {
        let played = self.played_secs();
        let mut source = self.glide.map_or(played, |g| g.source(played));
        if let Some((at, speed)) = self.exit {
            let t = frames_to_secs(self.consumed.saturating_sub(at));
            source += crate::stretch::exit_source(t, speed) - t;
        }
        self.track.cue_in + source
    }

    /// A decoder can be several seconds ahead, especially on short songs.
    /// Decline a late ramp before changing the speed of the incoming deck.
    pub fn earliest_exit(&self) -> f64 {
        let reserved = frames_to_secs(lock(&self.shared.exit).reserved);
        self.track.cue_in + self.glide.map_or(reserved, |g| g.source(reserved))
    }

    pub fn schedule_exit(&mut self, plan: BeatMatch) -> bool {
        if self.exit.is_some() || plan.ramp_start() < self.steady_from() {
            return false;
        }
        let shift = self.glide.map_or(0., |g| g.source(g.secs()) - g.secs());
        let at = secs_to_frames(plan.ramp_start() - self.track.cue_in - shift);
        let mut queue = lock(&self.shared.exit);
        if at < queue.reserved || self.finished() {
            return false;
        }
        self.exit = Some((at, plan.outgoing));
        queue.scheduled = self.exit;
        true
    }

    pub fn cancel_exit(&mut self) {
        let mut queue = lock(&self.shared.exit);
        if queue.scheduled.take().is_some() {
            self.exit = None;
        }
    }

    pub fn until_mix(&self, plan: BeatMatch) -> Option<u64> {
        if plan.outgoing != 1. {
            let (at, _) = self.exit?;
            return (at + secs_to_frames(crate::beats::RAMP)).checked_sub(self.consumed);
        }
        let wait = plan.start - self.position();
        (wait > -1e-5).then(|| secs_to_frames(wait))
    }

    /// From this position on, the song has its own speed.
    pub fn steady_from(&self) -> f64 {
        if self.exit.is_some() {
            return f64::INFINITY;
        }
        self.track.cue_in + self.glide.map_or(0.0, |g| g.source(g.secs()))
    }

    /// WSOLA's final offset can differ from the planned time by several
    /// milliseconds. Only subtract when the decoder has confirmed exact alignment.
    pub fn stem_start(&self, frames: u64) -> Option<u64> {
        let outro = self.track.outro.as_ref()?;
        if self.exit.is_some() {
            return None;
        }
        let (steady, shift) = *self.shared.steady.get()?;
        let first =
            (secs_to_frames(self.track.cue_in) + self.consumed).checked_add_signed(shift)?;
        (self.consumed >= steady && outro.covers(first, frames)).then_some(first)
    }

    pub fn handoff(&mut self, first: u64, length: u64, vocal: Option<f64>, bass: bool) {
        self.handoff = Some(crate::stems::Handoff::new(first, length, vocal, bass));
    }

    /// Whether separated vocals and bass are taken out of the end.
    pub fn stems(&self) -> (bool, bool) {
        self.handoff.as_ref().map_or((false, false), crate::stems::Handoff::parts)
    }

    /// Fills `out` as far as audio is available and returns the number of samples written.
    pub fn read(&mut self, out: &mut [f32], dsp: &rustycast_dsp::DspSettings) -> usize {
        // Read the live preset even for preloaded or already playing tracks.
        let target = db_to_gain(self.track.playback_gain_db(dsp));
        let start = self.gain.unwrap_or(target);
        let mut written = 0;
        while written < out.len() {
            if self.offset == self.current.len() {
                match self.blocks.try_recv() {
                    Ok(block) => (self.current, self.offset) = (block, 0),
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                }
            }
            let n = (out.len() - written).min(self.current.len() - self.offset);
            let source = &self.current[self.offset..self.offset + n];
            out[written..written + n].copy_from_slice(source);
            self.offset += n;
            written += n;
        }
        if let (Some(handoff), Some(outro)) = (&mut self.handoff, &self.track.outro) {
            handoff.apply(outro, &mut out[..written]);
        }
        if written > 0 {
            self.gain = Some(target);
            if start != target || target != 1.0 {
                let step = (target - start) / (written / 2) as f32;
                for (i, frame) in out[..written].chunks_exact_mut(2).enumerate() {
                    let gain = start + step * (i + 1) as f32;
                    frame[0] *= gain;
                    frame[1] *= gain;
                }
            }
        }
        self.consumed += written as u64 / 2;
        written
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        // The thread ends by itself once sending fails. On the way to a late cue point it sends
        // nothing, and a stuck ffmpeg needs help.
        self.shared.dropped.store(true, Ordering::Relaxed);
        lock(&self.shared.abort).abort();
    }
}

fn decode(
    track: &TrackRequest,
    glide: Option<Glide>,
    jump: bool,
    shared: &Shared,
    sender: &SyncSender<Vec<f32>>,
) -> Result<(), String> {
    let cue_in = secs_to_frames(track.cue_in);
    let (mut decoder, start) = if jump && track.cue_in >= FAR_SECS {
        Decoder::open_near(&track.path, cue_in)
    } else {
        Decoder::open(&track.path).map(|decoder| (decoder, 0))
    }
    .map_err(|e| e.to_string())?;
    *lock(&shared.abort) = decoder.abort_handle();

    let mut skip = (cue_in - start) as usize * 2;
    let mut left = match track.cue_out {
        Some(end) if end > track.cue_in => secs_to_frames(end - track.cue_in) as usize * 2,
        _ => usize::MAX,
    };
    let mut stretch = glide.map(Stretch::new);
    let mut input_frames = 0u64;
    let mut output_frames = 0u64;
    if stretch.is_none() {
        let _ = shared.steady.set((0, 0));
    }
    let mut exit: Option<Stretch> = None;
    let mut raw = Vec::new();
    let mut decoded: Vec<f32> = Vec::with_capacity(BLOCK_SAMPLES * 8);
    let mut pending: Vec<f32> = Vec::with_capacity(BLOCK_SAMPLES * 8);
    loop {
        if shared.dropped.load(Ordering::Relaxed) {
            return Ok(());
        }
        let more = decoder.read(&mut decoded);
        if skip > 0 {
            let n = skip.min(decoded.len());
            decoded.drain(..n);
            skip -= n;
        }
        let ended = !matches!(more, Ok(true)) || decoded.len() >= left;
        decoded.truncate(left);
        left -= decoded.len();
        raw.clear();
        match &mut stretch {
            Some(stretch) => {
                input_frames += decoded.len() as u64 / 2;
                stretch.push(&decoded, &mut raw);
                output_frames += raw.len() as u64 / 2;
                if stretch.steady() && shared.steady.get().is_none() {
                    let _ = shared
                        .steady
                        .set((output_frames, input_frames as i64 - output_frames as i64));
                }
                if ended {
                    stretch.finish(&mut raw);
                }
            }
            None => std::mem::swap(&mut decoded, &mut raw),
        }
        let mut offset = 0;
        if exit.is_none() {
            let mut queue = lock(&shared.exit);
            let first = queue.reserved;
            queue.reserved += raw.len() as u64 / 2;
            if let Some((at, speed)) = queue.scheduled
                && at < queue.reserved
            {
                queue.scheduled = None;
                drop(queue);
                offset = (at - first) as usize * 2;
                pending.extend_from_slice(&raw[..offset]);
                exit = Some(Stretch::outgoing(speed));
            }
        }
        if let Some(s) = &mut exit {
            s.push(&raw[offset..], &mut pending);
            if ended {
                s.finish(&mut pending);
            }
        } else {
            pending.extend_from_slice(&raw);
        }
        decoded.clear();
        let mut used = 0;
        while pending.len() - used >= BLOCK_SAMPLES || (ended && used < pending.len()) {
            let n = BLOCK_SAMPLES.min(pending.len() - used);
            let block = pending[used..used + n].to_vec();
            // Counted before sending, so that the reader never sees more audio than announced.
            shared.decoded.fetch_add(n as u64 / 2, Ordering::AcqRel);
            if sender.send(block).is_err() {
                return Ok(());
            }
            used += n;
        }
        pending.drain(..used);
        if ended {
            // An error half way through only shortens the track.
            return more.map(|_| ()).map_err(|e| e.to_string());
        }
    }
}
