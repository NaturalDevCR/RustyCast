//! Pitch content: tuning, chords, bass and key.
use super::RATE;
use crate::MusicalKey;
use rustfft::{FftPlanner, num_complex::Complex32};
use std::f32::consts::TAU;

const N: usize = 4096;
const HOP: usize = RATE * 8 / 100;

pub type Chroma = [f32; 12];

/// Pitch classes every 80 ms, for the chord register and for the bass.
pub struct Harmony {
    chords: Vec<Chroma>,
    bass: Vec<Chroma>,
}

impl Harmony {
    pub fn new(pcm: &[f32]) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let window: Vec<_> =
            (0..N).map(|i| 0.5 - 0.5 * (i as f32 * TAU / N as f32).cos()).collect();
        let bin = |hz: f32| (hz * N as f32 / RATE as f32) as usize;
        let (low, high) = (bin(40.), bin(900.));
        let mut buf = vec![Complex32::default(); N];
        let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        // Spectral peaks as (note, magnitude), then the common deviation from A = 440 Hz.
        let mut frames = Vec::with_capacity(pcm.len() / HOP + 1);
        let mut turn = Complex32::default();
        for chunk in pcm.windows(N).step_by(HOP) {
            for (b, (x, w)) in buf.iter_mut().zip(chunk.iter().zip(&window)) {
                *b = Complex32::new(x * w, 0.);
            }
            fft.process_with_scratch(&mut buf, &mut scratch);
            let mags: Vec<_> = buf[..high + 40].iter().map(|x| x.norm()).collect();
            let mut peaks = vec![];
            for i in low..high {
                let (a, b, c) = (mags[i - 1], mags[i], mags[i + 1]);
                if b <= a || b <= c {
                    continue;
                }
                // Drums raise a whole region. A note stands out from its neighbours.
                let reach = (i / 24).max(4);
                let near = &mags[i.saturating_sub(reach)..=i + reach];
                if b * near.len() as f32 <= near.iter().sum::<f32>() * 1.8 {
                    continue;
                }
                let hz = (i as f32 + 0.5 * (a - c) / (a - 2. * b + c)) * RATE as f32 / N as f32;
                let note = 69. + 12. * (hz / 440.).log2();
                turn += Complex32::from_polar(b.sqrt(), TAU * note);
                peaks.push((note, b));
            }
            frames.push(peaks);
        }
        let tuning = turn.arg() / TAU;
        let chroma = |peaks: &[(f32, f32)], low: f32, high: f32, slope: f32| {
            let mut out = [0f32; 12];
            for &(note, level) in peaks {
                let note = note - tuning;
                if (low..=high).contains(&note) {
                    let near = 1. - (note - note.round()).abs() * 2.;
                    out[note.round() as usize % 12] +=
                        level * near.max(0.) * slope.powf((note - low) / 12.);
                }
            }
            out
        };
        Self {
            chords: frames.iter().map(|f| chroma(f, 45., 80., 0.8)).collect(),
            bass: frames.iter().map(|f| chroma(f, 28., 50., 1.)).collect(),
        }
    }

    /// Key and its margin over the next candidate. Below 0.05 the answer is a coin toss. There is
    /// no key without any notes.
    pub fn key(&self) -> (Option<MusicalKey>, f32) {
        let mut total = [0f32; 12];
        for frame in &self.chords {
            let sum = frame.iter().sum::<f32>();
            if sum > 1e-6 {
                for (t, v) in total.iter_mut().zip(frame) {
                    *t += v / sum;
                }
            }
        }
        if total == [0.; 12] {
            return (None, 0.);
        }
        let (root, margin) = key(&total);
        (Some(MusicalKey::new(root as u8 % 12, root < 12)), margin)
    }

    /// How much the harmony changes at `time`, comparing the intervals on both sides.
    pub fn chord(&self, start: f32, end: f32) -> Chroma {
        mean(&self.chords, start, end)
    }

    pub fn change(&self, before: f32, time: f32, after: f32) -> f32 {
        change(&self.chords, before, time, after)
    }
    pub fn bass_change(&self, before: f32, time: f32, after: f32) -> f32 {
        change(&self.bass, before, time, after)
    }
}

fn mean(frames: &[Chroma], start: f32, end: f32) -> Chroma {
    // A frame belongs to the interval that contains its centre.
    let at = |t: f32| {
        let i = (t * RATE as f32 - N as f32 / 2.) / HOP as f32;
        (i.ceil().max(0.) as usize).min(frames.len())
    };
    let mut out = [0f32; 12];
    for f in &frames[at(start)..at(end).max(at(start))] {
        let norm = f.iter().map(|x| x * x).sum::<f32>().sqrt() + 1e-6;
        for (o, v) in out.iter_mut().zip(f) {
            *o += v / norm;
        }
    }
    let norm = out.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        out.iter_mut().for_each(|v| *v /= norm);
    }
    out
}

pub fn similarity(a: &Chroma, b: &Chroma) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn change(frames: &[Chroma], before: f32, time: f32, after: f32) -> f32 {
    let (a, b) = (mean(frames, before, time), mean(frames, time, after));
    if a == [0.; 12] || b == [0.; 12] {
        return 0.;
    }
    1. - similarity(&a, &b)
}

// Published profiles by Sha'ath and EDMA, plus one with fewer passing notes for rock and pop.
// Averaging three opinions is more stable than any single profile.
const PROFILES: [[Chroma; 2]; 3] = [
    [
        [6.6, 2.0, 3.5, 2.3, 4.6, 4.0, 2.5, 5.2, 2.4, 3.7, 2.3, 3.4],
        [6.5, 2.7, 3.5, 5.4, 2.6, 3.5, 2.5, 5.2, 4.0, 2.7, 4.3, 3.2],
    ],
    [
        [1.00, 0.29, 0.50, 0.40, 0.60, 0.56, 0.32, 0.80, 0.31, 0.45, 0.42, 0.39],
        [1.00, 0.31, 0.44, 0.58, 0.33, 0.49, 0.29, 0.78, 0.43, 0.29, 0.53, 0.32],
    ],
    [
        [1.00, 0.05, 0.42, 0.12, 0.55, 0.52, 0.05, 0.80, 0.10, 0.42, 0.30, 0.22],
        [1.00, 0.05, 0.38, 0.60, 0.10, 0.45, 0.08, 0.78, 0.30, 0.12, 0.48, 0.12],
    ],
];

// Index 0..11 = C major through B major, 12..23 = the minor keys.
fn key(chroma: &Chroma) -> (usize, f32) {
    let centred = |v: &Chroma| {
        let mean = v.iter().sum::<f32>() / 12.;
        let v = v.map(|x| x - mean);
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        v.map(|x| x / norm)
    };
    let chroma = centred(chroma);
    let score = |root: usize| {
        PROFILES
            .iter()
            .map(|p| {
                let p = centred(&p[root / 12]);
                (0..12).map(|i| chroma[(root + i) % 12] * p[i]).sum::<f32>()
            })
            .sum::<f32>()
            / PROFILES.len() as f32
    };
    let mut scores: Vec<_> = (0..24).map(|root| (score(root), root)).collect();
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    (scores[0].1, scores[0].0 - scores[1].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // First, fourth, fifth and first degree with a bass, two seconds each, over noise bursts.
    fn progression(root: usize, minor: bool, cents: f32) -> Vec<f32> {
        let roots = [0, 5, 7, 0];
        let third = if minor { 3 } else { 4 };
        let mut seed = 9u32;
        (0..RATE * 24)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let bar = (t / 2.) as usize % 4;
                let base = 48 + root + roots[bar];
                let tone = |note: usize, gain: f32| {
                    let hz = 440. * ((note as f32 - 69. + cents / 100.) / 12.).exp2();
                    gain * ((TAU * hz * t).sin()
                        + 0.4 * (TAU * 2. * hz * t).sin()
                        + 0.2 * (TAU * 3. * hz * t).sin())
                };
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = seed as i32 as f32 / i32::MAX as f32 * (-30. * (t % 0.5)).exp();
                tone(base - 12, 0.12)
                    + [0, third, 7].iter().map(|n| tone(base + n, 0.06)).sum::<f32>()
                    + 0.3 * noise
            })
            .collect()
    }

    #[test]
    fn finds_every_key_even_when_the_tape_runs_sharp_or_flat() {
        for key in 0..24 {
            // The twelve major keys from C, then the twelve minor ones.
            let expected = MusicalKey::new(key as u8 % 12, key < 12);
            for cents in [0., 38., -42.] {
                let h = Harmony::new(&progression(key % 12, key >= 12, cents));
                let (found, margin) = h.key();
                assert_eq!(found, Some(expected), "{cents} cents, margin {margin}");
            }
        }
    }

    #[test]
    fn harmony_changes_with_the_chord_and_not_inside_it() {
        let h = Harmony::new(&progression(0, false, 0.));
        assert!(h.change(3., 4., 5.) > 0.25);
        assert!(h.change(4.3, 4.8, 5.3) < 0.05);
        assert!(h.bass_change(3., 4., 5.) > 0.5);
    }
}
