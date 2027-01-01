//! Renders an upcoming transition off the air, faster than real time.
//!
//! Nothing is imitated here. The two songs go through a [`Mixer`] of their own, which plans beats,
//! fades, bass and stems as it does on air, and then through the [`Master`] of a station. What a
//! station does with a transition can therefore only change in one place.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustycast_dsp::{Chain, DspSettings};

use crate::master::{Master, Wanted};
use crate::mixer::{LOOKAHEAD_SECS, Mixer, Mixing};
use crate::station::crossfade_frames;
use crate::{
    BLOCK_FRAMES, BLOCK_SAMPLES, BeatMatch, MixerEvent, Snapshot, TrackRequest, TrackSource,
    frames_to_secs, lock, secs_to_frames,
};

/// What is heard before the transition, and after the last fade.
const LEAD_SECS: f64 = 3.0;
const TAIL_SECS: f64 = 4.0;
/// Time for the filters, the compressors and the limiter to forget that they began with silence.
const SETTLE_SECS: f64 = 20.0;
/// Enough for the slowest automatic gain that the settings allow.
const MAX_SETTLE_SECS: f64 = 250.0;
const OLD: i64 = 1;
const NEW: i64 = 2;

/// Everything that decides how one song follows another.
#[derive(Clone)]
pub struct Audition {
    pub old: TrackRequest,
    pub new: TrackRequest,
    /// Where in the file of the old song the transition is expected.
    pub at: f64,
    /// The expected match, which the mixer works out again.
    pub matched: Option<BeatMatch>,
    pub crossfade_secs: f64,
    pub beat_match: bool,
    pub bass_swap: bool,
    /// The sound while the old song plays.
    pub before: DspSettings,
    /// The sound that the station moves to when the new song begins, and how long that takes.
    pub after: DspSettings,
    pub sound_fade_secs: f32,
    pub volume: f32,
    /// If the old song is on air, the processors go on from their real state.
    pub live: Option<Snapshot>,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum AuditionError {
    #[error("nobody waits for the preview any more")]
    Canceled,
    #[error("the preview took too long")]
    Timeout,
    #[error("{0}")]
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Clip {
    /// Four samples per frame at 48 kHz: left and right as they reach the encoders, then left and
    /// right of the same moment before processing. Both have the volume of the station.
    pub samples: Vec<f32>,
    /// Whether separated stems of the old song were really used.
    pub stem_vocal: bool,
    pub stem_bass: bool,
    /// The processors went on from the exact position and state on air.
    pub live: bool,
}

impl Clip {
    pub const CHANNELS: usize = 4;
}

/// How long the automatic gain needs for the longest way it can go, and then some.
fn settle_secs(dsp: &DspSettings) -> f64 {
    let agc = &dsp.agc;
    let gain = if agc.enabled && !dsp.bypass {
        // It turns down twice as fast as up.
        agc.max_boost_db.max(agc.max_cut_db / 2.0) / agc.speed_db_per_sec
    } else {
        0.0
    };
    (f64::from(gain) + 10.0).clamp(SETTLE_SECS, MAX_SETTLE_SECS)
}

#[derive(Default)]
struct Progress {
    exhausted: AtomicBool,
    failure: Mutex<Option<String>>,
}

/// Gives the two songs to the mixer, and nothing else.
struct Pair(VecDeque<TrackRequest>, Arc<Progress>);

impl TrackSource for Pair {
    fn next_track(&mut self) -> Option<TrackRequest> {
        let next = self.0.pop_front();
        self.1.exhausted.store(next.is_none(), Ordering::Release);
        next
    }

    fn track_failed(&mut self, _: &TrackRequest, reason: &str) {
        self.0.clear();
        lock(&self.1.failure).get_or_insert_with(|| reason.into());
    }
}

/// The latest part of a stream.
struct Recording {
    samples: VecDeque<f32>,
    limit: usize,
}

impl Recording {
    fn add(&mut self, block: &[f32]) {
        self.samples.extend(block);
        let extra = self.samples.len().saturating_sub(self.limit);
        self.samples.drain(..extra);
    }
}

impl Audition {
    /// Where the old song has to begin at the latest, so that the mixer can still prepare the
    /// transition as it does on air.
    fn latest_start(&self) -> f64 {
        match self.matched {
            // The decoder of the old song changes its speed, and it is ahead of the mixer.
            Some(m) if m.outgoing != 1.0 => {
                m.ramp_start() - self.crossfade_secs - LOOKAHEAD_SECS - LEAD_SECS
            }
            _ => self.at - LEAD_SECS,
        }
    }

    /// Blocks until the clip is ready. It starts threads that only read the two files. `canceled`
    /// is asked all the time.
    pub fn render(
        mut self,
        time_limit: Duration,
        canceled: impl Fn() -> bool,
    ) -> Result<Clip, AuditionError> {
        let failed = |reason: &str| AuditionError::Failed(reason.into());
        let deadline = Instant::now() + time_limit;
        if !self.at.is_finite() || self.at < self.old.cue_in {
            return Err(failed("the transition is before the start of the song"));
        }
        let latest = self.latest_start();
        let settle = settle_secs(&self.before);
        let earliest = latest.min(self.at - settle);
        // From further away the state has settled by then anyway, and rendering would take longer.
        let live = self
            .live
            .as_ref()
            .filter(|l| l.steady && (latest - settle..=latest).contains(&l.position))
            .map(|l| l.position);
        // Whole blocks: on air, changes happen between two of them.
        let block = frames_to_secs(BLOCK_FRAMES as u64);
        let blocks = ((earliest - self.old.cue_in) / block).floor().max(0.0);
        self.old.cue_in = live.unwrap_or(self.old.cue_in + blocks * block);
        (self.old.id, self.new.id) = (OLD, NEW);

        let mut wanted: Wanted = (self.before, Some(0.0));
        let mut master = match self.live.take() {
            // Even from another position of the song, its state is a better guess than silence.
            Some(l) => (*l.master).clone(),
            None => Master::new(self.before, self.volume),
        };
        let progress = Arc::new(Progress::default());
        let source = Pair([self.old, self.new].into(), progress.clone());
        let mixing = Mixing {
            crossfade: AtomicU64::new(crossfade_frames(self.crossfade_secs)),
            beats: AtomicBool::new(self.beat_match),
            bass_swap: AtomicBool::new(self.bass_swap),
            jump: true,
        };
        let mut mixer =
            Mixer::new(Arc::new(Mutex::new(Box::new(source))), Arc::new(mixing)).offline();

        // The limiter delays what is heard. The unprocessed mix waits for it, so that both can be
        // switched at any time.
        let delay = Chain::DELAY_FRAMES * 2;
        let lead = secs_to_frames(LEAD_SECS) as usize * 2;
        let mut mix = Recording { samples: VecDeque::new(), limit: lead };
        let mut air = Recording { samples: VecDeque::new(), limit: lead };
        let mut block = vec![0.0; BLOCK_SAMPLES];
        let mut events = Vec::new();
        let mut playing = false;
        // Samples of the clip, once the transition has begun.
        let mut length = None;
        let mut stems = (false, false);
        while length.is_none_or(|n| air.samples.len() < n + delay) {
            loop {
                if canceled() {
                    return Err(AuditionError::Canceled);
                }
                if let Some(reason) = lock(&progress.failure).take() {
                    return Err(AuditionError::Failed(reason));
                }
                if mixer.settled(progress.exhausted.load(Ordering::Acquire)) {
                    break;
                }
                if Instant::now() > deadline {
                    return Err(AuditionError::Timeout);
                }
                thread::sleep(Duration::from_micros(500));
            }
            if Instant::now() > deadline {
                return Err(AuditionError::Timeout);
            }

            master.adopt(&mut wanted);
            mixer.render(&mut block, &mut events, master.chain.settings());
            for event in events.drain(..) {
                match event {
                    MixerEvent::Started { track } if track.id == OLD => playing = true,
                    MixerEvent::Started { .. } => {
                        if !playing {
                            return Err(failed("the song before cannot be played"));
                        }
                        // As on air, the server answers with the sound of the playlist.
                        wanted = (self.after, Some(self.sound_fade_secs));
                        let (frames, parts) = mixer.handover();
                        stems = parts;
                        let tail = (frames + secs_to_frames(TAIL_SECS)) as usize * 2;
                        length = Some(mix.samples.len() + tail);
                        (mix.limit, air.limit) = (usize::MAX, usize::MAX);
                    }
                    _ => {}
                }
            }
            if !playing {
                continue;
            }
            mix.add(&block);
            if mixer.is_silent() {
                // The new song is shorter than the clip.
                length = length.map(|n| n.min(mix.samples.len()));
            }
            master.process(&mut block, self.volume);
            air.add(&block);
        }
        drop(mixer);

        let length = length.unwrap_or_default().min(mix.samples.len());
        let mix = mix.samples.make_contiguous();
        let air = &air.samples.make_contiguous()[delay..];
        let mut samples = Vec::with_capacity(length * 2);
        for (air, mix) in air.chunks_exact(2).zip(mix[..length].chunks_exact(2)) {
            let mix = [mix[0] * self.volume, mix[1] * self.volume];
            samples.extend([air[0], air[1], mix[0], mix[1]]);
        }
        Ok(Clip { samples, stem_vocal: stems.0, stem_bass: stems.1, live: live.is_some() })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rustycast_dsp::{Preset, gain_to_db};
    use rustycast_media::{Anchor, Grid, MusicalKey};

    use super::*;
    use crate::{BeatMode, Beats, Outro, SmartMix, beat_match};

    const LIMIT: Duration = Duration::from_secs(60);

    /// Stereo with a beat, a bass and something that changes all the time.
    fn song(dir: &Path, id: i64, bpm: f64, level: f64, secs: f64) -> TrackRequest {
        let path = dir.join(format!("{id}-{bpm}-{level}-{secs}.wav"));
        let frames = (secs * 48_000.0) as u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + frames * 4).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(192_000u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend((frames * 4).to_le_bytes());
        for i in 0..frames {
            let t = f64::from(i) / 48_000.0;
            let beat = t * bpm / 60.0;
            let hit = (-(beat.fract()) * 12.0).exp() * (t * 1_500.0).sin();
            let swell = 0.6 + 0.4 * (t * 0.9).sin();
            let pitch = 330.0 + 40.0 * (beat / 4.0).floor() % 200.0;
            let tone = (t * pitch * std::f64::consts::TAU).sin() * swell;
            let bass = (t * 65.0 * std::f64::consts::TAU).sin();
            for side in [0.25, 0.4] {
                let x = 0.4 * hit + side * tone + 0.3 * bass;
                let sample = ((x * level).clamp(-1.0, 1.0) * 32_767.0) as i16;
                wav.extend(sample.to_le_bytes());
            }
        }
        std::fs::write(&path, wav).unwrap();
        TrackRequest { id, path, crossfade: true, cue_out: Some(secs), ..Default::default() }
    }

    fn audition(old: &TrackRequest, new: &TrackRequest, at: f64, fade: f64) -> Audition {
        Audition {
            old: old.clone(),
            new: new.clone(),
            at,
            matched: None,
            crossfade_secs: fade,
            beat_match: false,
            bass_swap: false,
            before: DspSettings::default(),
            after: DspSettings::default(),
            sound_fade_secs: fade as f32,
            volume: 1.0,
            live: None,
        }
    }

    /// What a station does, from the first sample of the old song on.
    struct OnAir {
        air: Vec<f32>,
        mix: Vec<f32>,
        snapshot: Option<Snapshot>,
    }

    fn on_air(a: &Audition, copy_at: f64, secs: f64) -> OnAir {
        let progress = Arc::new(Progress::default());
        let mut tracks = [a.old.clone(), a.new.clone()];
        (tracks[0].id, tracks[1].id) = (OLD, NEW);
        let source = Pair(tracks.into(), progress.clone());
        let mixing = Mixing {
            crossfade: AtomicU64::new(crossfade_frames(a.crossfade_secs)),
            beats: AtomicBool::new(a.beat_match),
            bass_swap: AtomicBool::new(a.bass_swap),
            jump: false,
        };
        let mut mixer = Mixer::new(Arc::new(Mutex::new(Box::new(source))), Arc::new(mixing));
        let mut master = Master::new(a.before, a.volume);
        let mut wanted = (a.before, None);
        let mut result = OnAir { air: vec![], mix: vec![], snapshot: None };
        let mut block = vec![0.0; BLOCK_SAMPLES];
        let mut events = Vec::new();
        let mut playing = false;
        while result.air.len() < secs_to_frames(secs) as usize * 2 {
            while !mixer.settled(progress.exhausted.load(Ordering::Acquire)) {
                thread::sleep(Duration::from_micros(200));
            }
            master.adopt(&mut wanted);
            mixer.render(&mut block, &mut events, master.chain.settings());
            for event in events.drain(..) {
                if let MixerEvent::Started { track } = event {
                    playing = true;
                    if track.id == NEW {
                        wanted = (a.after, Some(a.sound_fade_secs));
                    }
                }
            }
            if !playing {
                continue;
            }
            result.mix.extend(block.iter().map(|x| x * a.volume));
            master.process(&mut block, a.volume);
            result.air.extend(&block);
            if let Some((track, position, steady)) = mixer.on_air()
                && result.snapshot.is_none()
                && track == OLD
                && position >= copy_at
            {
                let master = Arc::new(master.copy_state());
                result.snapshot = Some(Snapshot { master, track, position, steady });
            }
        }
        result
    }

    fn channels(clip: &Clip, first: usize) -> Vec<f32> {
        clip.samples.chunks_exact(4).flat_map(|f| [f[first], f[first + 1]]).collect()
    }

    /// Largest difference from what was on air, and where the clip begins there.
    fn difference(clip: &[f32], air: &[f32], start: usize) -> f32 {
        let air = &air[start..start + clip.len()];
        clip.iter().zip(air).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }

    fn rms_db(x: &[f32]) -> f32 {
        gain_to_db((x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt())
    }

    /// Renders from the state on air, and compares every sample.
    fn identical(mut a: Audition, copy_at: f64, secs: f64) -> Clip {
        let real = on_air(&a, copy_at, secs);
        a.live = real.snapshot;
        let clip = a.render(LIMIT, || false).unwrap();
        assert!(clip.live);
        let (air, mix) = (channels(&clip, 0), channels(&clip, 2));
        // The clip begins at a block, which is the only thing not known here.
        let start = (0..real.mix.len() - mix.len())
            .step_by(BLOCK_SAMPLES)
            .find(|&s| real.mix[s..s + 64] == mix[..64] && difference(&mix, &real.mix, s) < 1e-6)
            .expect("the same mix");
        let delay = Chain::DELAY_FRAMES * 2;
        let difference = difference(&air, &real.air, start + delay);
        assert!(difference < 1e-6, "{difference}");
        assert!(air.iter().zip(&mix).any(|(a, b)| (a - b).abs() > 0.01), "nothing was processed");
        clip
    }

    fn voice(tail: Option<f64>, lead: Option<f64>) -> Option<SmartMix> {
        Some(SmartMix { vocal_tail: tail, vocal_in: lead, ..Default::default() })
    }

    #[test]
    fn every_kind_of_transition_is_the_one_on_air_after_all_processing() {
        let dir = tempfile::tempdir().unwrap();
        let mut old = song(dir.path(), 1, 120.0, 0.7, 24.0);
        let new = song(dir.path(), 2, 97.0, 0.5, 14.0);
        old.gain_db = 2.0;
        old.normalization_db = -3.0;
        let mut plain = audition(&old, &new, 20.0, 4.0);
        plain.before = DspSettings::preset(Preset::Bar);
        plain.after = plain.before;
        plain.volume = 0.8;

        // An ordinary crossfade that ends with the file, without any analysis.
        let clip = identical(plain.clone(), 9.0, 36.0);
        assert_eq!(clip.samples.len(), 11 * 48_000 * 4);
        assert!(!clip.stem_vocal && !clip.stem_bass);

        // A quick start at a mix point, with the bass handed over by filters.
        let mut quick = plain.clone();
        quick.old.mix_at = Some(18.3);
        quick.at = 18.3;
        quick.bass_swap = true;
        identical(quick.clone(), 9.0, 34.0);

        // A smart mix that leaves room for the next voice.
        let mut smart = quick.clone();
        smart.old.smart = voice(Some(0.0), None);
        smart.new.smart = voice(None, Some(1.0));
        identical(smart.clone(), 9.0, 34.0);

        // The same with separated vocals and bass.
        let mut pcm = vec![0; Outro::BYTES];
        pcm[..8].copy_from_slice(&(6 * 48_000u64).to_le_bytes());
        for (i, x) in pcm[8..].chunks_exact_mut(2).enumerate() {
            x.copy_from_slice(&((i % 4_000) as i16 * 2).to_le_bytes());
        }
        smart.old.outro = Some(Arc::new(Outro::from_pcm(pcm).unwrap()));
        let clip = identical(smart.clone(), 9.0, 34.0);
        assert!(!clip.stem_vocal && clip.stem_bass, "the beats do not match");
        let mut vocal = smart;
        vocal.old = with_beats(vocal.old, 120.0, 23.0);
        vocal.new = with_beats(song(dir.path(), 3, 120.0, 0.5, 14.0), 120.0, 13.0);
        vocal.new.smart = voice(None, Some(2.0));
        let m = beat_match(&vocal.old, &vocal.new, 4.0).unwrap();
        (vocal.matched, vocal.beat_match, vocal.at) = (Some(m), true, m.start);
        let clip = identical(vocal, 9.0, 34.0);
        assert!(clip.stem_vocal && clip.stem_bass);

        // An ending that is heard to its last beat.
        let mut clean = quick;
        clean.old.smart = Some(SmartMix { dry_end: true, ..Default::default() });
        clean.at = 23.98;
        identical(clean, 9.0, 36.0);
    }

    fn with_beats(mut track: TrackRequest, bpm: f32, mix_at: f64) -> TrackRequest {
        track.mix_at = Some(mix_at);
        track.beat_mode = BeatMode::Smart;
        track.beats = Some(Beats {
            profiles: Default::default(),
            phrases: vec![],
            grid: Grid::new(vec![Anchor { time: 0.0, bpm }]),
            bars: false,
            key: MusicalKey::parse("8A").unwrap(),
            energy: None,
            mix_at: None,
        });
        track
    }

    #[test]
    fn matched_beats_and_shared_tempo_sound_as_on_air() {
        let dir = tempfile::tempdir().unwrap();
        for (bpm, shared) in [(122.0, false), (132.0, true)] {
            let old = with_beats(song(dir.path(), 1, 120.0, 0.6, 65.0), 120.0, 64.0);
            let new = with_beats(song(dir.path(), 2, bpm, 0.6, 50.0), bpm as f32, 49.0);
            let m = beat_match(&old, &new, 6.0).unwrap();
            assert_eq!(m.outgoing != 1.0, shared);
            let mut a = audition(&old, &new, m.start, 6.0);
            a.matched = Some(m);
            a.beat_match = true;
            a.bass_swap = true;
            let copy_at = a.latest_start() - 10.0;
            let clip = identical(a, copy_at, 76.0);
            let secs = clip.samples.len() as f64 / 4.0 / 48_000.0;
            assert!((secs - 7.0 - m.secs).abs() < 0.05, "{secs}");
        }
    }

    #[test]
    fn a_playlist_with_its_own_sound_takes_over_as_on_air() {
        let dir = tempfile::tempdir().unwrap();
        let old = song(dir.path(), 1, 120.0, 0.7, 24.0);
        let new = song(dir.path(), 2, 100.0, 0.7, 14.0);
        let mut a = audition(&old, &new, 21.0, 3.0);
        a.before = DspSettings::preset(Preset::Bar);
        a.after = DspSettings::preset(Preset::Spa);
        let clip = channels(&identical(a.clone(), 9.0, 34.0), 0);
        a.after = a.before;
        let same = channels(&a.render(LIMIT, || false).unwrap(), 0);
        // Before the transition nothing has changed, at the end everything has.
        assert!(difference(&clip[..2 * 96_000], &same, 0) < 0.03);
        let end = clip.len() - 96_000;
        assert!(rms_db(&same[end..]) - rms_db(&clip[end..]) > 3.0);
    }

    #[test]
    fn without_the_state_on_air_the_processors_settle_first() {
        let dir = tempfile::tempdir().unwrap();
        // Loud, so that the automatic gain has a long way to go.
        let old = song(dir.path(), 1, 120.0, 0.95, 60.0);
        let new = song(dir.path(), 2, 100.0, 0.95, 14.0);
        let mut a = audition(&old, &new, 56.0, 4.0);
        a.before.agc.target_lufs = -24.0;
        a.after = a.before;
        let real = on_air(&a, 50.0, 66.0);
        let clip = a.clone().render(LIMIT, || false).unwrap();
        assert!(!clip.live);
        let again = a.clone().render(LIMIT, || false).unwrap();
        assert!(clip.samples == again.samples, "the same question has the same answer");
        let start = 53 * 96_000 + Chain::DELAY_FRAMES * 2;
        let air = channels(&clip, 0);
        let settled = difference(&air, &real.air, start);
        assert!(settled < 0.01, "{settled}");
        // Without any time to settle, it would be far off.
        let mut cold = a;
        cold.old.cue_in = 53.0;
        let cold = channels(&cold.render(LIMIT, || false).unwrap(), 0);
        assert!(difference(&cold, &real.air, start) > 10.0 * settled.max(0.01));
    }

    #[test]
    fn even_the_slowest_automatic_gain_settles() {
        let mut dsp = DspSettings::default();
        dsp.agc.enabled = true;
        (dsp.agc.max_boost_db, dsp.agc.max_cut_db, dsp.agc.speed_db_per_sec) = (24.0, 24.0, 0.1);
        dsp.validate().unwrap();
        assert_eq!(settle_secs(&dsp), 250.0);

        let dir = tempfile::tempdir().unwrap();
        let old = song(dir.path(), 1, 120.0, 0.9, 260.0);
        let new = song(dir.path(), 2, 100.0, 0.9, 14.0);
        let mut a = audition(&old, &new, 256.0, 4.0);
        // 14 dB down takes 140 seconds.
        dsp.agc.target_lufs = -24.0;
        (a.before, a.after) = (dsp, dsp);
        let real = on_air(&a, 250.0, 266.0);
        let clip = a.render(LIMIT, || false).unwrap();
        let air = channels(&clip, 0);
        let settled = difference(&air, &real.air, 253 * 96_000 + Chain::DELAY_FRAMES * 2);
        assert!(settled < 0.01, "{settled}");
    }

    #[test]
    fn a_late_transition_of_a_long_recording_sounds_as_on_air() {
        let dir = tempfile::tempdir().unwrap();
        let old = song(dir.path(), 1, 120.0, 0.6, 420.0);
        let new = song(dir.path(), 2, 100.0, 0.6, 14.0);
        // Far enough in that the decoder jumps.
        let clip = identical(audition(&old, &new, 416.0, 4.0), 405.0, 430.0);
        assert_eq!(clip.samples.len(), 11 * 48_000 * 4);
    }

    #[test]
    fn gains_equalizer_compressor_and_limiter_are_all_heard() {
        let dir = tempfile::tempdir().unwrap();
        let mut old = song(dir.path(), 1, 120.0, 0.9, 30.0);
        let new = song(dir.path(), 2, 100.0, 0.9, 14.0);
        (old.gain_db, old.normalization_db) = (3.0, -9.0);
        let sound = DspSettings::preset(Preset::Hifi);
        let level = |change: &dyn Fn(&mut DspSettings)| {
            let mut a = audition(&old, &new, 26.0, 4.0);
            a.before = sound;
            change(&mut a.before);
            a.after = a.before;
            let clip = a.render(LIMIT, || false).unwrap();
            // One second before the transition.
            let part = |first| channels(&clip, first)[96_000..2 * 96_000].to_vec();
            (part(0), part(2))
        };
        let (air, mix) = level(&|_| {});
        // Everything is off: bit by bit what the mixer made.
        assert!(air == mix);
        let plain = rms_db(&mix);
        let change = |f: &dyn Fn(&mut DspSettings)| {
            let (air, mix) = level(f);
            (rms_db(&mix) - plain, rms_db(&air) - rms_db(&mix), air)
        };
        // The gains of the songs belong to the mix, and are not applied twice.
        let (mix, air, _) = change(&|s| s.manual_gain = true);
        assert!((mix - 3.0).abs() < 0.05 && air.abs() < 0.01);
        let (mix, air, _) = change(&|s| s.normalize_tracks = true);
        assert!((mix + 9.0).abs() < 0.05 && air.abs() < 0.01);
        let (mix, air, _) = change(&|s| {
            s.eq.enabled = true;
            s.eq.bands.iter_mut().for_each(|b| b.gain_db = -6.0);
        });
        assert!(mix.abs() < 0.01 && air < -3.0, "{air}");
        let (_, air, _) = change(&|s| {
            s.multiband.enabled = true;
            s.multiband.bands.iter_mut().for_each(|b| b.ratio = 8.0);
        });
        assert!(air < -3.0, "{air}");
        let (_, air, _) = change(&|s| {
            s.agc.enabled = true;
            s.agc.target_lufs = -25.0;
        });
        assert!(air < -5.0, "{air}");
        let (_, _, limited) = change(&|s| {
            s.limiter.enabled = true;
            s.limiter.ceiling_dbtp = -12.0;
        });
        let peak = limited.iter().fold(0.0f32, |max, x| max.max(x.abs()));
        assert!((0.2..0.2512).contains(&peak), "{peak}");
        // The bypass of the station is respected, too.
        let (air, mix) = level(&|s| {
            s.eq.enabled = true;
            s.eq.bands.iter_mut().for_each(|b| b.gain_db = -6.0);
            s.bypass = true;
        });
        assert!(air == mix);
    }

    #[test]
    fn it_gives_up_when_canceled_late_or_broken() {
        let dir = tempfile::tempdir().unwrap();
        let old = song(dir.path(), 1, 120.0, 0.5, 30.0);
        let new = song(dir.path(), 2, 120.0, 0.5, 2.0);
        let a = audition(&old, &new, 26.0, 4.0);
        let asked = AtomicU64::new(0);
        let canceled = || asked.fetch_add(1, Ordering::Relaxed) > 20;
        assert_eq!(a.clone().render(LIMIT, canceled).unwrap_err(), AuditionError::Canceled);
        let late = a.clone().render(Duration::ZERO, || false);
        assert_eq!(late.unwrap_err(), AuditionError::Timeout);
        for broken in [OLD, NEW] {
            let mut a = a.clone();
            let track = if broken == OLD { &mut a.old } else { &mut a.new };
            track.path = dir.path().join("missing.wav");
            assert!(matches!(a.render(LIMIT, || false), Err(AuditionError::Failed(_))));
        }
        // A new song that is over early only makes the clip shorter.
        let secs = a.render(LIMIT, || false).unwrap().samples.len() / 4 / 48_000;
        assert!((5..11).contains(&secs), "{secs}");
    }
    #[test]
    #[ignore = "a measurement"]
    fn speed() {
        let dir = tempfile::tempdir().unwrap();
        let old = with_beats(song(dir.path(), 1, 120.0, 0.6, 300.0), 120.0, 299.0);
        let new = with_beats(song(dir.path(), 2, 132.0, 0.6, 60.0), 132.0, 59.0);
        let m = beat_match(&old, &new, 12.0).unwrap();
        for matched in [None, Some(m)] {
            let mut a = audition(&old, &new, matched.map_or(287.0, |m| m.start), 12.0);
            a.beat_match = matched.is_some();
            a.matched = matched;
            (a.before, a.after) =
                (DspSettings::preset(Preset::Bar), DspSettings::preset(Preset::Spa));
            let begin = Instant::now();
            let clip = a.render(LIMIT, || false).unwrap();
            let secs = clip.samples.len() as f64 / 192_000.0;
            println!("{secs:.1} s of preview in {:?}", begin.elapsed());
        }
    }
}
