//! Adapted from The J (589c2e4).
//! Local YAMNet inference. Weights and conversion notes live in assets/.
//! Tensors are NHWC with batch size one. Batch normalization is folded into the kernels.
use rustfft::{FftPlanner, num_complex::Complex32};
use std::{f32::consts::TAU, sync::OnceLock};

pub const HOP_SECONDS: f32 = 0.96;
const CLASSES: usize = 9;
const SAMPLES: usize = 15360;
/// Outputs for singing, rap and speech, and the value at which a voice is as likely as none.
/// The model hears everyday sounds, so a singer behind a band scores far below its usual
/// limits. These come from songs whose first sung line is known and from instrumental versions.
const EVEN: [(usize, f32); 3] = [(1, -5.25), (6, -7.), (0, -4.75)];
/// Strongest evidence of one window, for or against a voice.
const LIMIT: f32 = 3.;
/// Share of voice from which a section counts as sung.
pub const SUNG: f32 = 0.35;

struct Weights(&'static [f32]);
impl Weights {
    fn new() -> Self {
        static MODEL: OnceLock<Vec<f32>> = OnceLock::new();
        Self(MODEL.get_or_init(|| {
            include_bytes!("../../assets/yamnet.bin")
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
                .collect()
        }))
    }
    fn take(&mut self, n: usize) -> &'static [f32] {
        let (part, rest) = self.0.split_at(n);
        self.0 = rest;
        part
    }
}

fn dense(x: &[f32], weights: &mut Weights, inputs: usize, outputs: usize) -> Vec<f32> {
    let rows = x.len() / inputs;
    let kernel = weights.take(inputs * outputs);
    let bias = weights.take(outputs);
    let mut out = vec![0.; rows * outputs];
    // The J uses platform BLAS. Keep this implementation portable and safe.
    // Reuse each row of the kernel for four patches at a time.
    for (src, dst) in x.chunks(4 * inputs).zip(out.chunks_mut(4 * outputs)) {
        for (k, weights) in kernel.chunks_exact(outputs).enumerate() {
            for (row, result) in src.chunks_exact(inputs).zip(dst.chunks_exact_mut(outputs)) {
                let value = row[k];
                if value != 0.0 {
                    for (y, w) in result.iter_mut().zip(weights) {
                        *y += value * w;
                    }
                }
            }
        }
    }
    for pixel in out.chunks_exact_mut(outputs) {
        for (y, b) in pixel.iter_mut().zip(bias) {
            *y = if outputs == CLASSES { *y + b } else { (*y + b).max(0.) };
        }
    }
    out
}

fn classify(mel: &[f32]) -> [f32; 2] {
    let mut weights = Weights::new();
    // First convolution uses stride two and TensorFlow SAME padding on even sizes.
    let mut patches = Vec::with_capacity(48 * 32 * 9);
    for y in (0..96).step_by(2) {
        for x in (0..64).step_by(2) {
            for j in y..y + 3 {
                for i in x..x + 3 {
                    patches.push(if j < 96 && i < 64 { mel[j * 64 + i] } else { 0. });
                }
            }
        }
    }
    let mut data = dense(&patches, &mut weights, 9, 32);
    let (mut h, mut w, mut channels) = (48usize, 32usize, 32usize);
    for (s, filters) in [
        (1, 64),
        (2, 128),
        (1, 128),
        (2, 256),
        (1, 256),
        (2, 512),
        (1, 512),
        (1, 512),
        (1, 512),
        (1, 512),
        (1, 512),
        (2, 1024),
        (1, 1024),
    ] {
        let kernel = weights.take(9 * channels);
        let bias = weights.take(channels);
        let mut depth = bias.repeat(h / s * w / s);
        for (index, pixel) in depth.chunks_exact_mut(channels).enumerate() {
            let row = index / (w / s) * s;
            let col = index % (w / s) * s;
            for j in 0..3 {
                let y = (row + j).wrapping_sub(2 - s);
                if y >= h {
                    continue;
                }
                for i in 0..3 {
                    let x = (col + i).wrapping_sub(2 - s);
                    if x >= w {
                        continue;
                    }
                    let src = (y * w + x) * channels;
                    let k = (3 * j + i) * channels;
                    let a = &data[src..src + channels];
                    let b = &kernel[k..k + channels];
                    for c in 0..channels {
                        pixel[c] += a[c] * b[c];
                    }
                }
            }
            for p in pixel {
                *p = p.max(0.);
            }
        }
        data = dense(&depth, &mut weights, channels, filters);
        channels = filters;
        h /= s;
        w /= s;
    }
    let mut pool = vec![0.; channels];
    for pixel in data.chunks_exact(channels) {
        for (p, v) in pool.iter_mut().zip(pixel) {
            *p += v / (h * w) as f32;
        }
    }
    let scores = dense(&pool, &mut weights, channels, CLASSES);
    debug_assert!(weights.0.is_empty());
    let [sing, rap, speech] = EVEN.map(|(index, even)| (scores[index] - even).clamp(-LIMIT, LIMIT));
    [sing.max(rap), speech]
}

// 25 ms periodic Hann window, 10 ms stride, 64 triangular mel bands.
fn mel_filter() -> Vec<Vec<(usize, f32)>> {
    let mel = |hz: f32| (1. + hz / 700.).ln();
    (0..64)
        .map(|i| {
            (1..257)
                .filter_map(|k| {
                    let pos = 65. * (mel(k as f32 * 16000. / 512.) - mel(125.))
                        / (mel(7500.) - mel(125.));
                    let gain = 1. - (pos - i as f32 - 1.).abs();
                    (gain > 0.).then_some((k, gain))
                })
                .collect()
        })
        .collect()
}

/// A score per 960 ms. A voice is more likely than not from 128 on.
pub fn detect(pcm: &[f32], cancelled: &impl Fn() -> bool) -> Detection {
    let fft = FftPlanner::new().plan_fft_forward(512);
    let filters = mel_filter();
    let window: Vec<_> = (0..400).map(|n| 0.5 - 0.5 * (TAU * n as f32 / 400.).cos()).collect();
    let mut spectrum = [Complex32::default(); 512];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut mags = [0.; 257];
    let mut mel = Vec::with_capacity(96 * 64);
    let mut evaluate = |sample: usize| {
        mel.clear();
        for frame in 0..96 {
            let base = sample + frame * 160;
            spectrum.fill(Complex32::default());
            for (k, &v) in pcm[base.min(pcm.len())..].iter().take(400).enumerate() {
                spectrum[k].re = v * window[k];
            }
            fft.process_with_scratch(&mut spectrum, &mut scratch);
            for (m, s) in mags.iter_mut().zip(spectrum.iter()) {
                *m = s.norm();
            }
            for band in &filters {
                mel.push((0.001 + band.iter().map(|&(k, g)| mags[k] * g).sum::<f32>()).ln());
            }
        }
        classify(&mel)
    };
    let mut evidence = Vec::new();
    for sample in (0..pcm.len()).step_by(SAMPLES) {
        if cancelled() {
            return Detection::default();
        }
        evidence.push(evaluate(sample));
    }
    let (song, all) = tracks(&evidence);
    let mut detected = Detection { song, ..Default::default() };
    let mut i = 0;
    let duration = pcm.len() as f32 / 16000.;
    while i < all.len() {
        if all[i] < 128 {
            i += 1;
            continue;
        }
        let first = i;
        while i < all.len() && all[i] >= 128 {
            i += 1;
        }
        if i - first < 2 {
            continue;
        }
        let mut start = first as f32 * HOP_SECONDS;
        let end = (i as f32 * HOP_SECONDS).min(duration);
        // Spend the extra inference on early entries only. Later verses are not auto-cues.
        if start > 0. && start < 110. && detected.intervals.len() < 4 {
            let sung = detected.song[first..i].iter().any(|&v| v >= 128);
            start = refine(start, |center| {
                if cancelled() {
                    return -LIMIT;
                }
                let [music, talk] =
                    evaluate(((center - HOP_SECONDS / 2.).max(0.) * 16000.) as usize);
                if sung { music } else { music.max(talk) }
            })
            .clamp(detected.intervals.last().map_or(0., |v| v[1]), end);
        }
        if end - start >= 0.5 {
            if detected.intervals.is_empty() {
                detected.confidence =
                    all[first..i].iter().take(4).copied().max().unwrap_or(0) as f32 / 255.;
            }
            detected.intervals.push([start, end]);
        }
        if cancelled() {
            return Detection::default();
        }
    }
    detected
}

#[derive(Default)]
pub struct Detection {
    pub song: Vec<u8>,
    pub intervals: Vec<[f32; 2]>,
    pub confidence: f32,
}

// Preserve speech for overlap protection. Only melodic vocals and rap label sections.
fn tracks(input: &[[f32; 2]]) -> (Vec<u8>, Vec<u8>) {
    let sung: Vec<_> = input
        .iter()
        .map(|[song, speech]| (song - 0.45 * (speech - song).max(0.)).max(-LIMIT))
        .collect();
    let all: Vec<_> = input.iter().map(|[song, speech]| song.max(*speech)).collect();
    (smooth(&sung), smooth(&all))
}

// Two consecutive positive windows suppress isolated transients. Leave a slight
// margin on the early side so a consonant before a downbeat stays audible.
fn refine(coarse: f32, mut score: impl FnMut(f32) -> f32) -> f32 {
    let mut last = None;
    let mut silent = false;
    for step in -8..=8 {
        let center = coarse + step as f32 * 0.12;
        let current = score(center);
        if current < 0. {
            silent = true;
            last = None;
        } else if let Some(previous) = last {
            if silent {
                return previous;
            }
        } else {
            last = Some(center);
        }
    }
    coarse
}

// A sung phrase is longer than one window, so every score weighs its neighbours too.
fn smooth(evidence: &[f32]) -> Vec<u8> {
    (0..evidence.len())
        .map(|i| {
            let first = i.saturating_sub(2);
            let near = &evidence[first..(i + 3).min(evidence.len())];
            let weight = |k: usize| 3. - (first + k).abs_diff(i) as f32;
            let sum: f32 = near.iter().enumerate().map(|(k, e)| weight(k) * e).sum();
            let total: f32 = (0..near.len()).map(weight).sum();
            (128. + 127. * sum / total / LIMIT) as u8
        })
        .collect()
}

pub fn mask(scores: &[u8]) -> Vec<bool> {
    scores.iter().map(|&s| s >= 128).collect()
}

/// Start of the first sung phrase.
pub fn entrance(scores: &[u8]) -> Option<f32> {
    let first = mask(scores).windows(2).position(|w| w == [true; 2]);
    first.map(|i| i as f32 * HOP_SECONDS)
}

/// Share of the interval with likely vocal activity. Weight partial windows by overlap.
pub fn coverage(scores: &[u8], start: f32, end: f32) -> f32 {
    if end <= start {
        return 0.;
    }
    let first = (start / HOP_SECONDS) as usize;
    let last = ((end / HOP_SECONDS).ceil() as usize).min(scores.len());
    let mut seconds = 0.;
    for (index, &score) in scores.iter().enumerate().take(last).skip(first) {
        if score >= 128 {
            let t = index as f32 * HOP_SECONDS;
            seconds += (end.min(t + HOP_SECONDS) - t.max(start)).max(0.);
        }
    }
    (seconds / (end - start)).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_survive_a_soft_window_and_isolated_hits_do_not() {
        let found = |evidence: &[f32]| -> String {
            mask(&smooth(evidence)).iter().map(|&v| if v { '#' } else { '.' }).collect()
        };
        // One window without voice inside a phrase, and one hit inside a break.
        assert_eq!(
            found(&[
                -2., -2., -2., -2., 2., 2., 2., -1., 2., 2., -2., -2., -2., -2., 2., -2., -2., -2.
            ]),
            "....######........"
        );
        // Digital silence next to a phrase does not hide its beginning.
        assert_eq!(found(&[-3., -3., 1.6, 1.6, 1.6, 1.6]), "..####");
        assert_eq!(found(&[3., 3., 3.]), "###");
        assert_eq!(smooth(&[-3.; 4]), [1; 4]);
        assert!(smooth(&[]).is_empty());
    }
}

#[test]
fn a_spoken_tag_is_not_the_first_sung_line() {
    let mut windows = vec![[-3., -3.]; 20];
    windows[1..5].fill([-3., 3.]);
    windows[10..18].fill([3., -3.]);
    let (song, all) = tracks(&windows);
    assert!(entrance(&all).unwrap() < 2.);
    assert!(entrance(&song).unwrap() > 8.);
    let t = refine(10., |at| if at < 9.84 { -3. } else { 3. });
    assert!((t - 9.84).abs() < 0.14);
}
