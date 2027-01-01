//! Plays a song a little faster or slower without changing its pitch.
//!
//! The method is WSOLA: short overlapping pieces are taken from the song at the wanted speed, each
//! one moved slightly to where it continues the piece before best. For the small changes that beat
//! matching needs, most pieces are exact continuations, so most of the song is copied as it is.

use std::collections::VecDeque;
use std::f64::consts::PI;

use rustycast_dsp::SAMPLE_RATE_HZ;

const RATE: f64 = SAMPLE_RATE_HZ as f64;
/// Frames between two pieces. Each one is twice as long, about 43 ms.
const HOP: usize = 1024;
/// How far a piece may move, 7.5 ms. Together with the change of speed inside of a piece, no beat is
/// more than 10 ms away from its place.
const REACH: isize = 360;
/// The first search looks at every fourth position and sample.
const COARSE: usize = 4;

/// A speed at the beginning of a song that gradually becomes normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glide {
    /// 1.02 is two percent faster.
    pub speed: f64,
    /// Seconds at this speed.
    pub hold: f64,
    /// Seconds from there to the normal speed.
    pub back: f64,
}

impl Glide {
    /// Seconds of the song that are over after `secs` of listening.
    pub fn source(&self, secs: f64) -> f64 {
        let change = self.speed - 1.0;
        let gliding = (secs - self.hold).clamp(0.0, self.back);
        // The area below a line that falls to zero.
        let glided =
            if self.back > 0.0 { gliding - gliding * gliding / (2.0 * self.back) } else { 0.0 };
        secs + change * (secs.min(self.hold) + glided)
    }

    /// Seconds of listening until the speed is normal.
    pub fn secs(&self) -> f64 {
        self.hold + self.back
    }
}

/// Source time during a linear ramp from normal playback, then a steady exit.
pub(crate) fn exit_source(t: f64, speed: f64) -> f64 {
    let ramp = t.clamp(0., crate::beats::RAMP);
    t + (speed - 1.) * (ramp * ramp / (2. * crate::beats::RAMP) + (t - ramp).max(0.))
}

pub(crate) struct Stretch {
    exit: bool,
    glide: Glide,
    /// Rising half of the window. Together with the falling half it is always 1.
    rise: Vec<f32>,
    /// Interleaved stereo that is still needed, and the frame it begins with.
    input: VecDeque<f32>,
    start: usize,
    /// Where the piece before would continue. `None` before the first one.
    follow: Option<usize>,
    /// Number of the next piece.
    piece: usize,
    done: bool,
}

impl Stretch {
    pub fn new(glide: Glide) -> Self {
        let rise =
            (0..HOP).map(|i| (0.5 - 0.5 * (PI * (i as f64 + 0.5) / HOP as f64).cos()) as f32);
        Self {
            exit: false,
            glide,
            rise: rise.collect(),
            input: VecDeque::new(),
            start: 0,
            follow: None,
            piece: 0,
            done: false,
        }
    }

    pub fn steady(&self) -> bool {
        self.done && self.input.is_empty()
    }

    pub fn outgoing(speed: f64) -> Self {
        let mut s = Self::new(Glide { speed, hold: f64::INFINITY, back: 0. });
        s.exit = true;
        s
    }

    pub fn push(&mut self, audio: &[f32], out: &mut Vec<f32>) {
        if self.done && self.input.is_empty() {
            out.extend_from_slice(audio);
            return;
        }
        self.input.extend(audio);
        self.run(out);
    }

    /// The rest, when the song ends before its speed is normal.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        // The piece before fades out, so what continues it has to fade in.
        self.copy_rest(out);
    }

    /// Where a piece should begin. It is exact in the middle of the piece, which keeps the errors at
    /// both of its ends small.
    fn ideal(&self, piece: usize) -> usize {
        let middle = ((piece + 1) * HOP) as f64;
        if piece == 0 {
            return 0;
        }
        let t = middle / RATE;
        let source =
            if self.exit { exit_source(t, self.glide.speed) } else { self.glide.source(t) };
        (source * RATE) as usize - HOP
    }

    fn run(&mut self, out: &mut Vec<f32>) {
        self.input.make_contiguous();
        while !self.done {
            let ideal = self.ideal(self.piece);
            let needed = ideal.max(self.follow.unwrap_or(0)) + REACH as usize + 2 * HOP;
            if self.start + self.input.len() / 2 < needed {
                return;
            }
            let at = match self.follow {
                None => ideal,
                Some(follow) => self.best(ideal, follow),
            };
            self.add(at, out);
            self.piece += 1;
            // Earlier audio is not needed any more.
            let next = self.ideal(self.piece);
            let keep = (at + HOP).min(next.saturating_sub(REACH as usize));
            if keep > self.start {
                self.input.drain(..(keep - self.start) * 2);
                self.input.make_contiguous();
                self.start = keep;
            }
            self.done = (self.piece * HOP) as f64 / RATE >= self.glide.secs();
        }
        self.copy_rest(out);
    }

    fn samples(&self) -> &[f32] {
        self.input.as_slices().0
    }

    /// Fades from the continuation of the piece before to the piece at `at`.
    fn add(&mut self, at: usize, out: &mut Vec<f32>) {
        let input = self.samples();
        let new = &input[(at - self.start) * 2..][..HOP * 2];
        match self.follow {
            Some(follow) if follow != at => {
                let old = &input[(follow - self.start) * 2..][..HOP * 2];
                let frames = old.chunks_exact(2).zip(new.chunks_exact(2));
                for (rise, (old, new)) in self.rise.iter().zip(frames) {
                    out.extend([0, 1].map(|ch| old[ch] + rise * (new[ch] - old[ch])));
                }
            }
            _ => out.extend_from_slice(new),
        }
        self.follow = Some(at + HOP);
    }

    /// Where near `ideal` the song resembles most what would follow now.
    fn best(&self, ideal: usize, follow: usize) -> usize {
        let low = ideal.saturating_sub(REACH as usize).max(self.start);
        let high = ideal + REACH as usize;
        if (low..=high).contains(&follow) {
            return follow;
        }
        let wanted = self.mono(follow, HOP);
        let around = self.mono(low, high - low + HOP);
        let energy: f32 = wanted.iter().map(|x| x * x).sum();
        let score = |shift: usize, step: usize| {
            let (mut product, mut own) = (0.0f32, 0.0f32);
            for i in (0..HOP).step_by(step) {
                let x = around[shift + i];
                product += x * wanted[i];
                own += x * x;
            }
            product / (own * energy).sqrt().max(1e-9)
        };
        let best = |shifts: &mut dyn Iterator<Item = usize>, step| {
            shifts
                .map(|s| (score(s, step), s))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(0, |b| b.1)
        };
        let last = high - low;
        let rough = best(&mut (0..=last).step_by(COARSE), COARSE);
        low + best(&mut (rough.saturating_sub(COARSE)..=(rough + COARSE).min(last)), 1)
    }

    fn mono(&self, at: usize, frames: usize) -> Vec<f32> {
        let audio = &self.samples()[(at - self.start) * 2..][..frames * 2];
        audio.chunks_exact(2).map(|f| f[0] + f[1]).collect()
    }

    /// From now on the song continues as it is.
    fn copy_rest(&mut self, out: &mut Vec<f32>) {
        let from = self.follow.unwrap_or(0).saturating_sub(self.start) * 2;
        out.extend(self.input.drain(..).skip(from));
        self.done = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(secs: f64, f: impl Fn(f64) -> f64) -> Vec<f32> {
        (0..(secs * RATE) as usize).flat_map(|i| [f(i as f64 / RATE) as f32; 2]).collect()
    }

    /// Pushes blocks of an odd size, as a decoder does.
    fn stretch(audio: &[f32], glide: Glide) -> Vec<f32> {
        let mut stretch = Stretch::new(glide);
        let mut out = Vec::new();
        audio.chunks(2 * 1153).for_each(|block| stretch.push(block, &mut out));
        stretch.finish(&mut out);
        out
    }

    /// A low sound with a click on every beat, half a second apart.
    fn beats(secs: f64) -> Vec<f32> {
        stereo(secs, |t| {
            let since = t % 0.5;
            let kick = (2.0 * PI * 55.0 * since).sin() * (-since * 18.0).exp() * 0.6;
            let click = if since < 0.002 { 0.3 } else { 0.0 };
            kick + click + (2.0 * PI * 220.0 * t).sin() * 0.08
        })
    }

    const HELD: Glide = Glide { speed: 1.05, hold: 1e9, back: 0.0 };

    #[test]
    fn the_glide_ends_at_the_normal_speed() {
        let glide = Glide { speed: 1.06, hold: 8.0, back: 20.0 };
        assert!((glide.source(4.0) - 4.24).abs() < 1e-9);
        assert!((glide.source(8.0) - 8.48).abs() < 1e-9);
        // Half of the change on average.
        assert!((glide.source(28.0) - (28.0 + 0.48 + 0.6)).abs() < 1e-9);
        assert!((glide.source(40.0) - glide.source(39.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_length_changes_and_the_pitch_does_not() {
        let tone = stereo(20.0, |t| (2.0 * PI * 440.0 * t).sin() * 0.5);
        for speed in [0.94, 0.97, 1.03, 1.06] {
            let out = stretch(&tone, Glide { speed, ..HELD });
            let secs = out.len() as f64 / 2.0 / RATE;
            assert!((secs - 20.0 / speed).abs() < 0.03, "{speed}: {secs}");
            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let middle = &left[48_000..48_000 * 11];
            let crossings = middle.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!((crossings as f64 / 10.0 - 440.0).abs() < 1.0, "{speed}: {crossings}");
            let level = (middle.iter().map(|x| x * x).sum::<f32>() / middle.len() as f32).sqrt();
            assert!((level - 0.3535).abs() < 0.01, "{speed}: {level}");
        }
    }

    #[test]
    fn beats_come_when_they_should() {
        let song = beats(30.0);
        for speed in [0.94, 0.98, 1.02, 1.06] {
            let out = stretch(&song, Glide { speed, ..HELD });
            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let mut worst = 0.0f64;
            for k in 1..50 {
                let expected = k as f64 * 0.5 / speed;
                let from = ((expected - 0.05) * RATE) as usize;
                // The click is the steepest place.
                let steepest = (from..from + 4800)
                    .max_by(|&a, &b| {
                        let rise = |i: usize| left[i + 1] - left[i];
                        rise(a).total_cmp(&rise(b))
                    })
                    .unwrap();
                worst = worst.max((steepest as f64 / RATE - expected).abs());
            }
            println!("{speed}: {:.1} ms", worst * 1000.0);
            assert!(worst < 0.010, "{speed}: {worst}");
        }
    }

    #[test]
    fn most_of_the_song_is_copied() {
        let song = beats(20.0);
        let mut stretch = Stretch::new(HELD);
        let mut out = Vec::new();
        let (mut jumps, mut before) = (0, None);
        for block in song.chunks(2 * HOP) {
            stretch.push(block, &mut out);
            let offset = stretch.follow.map(|f| f as isize - (stretch.piece * HOP) as isize);
            jumps += (offset != before) as usize;
            before = offset;
        }
        println!("{jumps} jumps in {} pieces", stretch.piece);
        assert!(jumps * 3 < stretch.piece, "{jumps} of {}", stretch.piece);
    }

    #[test]
    #[ignore = "a measurement"]
    fn speed() {
        let song = beats(300.0);
        let start = std::time::Instant::now();
        let out = stretch(&song, HELD);
        println!("{} s of music in {:?}", out.len() / 96_000, start.elapsed());
    }

    #[test]
    fn afterwards_the_song_is_unchanged() {
        let song = beats(12.0);
        let out = stretch(&song, Glide { speed: 1.04, hold: 2.0, back: 3.0 });
        let end = &out[out.len() - 48_000 * 2 * 5..];
        assert_eq!(end, &song[song.len() - end.len()..]);
        assert_eq!(stretch(&song, Glide { speed: 1.0, hold: 1.0, back: 1.0 }), song);
        for secs in [0.0, 0.01, 0.05] {
            let short = beats(secs);
            assert_eq!(stretch(&short, HELD).len(), short.len());
        }
    }
}
