//! Joins tracks: preloads the next one, crossfades, skips and recovers from bad files.

use std::f32::consts::FRAC_PI_2;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustycast_dsp::DspSettings;

#[cfg(test)]
use crate::beat_match;
use crate::beats::{RAMP, earliest, plan_beats};
use crate::deck::Deck;
use crate::transition::QUICK_START_SECS;
use crate::{
    BLOCK_FRAMES, BLOCK_SAMPLES, BeatMatch, StartDelay, TrackRequest, TrackSource, frames_to_secs,
    lock, secs_to_frames,
};

/// Audio kept in memory on top of the crossfade.
pub(crate) const LOOKAHEAD_SECS: f64 = 4.0;
/// How early the next track is prepared when the current one has a mix point.
const PRELOAD_SECS: f64 = 5.0;
const SKIP_FADE_SECS: f64 = 0.8;
const STOP_FADE_SECS: f64 = 3.0;
/// A track that delivers nothing for this long is given up.
const STARVED_SECS: f64 = 5.0;
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// A preview has its own limit, and nobody else waits for it.
const PREVIEW_LOAD_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    Finished,
    Skipped,
    Broken,
}

#[derive(Clone, Debug)]
pub enum MixerEvent {
    Beat {
        mode: crate::BeatMode,
        outcome: crate::BeatOutcome,
    },
    Started {
        track: Arc<TrackRequest>,
    },
    Ended {
        track: Arc<TrackRequest>,
        played_secs: f64,
        reason: EndReason,
    },
    /// Nothing is playing any more and nothing is ready.
    Silence,
}

struct Change {
    fade_out: u64,
    fade_in: u64,
    reason: EndReason,
    swap: bool,
    stems: Option<(u64, Option<f64>)>,
}

struct Playing {
    deck: Deck,
    track: Arc<TrackRequest>,
    fade_in: Fade,
    bass: Bass,
}

/// One low-pass per channel. The high band is the exact remainder, so outside
/// the handoff the original audio passes unchanged.
#[derive(Default)]
struct Bass {
    low: [f32; 2],
    position: u64,
    length: u64,
    outgoing: bool,
}

impl Bass {
    fn swap(&mut self, length: u64, outgoing: bool) {
        self.length = length;
        self.position = 0;
        self.outgoing = outgoing;
    }

    fn add(&mut self, out: &mut [f32], input: &[f32], gain: f32) {
        let cut = if self.position < self.length {
            self.position += 1;
            let x = (self.position as f32 / self.length as f32 * 5.0 - 2.0).clamp(0.0, 1.0);
            let smooth = x * x * (3.0 - 2.0 * x);
            if self.outgoing { smooth } else { 1.0 - smooth }
        } else {
            0.0
        };
        // 140 Hz at the engine's 48 kHz sample rate.
        const ALPHA: f32 = 0.01816;
        for ch in 0..2 {
            self.low[ch] += ALPHA * (input[ch] - self.low[ch]);
            out[ch] += gain * (input[ch] - cut * self.low[ch]);
        }
    }
}

/// A quarter of a sine wave, so that two overlapping fades keep the power constant.
#[derive(Clone, Copy)]
struct Fade {
    position: u64,
    length: u64,
    /// Length of the fade on the other deck, if it differs and both begin together.
    other: u64,
}

impl Fade {
    fn new(length: u64) -> Self {
        Self::paired(length, length)
    }

    /// An old song that stays longer than the new one takes to come in would add to its level.
    /// Both make room for each other instead.
    fn paired(length: u64, other: u64) -> Self {
        Self { position: 0, length, other }
    }

    fn done(&self) -> bool {
        self.position >= self.length.max(self.other)
    }

    fn angle(&self, length: u64) -> f32 {
        FRAC_PI_2 * (self.position as f32 / length.max(1) as f32).min(1.0)
    }

    /// Brings the sum of both powers back to one.
    fn share(&self, rising: u64, falling: u64) -> f32 {
        if self.length == self.other {
            return 1.0;
        }
        let power = self.angle(rising).sin().powi(2) + self.angle(falling).cos().powi(2);
        power.max(1.0).sqrt().recip()
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.done() {
            return 1.0;
        }
        self.position += 1;
        self.angle(self.length).sin() * self.share(self.length, self.other)
    }

    /// The falling counterpart.
    #[inline]
    fn next_down(&mut self) -> f32 {
        if self.done() {
            return 0.0;
        }
        self.position += 1;
        self.angle(self.length).cos() * self.share(self.other, self.length)
    }
}

struct Leaving {
    playing: Playing,
    fade: Fade,
    reason: EndReason,
}

/// How songs follow each other. The panel can change it at any time.
#[derive(Debug, Default)]
pub(crate) struct Mixing {
    /// Length of the crossfade in frames.
    pub crossfade: AtomicU64,
    /// Whether to match beats.
    pub beats: AtomicBool,
    pub bass_swap: AtomicBool,
    /// Whether decoding may begin near a late cue point instead of at the start of the file.
    /// Previews need that for long recordings. On air there is time, and nothing to gain.
    pub jump: bool,
}

impl Mixing {
    fn crossfade(&self) -> u64 {
        self.crossfade.load(Ordering::Relaxed)
    }

    fn beats(&self) -> bool {
        self.beats.load(Ordering::Relaxed)
    }
}

struct Outgoing {
    track: Arc<TrackRequest>,
    steady: f64,
    earliest_exit: f64,
}

enum LoaderRequest {
    /// Choose and open a track. It follows this one, whose speed is steady from a position on.
    Next(Option<Outgoing>, Instant, StartDelay),
    Dropped(TrackRequest),
    Failed(TrackRequest, String),
}

pub(crate) struct Mixer {
    current: Option<Playing>,
    next: Option<Deck>,
    leaving: Vec<Leaving>,
    mixing: Arc<Mixing>,
    /// True while the loader works on a request.
    loading: bool,
    /// Drop whatever the loader delivers for an outdated request.
    discard: bool,
    /// Leave the current track as soon as the next one is ready.
    skip: bool,
    paused: bool,
    /// Begin the first track without a fade, because it goes on from where it was.
    seamless: bool,
    /// Tells the loader that nobody waits any more.
    gone: Arc<AtomicBool>,
    starved: u64,
    silent: bool,
    to_loader: Sender<LoaderRequest>,
    from_loader: Receiver<Deck>,
    scratch: Vec<f32>,
}

impl Mixer {
    pub fn new(source: Arc<Mutex<Box<dyn TrackSource>>>, mixing: Arc<Mixing>) -> Self {
        let (to_loader, requests) = channel();
        let (sender, from_loader) = channel();
        let shared = mixing.clone();
        let gone = Arc::new(AtomicBool::new(false));
        let stop = gone.clone();
        thread::Builder::new()
            .name("rc-loader".into())
            .spawn(move || load_tracks(&source, &shared, &requests, &sender, &stop))
            .expect("the system can start threads");
        Self {
            current: None,
            next: None,
            leaving: Vec::new(),
            mixing,
            loading: false,
            discard: false,
            skip: false,
            paused: false,
            seamless: false,
            gone,
            starved: 0,
            silent: false,
            to_loader,
            from_loader,
            scratch: vec![0.0; BLOCK_SAMPLES],
        }
    }

    /// For rendering faster than real time: the first track goes on without a fade.
    pub fn offline(mut self) -> Self {
        self.seamless = true;
        self
    }

    /// Whether the helper threads are as far ahead as they always are in real time. Without this,
    /// the result of fast rendering would depend on luck. `exhausted` means that the source has
    /// nothing more to give.
    pub fn settled(&mut self, exhausted: bool) -> bool {
        self.receive();
        let full = self.mixing.crossfade() + secs_to_frames(LOOKAHEAD_SECS);
        let short = |deck: &Deck, frames| deck.buffered() < frames && deck.remaining().is_none();
        (exhausted || !self.loading)
            && !self.current.as_ref().is_some_and(|p| short(&p.deck, full))
            && !self.leaving.iter().any(|l| short(&l.playing.deck, BLOCK_FRAMES as u64))
    }

    /// The request and the position on air, and whether nothing else is heard.
    pub fn on_air(&self) -> Option<(i64, f64, bool)> {
        let p = self.current.as_ref()?;
        let position = p.deck.position();
        let steady =
            self.leaving.is_empty() && p.fade_in.done() && position >= p.deck.steady_from();
        Some((p.track.id, position, steady))
    }

    /// Frames until both fades of the latest change are over, and whether the vocals and the bass
    /// of the old track are taken out separately.
    pub fn handover(&self) -> (u64, (bool, bool)) {
        let fade_in = self.current.as_ref().map_or(0, |p| p.fade_in.length);
        self.leaving.last().map_or((fade_in, (false, false)), |l| {
            (fade_in.max(l.fade.length), l.playing.deck.stems())
        })
    }

    pub fn is_silent(&self) -> bool {
        self.current.is_none() && self.leaving.is_empty()
    }

    pub fn current(&self) -> Option<(&Arc<TrackRequest>, f64)> {
        self.current.as_ref().map(|p| (&p.track, p.deck.position()))
    }

    /// Moves on to the next track. With `requeue`, whatever was prepared is replaced by a fresh
    /// decision, which is how urgent items get in.
    pub fn skip(&mut self, requeue: bool) {
        self.skip = true;
        if requeue {
            self.drop_prepared();
        }
    }

    /// Fades to silence and stays silent until [`Mixer::resume`].
    pub fn pause(&mut self, events: &mut Vec<MixerEvent>) {
        if !self.paused {
            self.paused = true;
            self.drop_prepared();
            self.leave(Fade::new(secs_to_frames(STOP_FADE_SECS)), EndReason::Skipped, events);
        }
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Forgets the prepared track, so that the choice is made again.
    pub fn refresh(&mut self) {
        self.drop_prepared();
    }

    fn drop_prepared(&mut self) {
        if let Some(deck) = self.next.take() {
            if let Some(p) = &mut self.current {
                p.deck.cancel_exit();
            }
            let _ = self.to_loader.send(LoaderRequest::Dropped(deck.track.clone()));
        }
        self.discard |= self.loading;
    }

    fn leave(&mut self, fade: Fade, reason: EndReason, events: &mut Vec<MixerEvent>) {
        if let Some(playing) = self.current.take() {
            events.push(MixerEvent::Ended {
                track: playing.track.clone(),
                played_secs: playing.deck.played_secs(),
                reason,
            });
            if fade.length > 0 && !playing.deck.is_over() {
                self.leaving.push(Leaving { playing, fade, reason });
            }
        }
        self.skip = false;
        self.starved = 0;
    }

    fn receive(&mut self) {
        while let Ok(mut deck) = self.from_loader.try_recv() {
            self.loading = false;
            if std::mem::take(&mut self.discard) || self.paused {
                let _ = self.to_loader.send(LoaderRequest::Dropped(deck.track.clone()));
            } else {
                if let Some(plan) = deck.beat_match
                    && plan.outgoing != 1.
                    && (self.skip
                        || !self.current.as_mut().is_some_and(|p| p.deck.schedule_exit(plan)))
                {
                    deck.beat_match = None;
                    deck.outcome = Some(crate::BeatOutcome::Late);
                }
                self.next = Some(deck);
            }
        }
    }

    fn wants_next(&self) -> bool {
        if self.paused || self.loading || self.next.is_some() {
            return false;
        }
        let Some(playing) = &self.current else { return true };
        let fade = frames_to_secs(self.mixing.crossfade());
        let matched = || {
            earliest(&playing.track, fade).map(|at| {
                // The outgoing WSOLA runs on the decoder, ahead of the audio thread.
                if fade > 0. && playing.track.beat_mode != crate::BeatMode::Conservative {
                    at - RAMP * 1.03 - fade - LOOKAHEAD_SECS
                } else {
                    at
                }
            })
        };
        let mix_at = playing.track.mix_point();
        let mix_at = if self.mixing.beats() { matched().or(mix_at) } else { mix_at };
        let mix_soon = mix_at.is_some_and(|at| playing.deck.position() >= at - PRELOAD_SECS);
        self.skip || mix_soon || playing.deck.remaining().is_some()
    }

    /// Frames until the prepared track starts with matched beats, and how long both overlap.
    /// `None` if it does not, or if it is too late.
    fn match_in(&self) -> Option<(u64, u64)> {
        let m = self.next.as_ref()?.beat_match?;
        Some((self.current.as_ref()?.deck.until_mix(m)?, secs_to_frames(m.secs)))
    }

    /// Decides whether the prepared track starts now, and how long the overlap lasts.
    fn transition(&self) -> Option<Change> {
        let next = self.next.as_ref()?;
        let quick = secs_to_frames(QUICK_START_SECS);
        let cut = |fade_out, reason| {
            Some(Change { fade_out, fade_in: quick, reason, swap: false, stems: None })
        };
        let Some(playing) = &self.current else {
            let change = cut(0, EndReason::Finished);
            return change.map(|c| if self.seamless { Change { fade_in: 0, ..c } } else { c });
        };
        let remaining = playing.deck.remaining();
        if self.skip {
            return cut(secs_to_frames(SKIP_FADE_SECS), EndReason::Skipped);
        }
        if remaining == Some(0) {
            return cut(0, EndReason::Finished);
        }
        let crossfade = self.mixing.crossfade();
        if crossfade == 0 || !playing.track.crossfade || !next.track.crossfade {
            return None;
        }
        let finish = |fade, matched| {
            let first = playing.deck.stem_start(fade);
            let plan = playing.track.plan_transition(
                &next.track,
                frames_to_secs(fade),
                matched,
                self.mixing.bass_swap.load(Ordering::Relaxed),
                first.map(frames_to_secs),
            );
            Change {
                fade_out: secs_to_frames(plan.fade_out),
                fade_in: secs_to_frames(plan.fade_in),
                reason: EndReason::Finished,
                swap: plan.bass_swap,
                stems: first
                    .filter(|_| plan.stem_vocal.is_some() || plan.stem_bass)
                    .map(|at| (at, plan.stem_vocal)),
            }
        };
        // Too late for a match, the usual crossfade is left.
        if let Some((wait, fade)) = self.match_in() {
            return (wait == 0).then(|| finish(fade, next.beat_match));
        }
        if let Some(at) = playing.track.mix_point() {
            let fade = crossfade.min(remaining.unwrap_or(u64::MAX));
            return (playing.deck.position() >= at).then(|| finish(fade, None));
        }
        // Without a mix point the overlap ends exactly with the file. Short tracks are not
        // consumed by their own crossfade.
        let half = secs_to_frames(playing.deck.played_secs()) + remaining?;
        let fade = crossfade.min(half / 2);
        (remaining? <= fade).then(|| {
            let fade = remaining.unwrap_or(fade);
            finish(fade, None)
        })
    }

    pub fn render(&mut self, out: &mut [f32], events: &mut Vec<MixerEvent>, dsp: &DspSettings) {
        out.fill(0.0);
        self.receive();
        if self.wants_next() {
            let playing = self.current.as_ref();
            let before = playing.filter(|_| !self.skip).map(|p| Outgoing {
                track: p.track.clone(),
                steady: p.deck.steady_from(),
                earliest_exit: p.deck.earliest_exit(),
            });
            let delay = playing.filter(|_| !self.skip).map_or_else(StartDelay::default, |p| {
                p.track.next_start(
                    p.deck.position(),
                    p.deck.remaining().map(frames_to_secs),
                    frames_to_secs(self.mixing.crossfade()),
                )
            });
            let request = LoaderRequest::Next(before, Instant::now(), delay);
            self.loading = self.to_loader.send(request).is_ok();
        }
        // Beats have to meet exactly, also in the middle of a block.
        let wait = self.match_in().map_or(0, |(wait, _)| wait as usize * 2);
        if !self.skip && (1..out.len()).contains(&wait) {
            let (before, after) = out.split_at_mut(wait);
            self.mix(before, events, dsp);
            self.advance(events);
            self.mix(after, events, dsp);
        } else {
            self.advance(events);
            self.mix(out, events, dsp);
        }

        let over = self.current.as_ref().is_some_and(|p| p.deck.is_over());
        if over && self.next.is_none() {
            // Report the end right away instead of when something else is found.
            self.leave(Fade::new(0), EndReason::Finished, events);
        }
        if self.current.is_none() && self.leaving.is_empty() && !self.silent {
            self.silent = true;
            events.push(MixerEvent::Silence);
        }
    }

    /// Starts the prepared track if it is time.
    fn advance(&mut self, events: &mut Vec<MixerEvent>) {
        if !self.paused
            && let Some(Change { fade_out, fade_in, reason, swap, stems }) = self.transition()
        {
            let mut bass = Bass::default();
            if let Some(current) = &mut self.current {
                if let Some((first, vocal)) = stems {
                    current.deck.handoff(first, fade_out, vocal, swap);
                } else if swap {
                    current.bass.swap(fade_out, true);
                }
                if swap {
                    bass.swap(fade_out, false);
                }
            }
            if reason == EndReason::Finished
                && let Some(deck) = &self.next
                && let Some(mut outcome) = deck.outcome
            {
                if deck.beat_match.is_some() && !matches!(self.match_in(), Some((0, _))) {
                    outcome = crate::BeatOutcome::Late;
                }
                events.push(MixerEvent::Beat { mode: deck.track.beat_mode, outcome });
            }
            let (rise, fall) = if stems.is_some_and(|(_, vocal)| vocal.is_some()) {
                (Fade::paired(fade_in, fade_out), Fade::paired(fade_out, fade_in))
            } else {
                (Fade::new(fade_in), Fade::new(fade_out))
            };
            self.leave(fall, reason, events);
            let deck = self.next.take().expect("transition requires a prepared track");
            let track = Arc::new(deck.track.clone());
            events.push(MixerEvent::Started { track: track.clone() });
            self.current = Some(Playing { deck, track, fade_in: rise, bass });
            self.silent = false;
        }
    }

    /// Adds everything that is playing to `out`.
    fn mix(&mut self, out: &mut [f32], events: &mut Vec<MixerEvent>, dsp: &DspSettings) {
        for leaving in &mut self.leaving {
            let n = leaving.playing.deck.read(&mut self.scratch[..out.len()], dsp);
            for (o, s) in out[..n].chunks_exact_mut(2).zip(self.scratch[..n].chunks_exact(2)) {
                // A track that is skipped during its own fade-in must not jump in level.
                let gain = leaving.fade.next_down() * leaving.playing.fade_in.next();
                leaving.playing.bass.add(o, s, gain);
            }
        }
        self.leaving.retain(|l| {
            let done = l.fade.done() || l.playing.deck.is_over();
            debug_assert!(l.reason != EndReason::Broken);
            !done
        });

        let mut broken = false;
        if let Some(playing) = &mut self.current {
            let n = playing.deck.read(&mut self.scratch[..out.len()], dsp);
            for (o, s) in out[..n].chunks_exact_mut(2).zip(self.scratch[..n].chunks_exact(2)) {
                let gain = playing.fade_in.next();
                playing.bass.add(o, s, gain);
            }
            if n == out.len() || playing.deck.is_over() {
                self.starved = 0;
            } else {
                self.starved += (out.len() - n) as u64 / 2;
                broken = frames_to_secs(self.starved) > STARVED_SECS;
            }
        }
        if broken {
            if let Some(playing) = &self.current {
                let failed = LoaderRequest::Failed(
                    playing.deck.track.clone(),
                    "the file stopped delivering audio".into(),
                );
                let _ = self.to_loader.send(failed);
            }
            self.leave(Fade::new(0), EndReason::Broken, events);
        }
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
    }
}

/// Runs next to the audio thread, because choosing and opening a track can be slow.
fn load_tracks(
    source: &Mutex<Box<dyn TrackSource>>,
    mixing: &Mixing,
    requests: &Receiver<LoaderRequest>,
    decks: &Sender<Deck>,
    gone: &AtomicBool,
) {
    let mut failures = 0u32;
    while let Ok(request) = requests.recv() {
        match request {
            LoaderRequest::Dropped(track) => lock(source).track_dropped(&track),
            LoaderRequest::Failed(track, reason) => lock(source).track_failed(&track, &reason),
            LoaderRequest::Next(before, requested, delay) => loop {
                // Notices about dropped tracks come first: they influence the decision.
                while let Ok(other) = requests.try_recv() {
                    match other {
                        LoaderRequest::Dropped(track) => lock(source).track_dropped(&track),
                        LoaderRequest::Failed(track, why) => {
                            lock(source).track_failed(&track, &why)
                        }
                        LoaderRequest::Next(..) => {}
                    }
                }
                // Retrying an empty source or a failed file must not push the start into the future.
                let elapsed = requested.elapsed();
                let left = StartDelay {
                    mix: delay.mix.saturating_sub(elapsed),
                    end: delay.end.saturating_sub(elapsed),
                };
                let Some(track) = lock(source).next_track_in(left) else {
                    match wait(requests, source, Duration::from_millis(500)) {
                        true => continue,
                        false => return,
                    }
                };
                let overlap = frames_to_secs(mixing.crossfade());
                let decision = before
                    .as_ref()
                    .filter(|prev| {
                        mixing.beats() && overlap > 0. && prev.track.crossfade && track.crossfade
                    })
                    .map(|before| {
                        let m = plan_beats(&before.track, &track, overlap)?;
                        let late = if m.outgoing == 1. {
                            m.start < before.steady
                        } else {
                            m.ramp_start()
                                < before.steady.max(
                                    before.earliest_exit + requested.elapsed().as_secs_f64() + 0.5,
                                )
                        };
                        if late {
                            return Err(crate::BeatOutcome::Late);
                        }
                        Ok(m)
                    });
                let plan = decision.and_then(Result::ok);
                match open(track, plan, overlap + LOOKAHEAD_SECS, mixing.jump, gone) {
                    Ok(mut deck) => {
                        deck.outcome = decision.map(|d| d.map_or_else(|e| e, BeatMatch::outcome));
                        failures = 0;
                        if decks.send(deck).is_err() {
                            return;
                        }
                        break;
                    }
                    // The track is not to blame.
                    Err(_) if gone.load(Ordering::Relaxed) => return,
                    Err(failed) => {
                        let (track, reason) = *failed;
                        lock(source).track_failed(&track, &reason);
                        failures += 1;
                        // One bad file should not cause a pause, a missing disk should.
                        if failures >= 5 {
                            let secs = 1u64 << (failures - 5).min(5);
                            if !wait(requests, source, Duration::from_secs(secs)) {
                                return;
                            }
                        }
                    }
                }
            },
        }
    }
}

/// Sleeps, but returns false immediately when the mixer is gone.
fn wait(
    requests: &Receiver<LoaderRequest>,
    source: &Mutex<Box<dyn TrackSource>>,
    time: Duration,
) -> bool {
    use std::sync::mpsc::RecvTimeoutError;
    match requests.recv_timeout(time) {
        Ok(LoaderRequest::Dropped(track)) => lock(source).track_dropped(&track),
        Ok(LoaderRequest::Failed(track, reason)) => lock(source).track_failed(&track, &reason),
        Ok(LoaderRequest::Next(..)) | Err(RecvTimeoutError::Timeout) => {}
        Err(RecvTimeoutError::Disconnected) => return false,
    }
    true
}

fn open(
    track: TrackRequest,
    beat_match: Option<BeatMatch>,
    lookahead_secs: f64,
    jump: bool,
    gone: &AtomicBool,
) -> Result<Deck, Box<(TrackRequest, String)>> {
    let deck = Deck::open(track, beat_match, lookahead_secs, jump);
    let started = std::time::Instant::now();
    let limit = if jump { PREVIEW_LOAD_TIMEOUT } else { LOAD_TIMEOUT };
    loop {
        if deck.is_ready() {
            return Ok(deck);
        }
        if let Some(reason) = deck.failure() {
            return Err(Box::new((deck.track.clone(), reason)));
        }
        if gone.load(Ordering::Relaxed) || started.elapsed() > limit {
            return Err(Box::new((
                deck.track.clone(),
                "the file could not be opened in time".into(),
            )));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use rustycast_media::{Grid, MusicalKey};

    use super::*;
    use crate::Beats;

    /// A 48 kHz stereo WAV with a constant level, which makes gains directly visible.
    fn constant(dir: &Path, name: &str, level: f32, secs: f32) -> PathBuf {
        let path = dir.join(name);
        let samples = (secs * 48_000.0) as u32 * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + samples * 2).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(192_000u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend((samples * 2).to_le_bytes());
        let value = ((level * 32768.0) as i16).to_le_bytes();
        wav.extend((0..samples).flat_map(|_| value));
        std::fs::write(&path, wav).unwrap();
        path
    }

    #[derive(Default)]
    struct Log {
        failed: Vec<(i64, String)>,
        dropped: Vec<i64>,
        exhausted: bool,
        delays: Vec<StartDelay>,
    }

    struct List(Vec<TrackRequest>, Arc<Mutex<Log>>);

    impl TrackSource for List {
        fn next_track_in(&mut self, delay: StartDelay) -> Option<TrackRequest> {
            lock(&self.1).delays.push(delay);
            self.next_track()
        }
        fn next_track(&mut self) -> Option<TrackRequest> {
            lock(&self.1).exhausted = self.0.is_empty();
            (!self.0.is_empty()).then(|| self.0.remove(0))
        }
        fn track_failed(&mut self, track: &TrackRequest, reason: &str) {
            lock(&self.1).failed.push((track.id, reason.into()));
        }
        fn track_dropped(&mut self, track: &TrackRequest) {
            lock(&self.1).dropped.push(track.id);
        }
    }

    struct Rig {
        mixer: Mixer,
        audio: Vec<f32>,
        events: Vec<(f64, MixerEvent)>,
        log: Arc<Mutex<Log>>,
    }

    impl Rig {
        fn new(tracks: Vec<TrackRequest>, crossfade: f64) -> Self {
            let log = Arc::new(Mutex::default());
            let source: Box<dyn TrackSource> = Box::new(List(tracks, log.clone()));
            let mixing = Arc::new(Mixing {
                crossfade: AtomicU64::new(secs_to_frames(crossfade)),
                beats: AtomicBool::new(true),
                bass_swap: AtomicBool::new(false),
                jump: false,
            });
            let mixer = Mixer::new(Arc::new(Mutex::new(source)), mixing);
            Self { mixer, audio: Vec::new(), events: Vec::new(), log }
        }

        fn secs(&self) -> f64 {
            self.audio.len() as f64 / 96_000.0
        }

        /// Renders faster than real time, but gives the helper threads the head start they
        /// would have in reality: the deck is always full or knows its end.
        fn run(&mut self, secs: f64) {
            let end = self.secs() + secs;
            let mut block = vec![0.0; BLOCK_SAMPLES];
            while self.secs() < end - 1e-9 {
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(5) {
                    let exhausted = lock(&self.log).exhausted;
                    if self.mixer.settled(exhausted) {
                        break;
                    }
                    thread::sleep(Duration::from_micros(200));
                }
                let mut events = Vec::new();
                let now = self.secs();
                self.mixer.render(&mut block, &mut events, &DspSettings::default());
                self.events.extend(events.into_iter().map(|e| (now, e)));
                self.audio.extend_from_slice(&block);
            }
        }

        fn level(&self, secs: f64) -> f32 {
            self.audio[(secs * 48_000.0).round() as usize * 2]
        }

        fn started(&self) -> Vec<(i64, f64)> {
            let start = |(t, e): &(f64, MixerEvent)| match e {
                MixerEvent::Started { track } => Some((track.id, *t)),
                _ => None,
            };
            self.events.iter().filter_map(start).collect()
        }

        /// Time of the first audible sample. Loading takes a moment.
        fn onset(&self) -> f64 {
            self.started()[0].1
        }
    }

    fn track(id: i64, path: PathBuf) -> TrackRequest {
        TrackRequest { id, path, crossfade: true, ..Default::default() }
    }

    #[test]
    fn crossfade_overlaps_the_end_of_the_file_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let a = track(1, constant(dir.path(), "a.wav", 0.5, 10.0));
        let b = track(2, constant(dir.path(), "b.wav", 0.5, 10.0));
        let mut rig = Rig::new(vec![a, b], 4.0);
        rig.run(18.0);
        let delay = lock(&rig.log).delays[1];
        assert!(delay.mix.as_secs_f64() > 3.0);
        assert_eq!(delay.end - delay.mix, Duration::from_secs(4));
        let t0 = rig.onset();
        assert!((rig.started()[1].1 - t0 - 6.0).abs() < 0.03, "{:?}", rig.started());
        // Equal power: the middle of the fade has both at 0.707.
        assert!((rig.level(t0 + 8.0) - 0.707).abs() < 0.01);
        assert!((rig.level(t0 + 12.0) - 0.5).abs() < 0.01);
        let quietest =
            (50..1_580).map(|i| rig.level(t0 + i as f64 / 100.0)).fold(f32::MAX, f32::min);
        assert!(quietest > 0.49, "there is a gap down to {quietest}");
    }

    #[test]
    fn the_bass_changes_hands_without_muting_the_high_band() {
        // A 40 Hz signal on the left, 3 kHz on the right.
        let mut old = Bass::default();
        let mut new = Bass::default();
        old.swap(48_000, true);
        new.swap(48_000, false);
        let mut power = [[0.0_f32; 4]; 2];
        for n in 0..48_000 {
            let t = n as f32 / 48_000.0;
            let input = [
                (t * std::f32::consts::TAU * 40.0).sin(),
                (t * std::f32::consts::TAU * 3000.0).sin(),
            ];
            let (mut a, mut b) = ([0.0; 2], [0.0; 2]);
            old.add(&mut a, &input, 1.0);
            new.add(&mut b, &input, 1.0);
            if (0.1..0.4).contains(&t) || (0.6..0.9).contains(&t) {
                for (v, x) in power[usize::from(t > 0.5)].iter_mut().zip([a[0], b[0], a[1], b[1]]) {
                    *v += x * x;
                }
            }
        }
        assert!(power[0][0] > power[0][1] * 10.0 && power[1][1] > power[1][0] * 10.0);
        for band in power {
            assert!((0.95..1.05).contains(&(band[2] / band[3])));
        }
    }

    #[test]
    fn bass_swap_reaches_the_mixer_only_during_a_crossfade() {
        let dir = tempfile::tempdir().unwrap();
        let a = track(1, constant(dir.path(), "a.wav", 0.5, 6.0));
        let b = track(2, constant(dir.path(), "b.wav", 0.5, 6.0));
        let mut rig = Rig::new(vec![a, b], 2.0);
        rig.mixer.mixing.bass_swap.store(true, Ordering::Relaxed);
        rig.run(8.0);
        let t = rig.onset();
        assert!((rig.level(t + 3.0) - 0.5).abs() < 0.01);
        assert!((rig.level(t + 5.0) - 0.354).abs() < 0.02);
        assert!((rig.level(t + 7.0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_separated_voice_fades_gently_and_only_over_matched_beats() {
        let dir = tempfile::tempdir().unwrap();
        let beats = Beats {
            profiles: Default::default(),
            phrases: vec![],
            grid: Grid::steady(120., 0.25),
            bars: true,
            key: MusicalKey::parse("8A").unwrap(),
            energy: None,
            mix_at: None,
        };
        let song = |id, name, level| TrackRequest {
            cue_out: Some(30.),
            mix_at: Some(22.),
            beats: Some(beats.clone()),
            ..track(id, constant(dir.path(), name, level, 30.))
        };
        let mut a = song(1, "old.wav", 0.5);
        a.smart = Some(crate::SmartMix { vocal_tail: Some(0.), ..Default::default() });
        // The new song is silent, so that only the old one is measured.
        let mut b = song(2, "new.wav", 0.);
        b.smart = Some(crate::SmartMix { vocal_in: Some(3.), ..Default::default() });
        let render = |voice: i16, b: &TrackRequest| {
            let mut pcm = vec![0; crate::Outro::BYTES];
            pcm[..8].copy_from_slice(&(10 * 48_000u64).to_le_bytes());
            for frame in pcm[8..].chunks_exact_mut(8) {
                frame[..2].copy_from_slice(&voice.to_le_bytes());
                frame[2..4].copy_from_slice(&voice.to_le_bytes());
            }
            let mut a = a.clone();
            a.outro = Some(Arc::new(crate::Outro::from_pcm(pcm).unwrap()));
            let mut rig = Rig::new(vec![a, b.clone()], 8.);
            rig.run(40.);
            let start = rig.started()[1].1;
            (0..28).map(|i| rig.level(start + 0.05 + f64::from(i) * 0.25)).collect::<Vec<_>>()
        };
        let (with, without) = (render(8192, &b), render(0, &b));
        // Half of the old song is voice. This is the share of it that is gone.
        let gone: Vec<f32> = with.iter().zip(&without).map(|(a, b)| 2. * (1. - a / b)).collect();
        assert!(gone[0] < 0.02 && gone[12..].iter().all(|g| (g - 1.).abs() < 0.01), "{gone:?}");
        assert!(gone.windows(2).all(|w| w[1] - w[0] < 0.2), "the voice is cut off: {gone:?}");
        assert!(without[16] > 0.1, "the accompaniment goes on");

        // Two rhythms that do not meet get no longer overlap than without stems.
        b.beats = None;
        let clash = render(8192, &b);
        assert!(clash[12..].iter().all(|x| *x == 0.), "{clash:?}");
    }

    #[test]
    fn a_long_exit_under_a_short_entry_keeps_the_power_constant() {
        let (short, long) = (48_000, 4 * 48_000);
        let (mut up, mut down) = (Fade::paired(short, long), Fade::paired(long, short));
        let mut before = 0.;
        for _ in 0..long {
            let (new, old) = (up.next(), down.next_down());
            assert!((new * new + old * old - 1.).abs() < 1e-3);
            assert!(new >= before - 1e-4, "the new song never gets quieter");
            before = new;
        }
        assert!(up.done() && down.done() && up.next() == 1.);
    }

    #[test]
    fn without_crossfade_tracks_are_gapless() {
        let dir = tempfile::tempdir().unwrap();
        let mut jingle = track(2, constant(dir.path(), "b.wav", 0.4, 2.0));
        jingle.crossfade = false;
        let list = vec![
            track(1, constant(dir.path(), "a.wav", 0.5, 3.0)),
            jingle,
            track(3, constant(dir.path(), "c.wav", 0.5, 3.0)),
        ];
        let mut rig = Rig::new(list, 2.0);
        rig.run(7.5);
        let t0 = rig.onset();
        let starts: Vec<f64> = rig.started().iter().map(|(_, t)| t - t0).collect();
        assert!((starts[1] - 3.0).abs() < 0.03 && (starts[2] - 5.0).abs() < 0.05, "{starts:?}");
        assert!((rig.level(t0 + 2.9) - 0.5).abs() < 0.01, "music is not faded before a jingle");
    }

    #[test]
    fn smart_preserves_the_last_hit_even_when_both_tracks_match() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = clicks(dir.path(), "old.wav", 120., 0.5, 30.1);
        let mut b = clicks(dir.path(), "new.wav", 120., 0.4, 30.1);
        assert!(beat_match(&a, &b, 4.).is_some());
        a.smart = Some(crate::SmartMix { dry_end: true, ..Default::default() });
        b.smart = Some(crate::SmartMix::default());
        let mut rig = Rig::new(vec![a, b], 4.);
        rig.run(32.);
        let start = rig.started()[1].1 - rig.onset();
        assert!((start - 30.08).abs() < 0.021, "started at {start}");
        assert!(rig.clicks().iter().any(|t| (t - rig.onset() - 29.75).abs() < 0.002));
    }

    #[test]
    fn smart_keeps_the_downbeat_after_a_fade_even_with_bass_swap_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = track(1, constant(dir.path(), "a.wav", 0.025, 10.));
        a.cue_out = Some(10.);
        a.mix_at = Some(6.);
        a.smart = Some(crate::SmartMix { fading_end: true, ..Default::default() });
        let mut b = track(2, constant(dir.path(), "b.wav", 0.6, 10.));
        b.smart = Some(crate::SmartMix { beat_start: true, ..Default::default() });
        let mut rig = Rig::new(vec![a, b], 4.);
        rig.mixer.mixing.bass_swap.store(true, Ordering::Relaxed);
        rig.run(8.);
        let start = rig.started()[1].1;
        assert!(rig.level(start + 0.01) > 0.59);
        assert!((rig.level(start + 0.4) - 0.6).abs() < 0.005);
    }

    #[test]
    fn smart_uses_the_mix_window_to_raise_a_sustained_entrance() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = track(1, constant(dir.path(), "a.wav", 0.2, 10.0));
        a.cue_out = Some(10.);
        a.mix_at = Some(6.);
        a.smart = Some(crate::SmartMix::default());
        let mut b = track(2, constant(dir.path(), "b.wav", 0.6, 10.0));
        b.smart = Some(crate::SmartMix::default());
        let mut rig = Rig::new(vec![a, b], 4.0);
        rig.run(11.);
        let start = rig.started()[1].1;
        assert!(rig.level(start + 0.1) < 0.25, "entry jumped to full volume");
        assert!((rig.level(start + 2.) - 0.566).abs() < 0.012);
        assert!((rig.level(start + 4.) - 0.6).abs() < 0.01);
    }

    #[test]
    fn cue_points_and_gain_are_respected() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = track(1, constant(dir.path(), "a.wav", 0.5, 20.0));
        (a.cue_in, a.cue_out, a.mix_at, a.gain_db) = (5.0, Some(15.0), Some(12.0), -6.0206);
        let b = track(2, constant(dir.path(), "b.wav", 0.1, 5.0));
        let mut rig = Rig::new(vec![a, b], 3.0);
        rig.run(9.0);
        let t0 = rig.onset();
        assert!((rig.level(t0 + 1.0) - 0.25).abs() < 0.005, "gain");
        assert!((rig.started()[1].1 - t0 - 7.0).abs() < 0.03, "mix point: {:?}", rig.started());
        assert!(rig.level(t0 + 7.1) > 0.34, "the new track enters at full level");
    }

    #[test]
    fn short_tracks_do_not_drown_in_their_crossfade() {
        let dir = tempfile::tempdir().unwrap();
        let list = (1..=4)
            .map(|i| track(i, constant(dir.path(), &format!("{i}.wav"), 0.3, 3.0)))
            .collect();
        let mut rig = Rig::new(list, 8.0);
        rig.run(6.0);
        let starts: Vec<f64> = rig.started().iter().map(|(_, t)| *t).collect();
        assert!(starts.windows(2).all(|w| w[1] - w[0] >= 1.4), "{starts:?}");
    }

    #[test]
    fn bad_files_are_skipped_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("broken.mp3");
        std::fs::write(&broken, b"nothing useful").unwrap();
        let list = vec![
            track(1, dir.path().join("missing.mp3")),
            track(2, broken),
            track(3, constant(dir.path(), "c.wav", 0.5, 2.0)),
        ];
        let mut rig = Rig::new(list, 2.0);
        rig.run(1.0);
        assert_eq!(rig.started()[0].0, 3);
        let failed: Vec<i64> = lock(&rig.log).failed.iter().map(|f| f.0).collect();
        assert_eq!(failed, [1, 2]);
    }

    #[test]
    fn skipping_fades_without_a_click() {
        let dir = tempfile::tempdir().unwrap();
        let list = (1..=3)
            .map(|i| track(i, constant(dir.path(), &format!("{i}.wav"), 0.3, 30.0)))
            .collect();
        let mut rig = Rig::new(list, 4.0);
        rig.run(2.0);
        rig.mixer.skip(false);
        rig.run(2.0);
        assert_eq!(rig.started().len(), 2);
        let step = rig.audio[9_600..].windows(4).map(|w| (w[2] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step < 0.01, "jumps by {step}");
        let ended = rig.events.iter().find_map(|(_, e)| match e {
            MixerEvent::Ended { track, reason, .. } => Some((track.id, *reason)),
            _ => None,
        });
        assert_eq!(ended, Some((1, EndReason::Skipped)));
    }

    #[test]
    fn requeue_returns_the_prepared_track() {
        let dir = tempfile::tempdir().unwrap();
        let list = vec![
            track(1, constant(dir.path(), "1.wav", 0.3, 4.0)),
            track(2, constant(dir.path(), "2.wav", 0.3, 30.0)),
            track(3, constant(dir.path(), "3.wav", 0.3, 30.0)),
        ];
        let mut rig = Rig::new(list, 1.0);
        rig.run(1.0);
        rig.mixer.skip(true);
        rig.run(1.0);
        assert_eq!(lock(&rig.log).dropped, [2]);
        assert_eq!(rig.started()[1].0, 3);
    }

    #[test]
    fn pausing_is_silent_until_resumed() {
        let dir = tempfile::tempdir().unwrap();
        let list = (1..=3)
            .map(|i| track(i, constant(dir.path(), &format!("{i}.wav"), 0.3, 30.0)))
            .collect();
        let mut rig = Rig::new(list, 2.0);
        rig.run(1.0);
        rig.mixer.pause(&mut Vec::new());
        rig.run(4.0);
        assert_eq!(rig.level(4.5), 0.0);
        assert!(matches!(rig.events.last(), Some((_, MixerEvent::Silence))));
        rig.mixer.resume();
        rig.run(1.0);
        assert!(rig.level(5.9) > 0.29);
    }

    /// A click on every beat. `level` tells songs apart.
    fn clicks(dir: &Path, name: &str, bpm: f64, level: f32, secs: f64) -> TrackRequest {
        let path = constant(dir, name, 0.0, secs as f32);
        let mut wav = std::fs::read(&path).unwrap();
        let mut beat = 0.25;
        while beat < secs - 0.01 {
            let at = 44 + (beat * 48_000.0f64).round() as usize * 4;
            wav[at..at + 48 * 4].fill(0);
            for sample in wav[at..at + 48 * 4].chunks_exact_mut(2) {
                sample.copy_from_slice(&((level * 32768.0) as i16).to_le_bytes());
            }
            beat += 60.0 / bpm;
        }
        std::fs::write(&path, wav).unwrap();
        TrackRequest {
            cue_out: Some(secs),
            mix_at: Some(secs - 0.3),
            beat_mode: crate::BeatMode::Conservative,
            beats: Some(Beats {
                profiles: Default::default(),
                phrases: vec![],
                grid: Grid::steady(bpm as f32, 0.25),
                bars: true,
                key: MusicalKey::parse("8A").unwrap(),
                energy: None,
                mix_at: None,
            }),
            ..track(0, path)
        }
    }

    impl Rig {
        /// Times when a click begins.
        fn clicks(&self) -> Vec<f64> {
            let left: Vec<f32> = self.audio.iter().step_by(2).copied().collect();
            let mut found: Vec<f64> = Vec::new();
            for (i, _) in left.windows(2).enumerate().filter(|(_, w)| w[1] - w[0] > 0.02) {
                let at = (i + 1) as f64 / 48_000.0;
                if found.last().is_none_or(|last| at - last > 0.0015) {
                    found.push(at);
                }
            }
            found
        }
    }

    #[test]
    fn missing_grids_count_under_the_incoming_mode_only_on_air() {
        let dir = tempfile::tempdir().unwrap();
        let a = track(1, constant(dir.path(), "a.wav", 0.3, 6.));
        let b = TrackRequest {
            beat_mode: crate::BeatMode::Dj,
            ..track(2, constant(dir.path(), "b.wav", 0.2, 6.))
        };
        let mut rig = Rig::new(vec![a, b], 2.);
        rig.run(2.);
        assert!(!rig.events.iter().any(|(_, e)| matches!(e, MixerEvent::Beat { .. })));
        rig.run(4.);
        let events: Vec<_> = rig
            .events
            .iter()
            .filter_map(|(_, e)| match e {
                MixerEvent::Beat { mode, outcome } => Some((*mode, *outcome)),
                _ => None,
            })
            .collect();
        assert_eq!(events, [(crate::BeatMode::Dj, crate::BeatOutcome::Grid)]);
    }

    #[test]
    fn smart_preserves_the_samples_of_an_existing_match() {
        let dir = tempfile::tempdir().unwrap();
        let a = clicks(dir.path(), "a.wav", 120., 0.5, 45.);
        let b = clicks(dir.path(), "b.wav", 124., 0.4, 50.);
        let render = |mode| {
            let mut tracks = vec![a.clone(), b.clone()];
            for t in &mut tracks {
                t.beat_mode = mode;
            }
            let mut rig = Rig::new(tracks, 8.);
            rig.run(74.);
            assert!(
                rig.events
                    .iter()
                    .any(|(_, e)| matches!(e, MixerEvent::Beat { mode: actual, outcome: crate::BeatOutcome::Aligned } if *actual == mode))
            );
            let from = secs_to_frames(rig.onset()) as usize * 2;
            rig.audio[from..from + 70 * 96000].to_vec()
        };
        let previous = render(crate::BeatMode::Conservative);
        let smart = render(crate::BeatMode::Smart);
        assert!(previous == smart);
    }

    #[test]
    fn late_exit_keeps_both_decks_at_normal_speed() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = clicks(dir.path(), "a.wav", 120., 0.5, 32.);
        let mut b = clicks(dir.path(), "b.wav", 132., 0.4, 65.);
        for t in [&mut a, &mut b] {
            t.beat_mode = crate::BeatMode::Smart;
        }
        let mut rig = Rig::new(vec![a, b], 8.);
        rig.run(34.);
        assert!(rig.events.iter().any(|(_, e)| matches!(
            e,
            MixerEvent::Beat { mode: crate::BeatMode::Smart, outcome: crate::BeatOutcome::Late }
        )));
        assert!(rig.mixer.current.as_ref().unwrap().deck.beat_match.is_none());
        assert!((rig.started()[1].1 - rig.onset() - 31.7).abs() < 0.03);
    }

    #[test]
    fn shared_tempo_aligns_the_rendered_clicks_in_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        for bpm in [132., 110.] {
            let mut a = clicks(dir.path(), "a.wav", 120., 0.5, 65.);
            let mut b = clicks(dir.path(), "b.wav", bpm, 0.4, 65.);
            for t in [&mut a, &mut b] {
                t.beat_mode = crate::BeatMode::Smart;
            }
            let m = beat_match(&a, &b, 8.).unwrap();
            let mut rig = Rig::new(vec![a, b], 8.);
            rig.run(94.);
            let onset = rig.onset();
            let mix = onset + m.ramp_start() + RAMP;
            assert!((rig.started()[1].1 - mix).abs() < 0.021);
            assert!(rig.events.iter().any(|(_, e)| matches!(
                e,
                MixerEvent::Beat {
                    mode: crate::BeatMode::Smart,
                    outcome: crate::BeatOutcome::SharedTempo
                }
            )));
            let clicks = rig.clicks();
            let period = 0.5 / m.outgoing;
            let first = mix + 0.25 / m.speed;
            let errors: Vec<_> = clicks
                .iter()
                .filter(|&&t| t > mix && t < mix + m.secs)
                .map(|t| {
                    let k = (t - first) / period;
                    (k - k.round()).abs() * period
                })
                .collect();
            assert!(errors.len() >= 14 && errors.iter().all(|&e| e < 0.010), "{bpm}: {errors:?}");
            let last: Vec<_> = clicks.iter().filter(|&&t| t > mix + 30.).collect();
            assert!(
                ((last[last.len() - 1] - last[0]) / (last.len() - 1) as f64 - 60. / bpm).abs()
                    < 0.0001
            );
        }
    }

    #[test]
    fn beats_meet_during_the_mix() {
        let dir = tempfile::tempdir().unwrap();
        for bpm in [116.0, 123.0, 126.5] {
            let mut a = clicks(dir.path(), "a.wav", 120.0, 0.5, 30.1);
            let mut b = clicks(dir.path(), "b.wav", bpm, 0.4, 60.0);
            (a.id, b.id) = (1, 2);
            let mut rig = Rig::new(vec![a, b], 8.0);
            rig.run(58.0);
            let t0 = rig.onset();
            let start = rig.started()[1].1 - t0;
            assert!((start - 21.8).abs() < 1.1, "{bpm}: {start}");
            // During the mix every click is on a beat of the first song.
            let mix = |t: &f64| (start + 0.3..start + 7.5).contains(&(t - t0));
            let clicks = rig.clicks();
            let errors: Vec<f64> = clicks
                .iter()
                .filter(|t| mix(t))
                .map(|t| ((t - t0 - 0.25) / 0.5 - ((t - t0 - 0.25) / 0.5).round()).abs() * 0.5)
                .collect();
            let worst = errors.iter().copied().fold(0.0, f64::max);
            println!("{bpm}: {:.1} ms at worst, {} clicks", worst * 1000.0, errors.len());
            assert!(errors.len() >= 14 && worst < 0.010, "{bpm}: {worst}");
            // Afterwards the second song has its own tempo again.
            let end: Vec<f64> = clicks.into_iter().filter(|t| t - t0 > start + 29.0).collect();
            let period = (end[end.len() - 1] - end[0]) / (end.len() - 1) as f64;
            assert!((period - 60.0 / bpm).abs() < 1e-4, "{bpm}: {period}");
            // The position is the one in the file, not the time since the start.
            let (_, position) = rig.mixer.current().unwrap();
            let last = end[end.len() - 1];
            let beat = (position - (rig.secs() - last) - 0.25) * bpm / 60.0;
            assert!((beat - beat.round()).abs() < 0.03, "{bpm}: {beat}");
        }
    }

    /// Drums and a bass that begin after `lead` seconds, as a file of 45 seconds.
    fn band(dir: &Path, name: &str, bpm: f64, lead: f64) -> TrackRequest {
        const TAU: f64 = std::f64::consts::TAU;
        let path = constant(dir, name, 0.0, 45.0);
        let mut wav = std::fs::read(&path).unwrap();
        let beat = 60.0 / bpm;
        let mut noise = 1u32;
        for (i, frame) in wav[44..].chunks_exact_mut(4).enumerate() {
            let t = i as f64 / 48_000.0 - lead;
            if t < 0.0 {
                continue;
            }
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = noise as f64 / u32::MAX as f64 - 0.5;
            let (number, since) = ((t / beat) as usize % 4, t % beat);
            let half = t % (beat / 2.0);
            let kick = if number.is_multiple_of(2) {
                (TAU * (50.0 * since + 4.0 * (1.0 - (-since * 40.0).exp()))).sin()
                    * (-since * 14.0).exp()
            } else {
                hiss * 1.2 * (-since * 20.0).exp()
            };
            let root = [55.0, 55.0, 43.65, 49.0][(t / beat / 4.0) as usize % 4];
            let bass = (TAU * root * 2.0 * t).sin() * (-half * 5.0).exp() * 0.3;
            let x = kick * 0.6 + bass + hiss * 0.3 * (-half * 90.0).exp();
            let sample = ((x * 20_000.0) as i16).to_le_bytes();
            frame.copy_from_slice(&[sample[0], sample[1], sample[0], sample[1]]);
        }
        std::fs::write(&path, wav).unwrap();
        let found = rustycast_media::analyze(&path, || false).unwrap();
        assert!((found.rhythm.bpm.unwrap() / bpm - 1.0).abs() < 0.01, "{:?}", found.rhythm.bpm);
        TrackRequest {
            cue_in: found.cue_in,
            cue_out: Some(found.cue_out),
            mix_at: Some(found.mix_at),
            beat_mode: crate::BeatMode::Conservative,
            beats: Some(Beats {
                profiles: Default::default(),
                phrases: vec![],
                grid: found.rhythm.grid,
                bars: found.rhythm.bar_confidence > 0.0,
                key: MusicalKey::parse("8A").unwrap(),
                energy: None,
                mix_at: None,
            }),
            ..track(0, path)
        }
    }

    #[test]
    fn detected_beats_are_exact_enough() {
        let dir = tempfile::tempdir().unwrap();
        for (old, new) in [(120.0, 124.0), (98.0, 95.0), (128.0, 127.0)] {
            let a = band(dir.path(), "a.wav", old, 0.7);
            let b = band(dir.path(), "b.wav", new, 0.31);
            let m = beat_match(&a, &b, 8.0).expect("they fit");
            // Kicks of both songs, on the clock of the first.
            let first = m.start + (0.31 - b.cue_in) / m.speed;
            let error = |k: usize| {
                let beat = (first + k as f64 * 60.0 / new / m.speed - 0.7) * old / 60.0;
                (beat - beat.round()) * 60_000.0 / old
            };
            println!("{old} and {new}: {:.1} ms, {:.1} ms at the end", error(0), error(12));
            assert!(error(0).abs() < 10.0 && error(12).abs() < 10.0);
        }
    }

    #[test]
    fn without_the_option_nothing_is_matched() {
        let dir = tempfile::tempdir().unwrap();
        let a = clicks(dir.path(), "a.wav", 120.0, 0.5, 14.0);
        let b = clicks(dir.path(), "b.wav", 123.0, 0.4, 20.0);
        let mut rig = Rig::new(vec![a, b], 8.0);
        rig.mixer.mixing.beats.store(false, Ordering::Relaxed);
        rig.run(20.0);
        let t0 = rig.onset();
        assert!((rig.started()[1].1 - t0 - 13.7).abs() < 0.03, "{:?}", rig.started());
        assert!(rig.mixer.current.as_ref().unwrap().deck.beat_match.is_none());
    }

    #[test]
    fn a_song_that_comes_too_late_is_mixed_as_usual() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = clicks(dir.path(), "a.wav", 120.0, 0.5, 30.0);
        let (b, c) = (
            clicks(dir.path(), "b.wav", 122.0, 0.4, 30.0),
            clicks(dir.path(), "c.wav", 122.0, 0.4, 30.0),
        );
        a.id = 1;
        let mut rig = Rig::new(vec![a, b, c], 8.0);
        rig.run(21.0);
        let position = rig.mixer.current().unwrap().1;
        let next = rig.mixer.next.as_ref().unwrap().beat_match.unwrap();
        assert!(next.start > position && next.start < position + 2.0, "{next:?} {position}");
        // Somebody changes the program just before, and the new choice misses its beat.
        rig.mixer.next.as_mut().unwrap().beat_match = Some(BeatMatch { start: 1.0, ..next });
        rig.run(12.0);
        assert!((rig.started()[1].1 - rig.onset() - 29.7).abs() < 0.03, "{:?}", rig.started());
    }

    #[test]
    fn skipping_does_not_wait_for_a_beat() {
        let dir = tempfile::tempdir().unwrap();
        let a = clicks(dir.path(), "a.wav", 120.0, 0.5, 30.0);
        let b = clicks(dir.path(), "b.wav", 122.0, 0.4, 30.0);
        let mut rig = Rig::new(vec![a, b], 8.0);
        rig.run(18.0);
        rig.mixer.skip(false);
        rig.run(0.5);
        assert_eq!(rig.started().len(), 2);
    }

    #[test]
    fn nothing_to_play_is_silence() {
        let mut rig = Rig::new(vec![], 2.0);
        rig.run(0.2);
        assert!(rig.audio.iter().all(|x| *x == 0.0));
        assert!(matches!(rig.events[..], [(_, MixerEvent::Silence)]));
    }
}
