//! Onsets, tempo, beats and bars.
use super::{
    RATE,
    grid::{Anchor, Grid},
    harmony::Harmony,
};
use rustfft::{FftPlanner, num_complex::Complex32};
use std::f32::consts::TAU;

/// Frames per second of every envelope in this module.
pub const FPS: f32 = 100.;
const HOP: usize = RATE / FPS as usize;
const N: usize = 512;
const BANDS: usize = 32;
/// The first band of the treble, from about 2 kHz.
const UPPER: usize = 21;
/// Longest lag needed: two beats at 50 BPM, four for the periodicity.
const LAGS: usize = 500;

/// Attack strength over time. `flux` is compressed so quiet instruments count. The other
/// envelopes keep the amplitude, where drums stand out: kick, everything above it, hats and all.
pub struct Onsets {
    flux: Vec<f32>,
    kick: Vec<f32>,
    body: Vec<f32>,
    hats: Vec<f32>,
    accent: Vec<f32>,
    /// The same sound before quiet and loud passages are balanced.
    pub sound: Vec<Sound>,
}

/// One frame of a recording, compared with the level of all of it.
#[derive(Clone, Copy)]
pub struct Sound {
    /// Power, where 1 is the mean of the recording.
    pub power: f32,
    pub bass: f32,
    pub density: f32,
    /// Highest sample, where 1 is the mean level of the recording.
    pub peak: f32,
    /// How much all bands grow together, on a scale that is close to loudness.
    pub attack: f32,
    /// Mean of the upper bands on that scale.
    pub treble: f32,
}

// Moving average over `2r + 1` frames.
fn smooth(x: &[f32], r: usize) -> Vec<f32> {
    let mut sums = Vec::with_capacity(x.len() + 1);
    let mut sum = 0f64;
    sums.push(0.);
    for &v in x {
        sum += v as f64;
        sums.push(sum);
    }
    (0..x.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(r), (i + r + 1).min(x.len()));
            ((sums[b] - sums[a]) / (b - a) as f64) as f32
        })
        .collect()
}

// Balance quiet and loud passages over eight seconds.
fn level(x: &mut [f32]) {
    let square: Vec<_> = x.iter().map(|v| v * v).collect();
    let floor = (square.iter().sum::<f32>() / x.len().max(1) as f32).sqrt() * 0.2 + 1e-9;
    for (v, p) in x.iter_mut().zip(smooth(&square, 400)) {
        *v /= p.sqrt().max(floor);
    }
}

impl Onsets {
    pub fn new(pcm: &[f32]) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let window: Vec<_> =
            (0..N).map(|i| 0.5 - 0.5 * (i as f32 * TAU / N as f32).cos()).collect();
        let hz = |i: usize| i as f32 * RATE as f32 / N as f32;
        // Triangular bands, linear up to 500 Hz and logarithmic above.
        let warp = |hz: f32| {
            if hz < 500. { hz / 50. } else { 10. + (hz / 500.).ln() * 9. }
        };
        let scale = (BANDS + 1) as f32 / warp(RATE as f32 * 0.5);
        let mut filters = vec![vec![]; BANDS];
        for i in 1..N / 2 {
            let x = warp(hz(i)) * scale;
            for (b, f) in filters.iter_mut().enumerate() {
                let gain = 1. - (x - b as f32 - 1.).abs();
                if gain > 0. {
                    f.push((i, gain));
                }
            }
        }
        let kick = warp(160.) * scale - 1.;
        let rms = (pcm.iter().map(|x| (x * x) as f64).sum::<f64>() / pcm.len().max(1) as f64)
            .sqrt()
            .max(1e-6) as f32;
        let gain = 10. / (rms * N as f32 * 0.1);
        let mut flux = vec![];
        let mut sound = vec![];
        // The window lets through 3/8 of the power, and only half of the bins are added up.
        let unit = (rms * rms * (N * N) as f32 * 3. / 16.).max(1e-9);
        let mut drums = [vec![], vec![], vec![], vec![]];
        // Compare with two frames back. Consecutive windows overlap too much.
        let mut bands = [[0f32; BANDS]; 2];
        let mut levels = [[0f32; 4]; 2];
        let mut buf = [Complex32::default(); N];
        let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        for (t, chunk) in pcm.windows(N).step_by(HOP).enumerate() {
            for (b, (x, w)) in buf.iter_mut().zip(chunk.iter().zip(&window)) {
                *b = Complex32::new(x * w, 0.);
            }
            fft.process_with_scratch(&mut buf, &mut scratch);
            let mut now = [0f32; BANDS];
            for (v, f) in now.iter_mut().zip(&filters) {
                let sum = f.iter().map(|&(i, g)| buf[i].norm() * g).sum::<f32>();
                *v = (1. + sum * gain).ln();
            }
            let mut power = [0f32; 4];
            for (i, bin) in buf.iter().enumerate().take(N / 2).skip(1) {
                let p = bin.norm_sqr();
                match hz(i) {
                    30.0..130. => power[0] += p,
                    150.0..1500. => power[1] += p,
                    1500.0.. => power[2] += p,
                    _ => {}
                }
                power[3] += p;
            }
            power[1] += power[2];
            let level = power[3] / unit;
            let now_levels = power.map(f32::sqrt);
            // A maximum over neighbouring bands ignores vibrato and slides.
            let old = &bands[t % 2];
            let rise: f32 = (0..BANDS)
                .map(|b| {
                    let near = old[b.saturating_sub(1)..(b + 2).min(BANDS)]
                        .iter()
                        .fold(0f32, |p, &v| p.max(v));
                    (now[b] - near).max(0.) * if b as f32 <= kick { 1.5 } else { 1. }
                })
                .sum();
            let started = t > 1;
            flux.push(if started { rise } else { 0. });
            sound.push(Sound {
                power: level,
                // Occupied bands above the noise floor. A narrow sustained tone
                // should not imply the same density as a band playing together.
                density: now.iter().filter(|v| **v > 0.42).count() as f32 / BANDS as f32,
                bass: power[0] / unit,
                peak: chunk[..HOP].iter().fold(0f32, |p, x| p.max(x.abs())) / rms,
                attack: flux[t],
                treble: now[UPPER..].iter().sum::<f32>() / (BANDS - UPPER) as f32,
            });
            for (d, (a, b)) in drums.iter_mut().zip(now_levels.iter().zip(levels[t % 2])) {
                d.push(if started { (a - b).max(0.) } else { 0. });
            }
            bands[t % 2] = now;
            levels[t % 2] = now_levels;
        }
        for (v, trend) in smooth(&flux, 40).into_iter().enumerate() {
            flux[v] = (flux[v] - trend).max(0.);
        }
        level(&mut flux);
        drums.iter_mut().for_each(|d| level(d));
        let [kick, body, hats, accent] = drums;
        Self { flux, kick, body, hats, accent, sound }
    }
}

// Mean normalized autocorrelation over 12-second windows, robust to a drifting tempo.
fn correlation(x: &[f32]) -> Vec<f32> {
    let size = (12. * FPS) as usize;
    let mut out = vec![0.; LAGS];
    let mut windows = 0;
    let mut start = 0;
    while start == 0 || start + size / 2 <= x.len() {
        let part = &x[start..(start + size + LAGS).min(x.len())];
        let head = &part[..size.min(part.len())];
        let power = head.iter().map(|v| v * v).sum::<f32>();
        if power > 1e-3 {
            for (lag, o) in out.iter_mut().enumerate().take(part.len()) {
                *o += head.iter().zip(&part[lag..]).map(|(a, b)| a * b).sum::<f32>() / power;
            }
            windows += 1;
        }
        start += size / 3;
    }
    out.iter_mut().for_each(|v| *v /= windows.max(1) as f32);
    out
}

// Correlation of two drum envelopes over the whole file, blurred to tolerate loose playing.
fn cross(x: &[f32], y: &[f32]) -> Vec<f32> {
    let blur = |v: &[f32]| {
        let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
        let at = |i: isize| usize::try_from(i).ok().and_then(|i| v.get(i)).unwrap_or(&mean) - mean;
        (0..v.len() as isize)
            .map(|i| at(i) + 0.75 * (at(i - 1) + at(i + 1)) + 0.25 * (at(i - 2) + at(i + 2)))
            .collect::<Vec<_>>()
    };
    let (x, y) = (blur(x), blur(y));
    let power = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>().max(1e-6);
    let norm = (power(&x) * power(&y)).sqrt();
    (0..LAGS.min(x.len()))
        .map(|lag| x.iter().zip(&y[lag..]).map(|(a, b)| a * b).sum::<f32>() / norm)
        .collect()
}

fn at(x: &[f32], position: f32) -> f32 {
    let i = position as usize;
    if i + 1 >= x.len() {
        return 0.;
    }
    x[i] + (x[i + 1] - x[i]) * position.fract()
}

fn comb(x: &[f32], lag: f32) -> f32 {
    [(1., 1.), (2., 0.8), (3., 0.5), (4., 0.6)]
        .iter()
        .map(|&(k, w)| w * at(x, k * lag))
        .sum::<f32>()
        / 2.9
}

/// Tempo candidates, best first, as (BPM, score, periodicity).
///
/// Every periodic signal also repeats at half and double its tempo. The level people tap is the
/// one where kick and snare alternate and hats divide each beat. Weights were fitted on 129
/// well-known songs and checked with tenfold cross-validation.
fn candidates(o: &Onsets) -> Vec<(f32, f32, f32)> {
    let flux = correlation(&o.flux);
    let accent = cross(&o.accent, &o.accent);
    let hats = cross(&o.hats, &o.hats);
    let kick = cross(&o.kick, &o.kick);
    let forward = cross(&o.kick, &o.body);
    let backward = cross(&o.body, &o.kick);
    let near = |x: &[f32], lag: f32| {
        [0.985, 1., 1.015].iter().map(|q| at(x, lag * q)).fold(f32::MIN, f32::max)
    };
    let tempo = |k: usize| 50. * 2f32.powf(k as f32 / 144.);
    let grid: Vec<_> = (0..290).map(|k| comb(&flux, 60. * FPS / tempo(k))).collect();
    let mut peaks: Vec<_> =
        (1..grid.len() - 1).filter(|&k| grid[k] >= grid[k - 1] && grid[k] > grid[k + 1]).collect();
    peaks.sort_by(|&a, &b| grid[b].total_cmp(&grid[a]));
    let mut out: Vec<_> = peaks
        .into_iter()
        .take(14)
        .map(|k| {
            let (bpm, lag) = (tempo(k), 60. * FPS / tempo(k));
            let octaves = (bpm / 120.).log2();
            let alternate = |l: f32| near(&forward, l) + near(&backward, l);
            let score = 15. * grid[k] - 4.2 * octaves * octaves
                + 5.9 * near(&hats, lag * 0.5)
                + 5.1 * near(&accent, lag)
                + 2. * (alternate(lag) - alternate(lag * 2.))
                // A steady kick on every half beat means that the real beat is twice as fast.
                - 18. * (near(&kick, lag * 0.5) - 0.5).max(0.);
            (bpm, score, grid[k])
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

// Beat length in frames at every moment. Follow the strongest path through local periodicity.
fn local_lags(o: &Onsets, lag: f32) -> Vec<f32> {
    const STEPS: usize = 41;
    // Up to 15 % faster or slower than the whole track, in even ratios.
    let lags: [f32; STEPS] = std::array::from_fn(|i| lag * 1.15f32.powf(i as f32 / 20. - 1.));
    let half = ((lag * 6.) as usize).clamp(300, 700);
    let hop = 100;
    let count = o.flux.len() / hop + 1;
    let mut best = vec![[0f32; STEPS]; count];
    let mut from = vec![[0u8; STEPS]; count];
    for t in 0..count {
        let part = &o.flux[(t * hop).saturating_sub(half)..(t * hop + half).min(o.flux.len())];
        let power = part.iter().map(|v| v * v).sum::<f32>().max(1e-3);
        let reach = ((lag * 1.15 * 4.) as usize + 2).min(part.len());
        let corr: Vec<_> = (0..reach)
            .map(|l| part.iter().zip(&part[l..]).map(|(a, b)| a * b).sum::<f32>() / power)
            .collect();
        for i in 0..STEPS {
            // The whole-track tempo wins when a passage has no clear pulse.
            let prior = 0.02 * ((i as f32 - 20.) / 20.).powi(2);
            let mut top = (0., i);
            if t > 0 {
                top = (f32::MIN, i);
                let near = i.saturating_sub(4)..(i + 5).min(STEPS);
                for (j, before) in near.clone().zip(&best[t - 1][near]) {
                    let v = before - 0.012 * (i as f32 - j as f32).powi(2);
                    if v > top.0 {
                        top = (v, j);
                    }
                }
            }
            best[t][i] = top.0 + comb(&corr, lags[i]) - prior;
            from[t][i] = top.1 as u8;
        }
    }
    let mut state =
        (0..STEPS).max_by(|&a, &b| best[count - 1][a].total_cmp(&best[count - 1][b])).unwrap_or(20);
    let mut path = vec![0.; count];
    for t in (0..count).rev() {
        path[t] = lags[state];
        state = from[t][state] as usize;
    }
    (0..o.flux.len())
        .map(|i| {
            let x = i as f32 / hop as f32;
            let k = x as usize;
            path[k] + (path[(k + 1).min(count - 1)] - path[k]) * x.fract()
        })
        .collect()
}

// Dynamic programming: reward onsets under every beat, punish uneven spacing.
fn beats(strength: &[f32], lags: &[f32]) -> Vec<f32> {
    let n = strength.len();
    let mut score = vec![0f32; n];
    let mut from = vec![usize::MAX; n];
    for t in 0..n {
        let lag = lags[t];
        let (near, far) = ((lag * 0.7) as usize, (lag * 1.4) as usize);
        let mut top = (0., usize::MAX);
        for back in near.max(1)..=far.min(t) {
            let v = score[t - back] - 220. * (back as f32 / lag).ln().powi(2);
            if v > top.0 {
                top = (v, t - back);
            }
        }
        score[t] = strength[t] + top.0;
        from[t] = top.1;
    }
    let tail = n.saturating_sub(lags.last().copied().unwrap_or(1.) as usize);
    let Some(mut t) = (tail..n).max_by(|&a, &b| score[a].total_cmp(&score[b])) else {
        return vec![];
    };
    let mut out = vec![];
    while t != usize::MAX {
        // Interpolate between frames when the beat sits on an attack.
        let v = |i: usize| strength.get(i).copied().unwrap_or(0.);
        let (a, b, c) = (v(t.wrapping_sub(1)), v(t), v(t + 1));
        let shift =
            if b > a && b > c { (0.5 * (a - c) / (a - 2. * b + c)).clamp(-0.5, 0.5) } else { 0. };
        out.push(t as f32 + shift);
        t = from[t];
    }
    out.reverse();
    out
}

/// Beats of a recording, grouped in bars.
pub struct Pulse {
    pub grid: Grid,
    /// Mean tempo.
    pub bpm: f32,
    /// How clearly the beat repeats, 0 to 1.
    pub strength: f32,
    /// How clearly one beat of four stands out as the first. Below `FAINT` it is a guess.
    pub accent: f32,
}
pub const FAINT: f32 = 0.3;

fn sample(x: &[f32], position: f32) -> f32 {
    if position < 0. { 0. } else { at(x, position) }
}

// One tempo for the whole track, as (frames per beat, position of a beat), with its mean score.
fn steady(strength: &[f32], path: &[f32]) -> (f32, f32, f32) {
    let span = (path.len() / 4).clamp(1, 64);
    let mut spans: Vec<_> = path.windows(span + 1).map(|w| w[span] - w[0]).collect();
    spans.sort_by(f32::total_cmp);
    let guess = spans[spans.len() / 2] / span as f32;
    let (first, last) = (path[0], path[path.len() - 1]);
    let middle = (first + last) / 2.;
    let score = |lag: f32, phase: f32| {
        let k = ((middle + phase - first) / lag) as i32;
        let start = middle + phase - k as f32 * lag;
        let count = ((last - start) / lag) as i32 + 1;
        (0..count).map(|i| sample(strength, start + i as f32 * lag)).sum::<f32>() / count as f32
    };
    // Steps that move the ends of the track by half a frame.
    let step = 0.5 * guess / (last - first).max(guess);
    let reach = ((0.006 / step) as i32).max(1);
    let mut best = (guess, 0., f32::MIN);
    for i in -reach..=reach {
        let lag = guess * (1. + i as f32 * step);
        for phase in 0..lag as i32 {
            let v = score(lag, phase as f32);
            if v > best.2 {
                best = (lag, phase as f32, v);
            }
        }
    }
    let (lag, phase, _) = best;
    for i in -8..=8 {
        for j in -4..=4 {
            let (l, p) = (lag * (1. + i as f32 * step / 8.), phase + j as f32 / 4.);
            let v = score(l, p);
            if v > best.2 {
                best = (l, p, v);
            }
        }
    }
    (best.0, middle + best.1, best.2)
}

// Local straight-line fit over six beats on each side. It removes the jitter of single hits.
fn relax(path: &[f32], strength: &[f32]) -> Vec<f32> {
    (0..path.len())
        .map(|k| {
            let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0f64, 0., 0., 0., 0.);
            for j in k.saturating_sub(6)..(k + 7).min(path.len()) {
                let x = j as f64 - k as f64;
                let y = (path[j] - path[k]) as f64;
                let w = (1. - (x.abs() / 7.).powi(3)).powi(3)
                    * (0.1 + sample(strength, path[j]).min(3.) as f64);
                n += w;
                sx += w * x;
                sy += w * y;
                sxx += w * x * x;
                sxy += w * x * y;
            }
            let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx).max(1e-9);
            path[k] + ((sy - slope * sx) / n) as f32
        })
        .collect()
}

// Seconds between the reported beats and the attacks heard in the signal.
fn latency(pcm: &[f32], beats: &[f32]) -> f32 {
    const STEP: usize = RATE / 1000;
    const REACH: usize = 60;
    const SIDE: usize = 8;
    let size = 2 * (REACH + SIDE);
    let mut fold = vec![0f64; size];
    for &b in beats {
        let start = b as f64 * RATE as f64 - ((REACH + SIDE) * STEP) as f64;
        if start < 0. || start as usize + size * STEP >= pcm.len() {
            continue;
        }
        let part = &pcm[start as usize..][..size * STEP];
        // Weight every beat alike, so that a loud chorus does not decide alone.
        let power = part.iter().map(|x| (x * x) as f64).sum::<f64>() + 1e-9;
        for (f, c) in fold.iter_mut().zip(part.as_chunks::<STEP>().0) {
            *f += c.iter().map(|x| (x * x) as f64).sum::<f64>() / power;
        }
    }
    let rise = |i: usize| {
        let before: f64 = fold[i - SIDE..i].iter().sum();
        let after: f64 = fold[i..i + SIDE].iter().sum();
        // Prefer an attack close to the detected beat.
        let d = (i as f64 - (REACH + SIDE) as f64) / REACH as f64;
        (after - before) * (1. - 0.5 * d * d)
    };
    (SIDE..size - SIDE)
        .max_by(|&a, &b| rise(a).total_cmp(&rise(b)))
        .map_or(0., |i| (i as f32 - (REACH + SIDE) as f32) / 1000.)
}

// Evidence that each beat opens a bar: a new chord or bass note, a kick, no snare, a new layer.
fn accents(pcm: &[f32], o: &Onsets, harmony: &Harmony, beats: &[f32]) -> Vec<f32> {
    let n = beats.len();
    let at = |i: isize| {
        // Extend the ends with the nearest interval.
        let last = n as isize - 1;
        let (a, b) = (beats[0], beats[n - 1]);
        let period = (b - a) / last.max(1) as f32;
        match i {
            i if i < 0 => a + i as f32 * period,
            i if i > last => b + (i - last) as f32 * period,
            i => beats[i as usize],
        }
    };
    // Bass, middle and treble level of each beat with two one-pole filters.
    let layers: Vec<[f32; 3]> = (0..n as isize)
        .map(|i| {
            let pos = |t: f32| ((t.max(0.) * RATE as f32) as usize).min(pcm.len());
            let part = &pcm[pos(at(i))..pos(at(i + 1))];
            let (mut low, mut mid) = (0f32, 0f32);
            let mut sums = [0f32; 3];
            for &x in part {
                low += (x - low) * 0.075;
                mid += (x - mid) * 0.5;
                for (s, v) in sums.iter_mut().zip([low, mid - low, x - mid]) {
                    *s += v * v;
                }
            }
            sums.map(|s| (s / part.len().max(1) as f32 + 1e-8).ln())
        })
        .collect();
    let novelty = |k: usize| {
        let mean = |part: &[[f32; 3]]| {
            let mut m = [0f32; 3];
            for v in part {
                for i in 0..3 {
                    m[i] += v[i] / part.len() as f32;
                }
            }
            m
        };
        if k == 0 {
            return 0.;
        }
        let (a, b) = (mean(&layers[k.saturating_sub(8)..k]), mean(&layers[k..(k + 8).min(n)]));
        (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>()
    };
    let hit = |x: &[f32], t: f32| {
        let i = ((t * FPS) as usize).min(x.len());
        x[i.saturating_sub(4)..(i + 5).min(x.len())].iter().fold(0f32, |p, &v| p.max(v))
    };
    // (weight, smallest spread that counts as information, values)
    let mut features: [(f32, f32, Vec<f32>); 5] = [
        (1., 0.03, vec![]),
        (0.7, 0.03, vec![]),
        (0.5, 0.15, vec![]),
        (-0.5, 0.15, vec![]),
        (0.5, 0.2, vec![]),
    ];
    for k in 0..n {
        let i = k as isize;
        let t = at(i);
        for (f, v) in features.iter_mut().zip([
            harmony.change(at(i - 2), t, at(i + 2)),
            harmony.bass_change(at(i - 1), t, at(i + 1)),
            hit(&o.kick, t),
            hit(&o.body, t),
            novelty(k),
        ]) {
            f.2.push(v);
        }
    }
    let mut out = vec![0.; n];
    for (weight, floor, values) in &features {
        let mean = values.iter().sum::<f32>() / n as f32;
        let spread = (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
        for (o, v) in out.iter_mut().zip(values) {
            *o += weight * (v - mean) / spread.max(*floor);
        }
    }
    out
}

// Position of every beat in its bar. A short bar is allowed when all the evidence after it agrees.
fn bars(evidence: &[f32]) -> (Vec<u8>, f32) {
    const SHORT: f32 = 24.;
    let n = evidence.len();
    let mut score = [0f32; 4];
    let mut from = vec![[0u8; 4]; n];
    for (k, &x) in evidence.iter().enumerate() {
        let mut next = [f32::MIN; 4];
        for s in 0..4 {
            let regular = (s + 3) % 4;
            next[s] = score[regular];
            from[k][s] = regular as u8;
            if s == 0 && k > 0 {
                for (p, before) in score[..3].iter().enumerate() {
                    if before - SHORT > next[0] {
                        next[0] = before - SHORT;
                        from[k][0] = p as u8;
                    }
                }
            }
            next[s] += if s == 0 { x } else { -x / 3. };
        }
        score = next;
    }
    let mut state = (0..4).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap_or(0) as u8;
    let mut out = vec![0; n];
    for k in (0..n).rev() {
        out[k] = state;
        state = from[k][state as usize];
    }
    let mut means = [0f32; 4];
    for (p, m) in means.iter_mut().enumerate() {
        let here = || (0..n).filter(|&k| out[k] as usize == p);
        *m = here().map(|k| evidence[k]).sum::<f32>() / here().count().max(1) as f32;
    }
    let margin = means[0] - means[1].max(means[2]).max(means[3]);
    if margin < FAINT {
        // Without a clear answer the music starts on the first beat.
        return ((0..n).map(|k| (k % 4) as u8).collect(), 0.);
    }
    (out, margin)
}

// Fewest straight segments that stay within eight milliseconds of every bar.
fn segments(times: &[f32], bars: &[usize], out: &mut Vec<usize>) {
    let (Some(&a), Some(&b)) = (bars.first(), bars.last()) else {
        return;
    };
    let slope = (times[b] - times[a]) / (b - a).max(1) as f32;
    let worst = bars
        .iter()
        .enumerate()
        .map(|(i, &k)| ((times[k] - times[a] - (k - a) as f32 * slope).abs(), i))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|w| w.0 > 0.008);
    if let Some((_, i)) = worst {
        segments(times, &bars[..=i], out);
        segments(times, &bars[i..], out);
    } else {
        out.push(a);
    }
}

/// Follow the beat from the first to the last sound.
pub fn track(pcm: &[f32], onsets: &Onsets, harmony: &Harmony, start: f32, end: f32) -> Pulse {
    let quiet = Pulse { grid: Grid::steady(120., start), bpm: 120., strength: 0., accent: 0. };
    let Some(&(tempo, _, clarity)) = candidates(onsets).first() else {
        return quiet;
    };
    let n = onsets.flux.len();
    // Widen each attack. It leaves room for loose timing. The kick settles beat against offbeat.
    let strength: Vec<_> = (0..n)
        .map(|i| {
            let v = |d: isize| {
                let i = usize::try_from(i as isize + d).unwrap_or(n);
                onsets.flux.get(i).zip(onsets.kick.get(i)).map_or(0., |(f, k)| f + 0.35 * k)
            };
            v(0) + 0.7 * (v(-1) + v(1)) + 0.25 * (v(-2) + v(2))
        })
        .collect();
    let path = beats(&strength, &local_lags(onsets, 60. * FPS / tempo));
    if path.len() < 5 {
        return quiet;
    }
    let mean = path.iter().map(|&b| sample(&strength, b)).sum::<f32>() / path.len() as f32;
    let (lag, middle, score) = steady(&strength, &path);
    let fixed = score > mean * 0.88;
    let mut beats: Vec<f32> = if fixed {
        let first = middle - (middle / lag).floor() * lag;
        (0..((n as f32 - first) / lag) as usize + 1)
            .map(|k| (first + k as f32 * lag) / FPS)
            .collect()
    } else {
        relax(&path, &strength).iter().map(|b| b / FPS).collect()
    };
    let shift = latency(pcm, &beats);
    beats.iter_mut().for_each(|b| *b += shift);
    beats.retain(|&b| b > start - 0.03 && b < end);
    if beats.len() < 4 {
        return quiet;
    }
    let mut lag = lag / FPS;
    // The first attack has nothing before it to compare with. Continue the pulse back to it.
    let period = if fixed { lag } else { beats[1] - beats[0] };
    let missing = ((beats[0] - start + 0.03) / period) as usize;
    let first = beats[0];
    beats.splice(0..0, (1..=missing).rev().map(|k| first - k as f32 * period));
    if fixed {
        // Producers type round numbers. Keep one that stays within 12 ms over the whole track.
        let round = 60. / (60. / lag).round();
        let count = beats.len() as f32;
        if (round - lag).abs() * count < 0.012 {
            let middle = beats[beats.len() / 2];
            let half = (beats.len() / 2) as f32;
            for (k, b) in beats.iter_mut().enumerate() {
                *b = middle + (k as f32 - half) * round;
            }
            lag = round;
        }
        // Music that starts with the file starts on its first beat.
        if (beats[0] - start).abs() < 0.012 {
            let shift = start - beats[0];
            beats.iter_mut().for_each(|b| *b += shift);
        }
    }
    beats[0] = beats[0].max(0.);
    let (positions, accent) = bars(&accents(pcm, onsets, harmony, &beats));
    let mut firsts: Vec<_> = (0..beats.len()).filter(|&k| positions[k] == 0).collect();
    if firsts.is_empty() {
        firsts.push(0);
    }
    let mut knots = vec![];
    let mut run = 0;
    for i in 1..=firsts.len() {
        if i == firsts.len() || firsts[i] - firsts[i - 1] != 4 {
            if fixed || i - run < 2 {
                knots.push(firsts[run]);
            } else {
                segments(&beats, &firsts[run..i], &mut knots);
            }
            run = i;
        }
    }
    let last = beats.len() - 1;
    let anchors: Vec<_> = knots
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let next = knots.get(i + 1).copied().unwrap_or(last);
            let bpm = if fixed || next == k {
                60. / lag
            } else {
                60. * (next - k) as f32 / (beats[next] - beats[k])
            };
            Anchor { time: beats[k], bpm: bpm.clamp(30., 300.) }
        })
        .collect();
    let bpm = if fixed { 60. / lag } else { 60. * last as f32 / (beats[last] - beats[0]) };
    Pulse { grid: Grid::new(anchors), bpm, strength: clarity.clamp(0., 1.), accent }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drums on a 16-step bar, one string per instrument.
    pub fn groove(bpm: f32, seconds: f32, kick: &str, snare: &str, hats: &str) -> Vec<f32> {
        let step = 15. / bpm;
        let mut seed = 77u32;
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32 - 0.25;
                if t < 0. {
                    return 0.;
                }
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = seed as i32 as f32 / i32::MAX as f32;
                let now = (t / step) as usize;
                // Time since the last hit of an instrument, over the previous eight steps.
                let since = |pattern: &str| {
                    (0..8.min(now + 1)).find_map(|k| {
                        (pattern.as_bytes()[(now - k) % 16] == b'x')
                            .then_some(t - (now - k) as f32 * step)
                    })
                };
                let mut out = 0.03 * (TAU * 220. * t).sin();
                if let Some(s) = since(kick) {
                    out += 0.7
                        * (TAU * 55. * s + 2. * (1. - (-40. * s).exp())).sin()
                        * (-18. * s).exp();
                }
                if let Some(s) = since(snare) {
                    out += (0.3 * noise + 0.2 * (TAU * 190. * s).sin()) * (-22. * s).exp();
                }
                if let Some(s) = since(hats) {
                    out += 0.09 * noise * (-70. * s).exp();
                }
                out
            })
            .collect()
    }

    const GROOVES: [(&str, &[f32], &str, &str, &str); 8] = [
        (
            "click",
            &[80., 95., 113.5, 120., 126., 150., 174.],
            "x...x...x...x...",
            "................",
            "................",
        ),
        (
            "house",
            &[118., 124., 128., 135.],
            "x...x...x...x...",
            "....x.......x...",
            "..x...x...x...x.",
        ),
        (
            "rock",
            &[68., 76., 84., 95., 110., 128., 145.],
            "x.......x.x.....",
            "....x.......x...",
            "x.x.x.x.x.x.x.x.",
        ),
        ("punk", &[160., 172.], "x.......x.......", "....x.......x...", "x...x...x...x..."),
        ("jungle", &[168., 174.], "x.........x.....", "....x.......x...", "x.x.x.x.x.x.x.x."),
        (
            "reggaeton",
            &[88., 95., 102.],
            "x...x...x...x...",
            "...x..x....x..x.",
            "x.x.x.x.x.x.x.x.",
        ),
        ("rap", &[82., 90., 98.], "x..x....x.x.....", "....x.......x...", "x.x.x.x.x.x.x.x."),
        ("techno", &[130., 138., 145.], "x...x...x...x...", "................", "..x...x...x...x."),
    ];

    #[test]
    fn the_beat_is_the_level_people_tap() {
        let mut wrong = vec![];
        for (name, tempos, kick, snare, hats) in GROOVES {
            for &bpm in tempos {
                let c = candidates(&Onsets::new(&groove(bpm, 40., kick, snare, hats)));
                if (c[0].0 / bpm - 1.).abs() > 0.02 {
                    wrong.push(format!("{name} {bpm}: {:.1?}", &c[..3.min(c.len())]));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A band that follows the given beats, as (time, position in the bar). Chords change on
    /// every first beat.
    fn band(beats: &[(f32, usize)], seconds: f32) -> Vec<f32> {
        let mut out = vec![0f32; (seconds * RATE as f32) as usize];
        let mut seed = 5u32;
        let mut bar = 0;
        for (i, &(time, position)) in beats.iter().enumerate() {
            bar += usize::from(position == 0 && i > 0);
            let next = beats.get(i + 1).map_or(time + 0.5, |b| b.0);
            let root = 110. * [1., 1.3348, 1.4983, 0.8909][bar % 4];
            let start = (time * RATE as f32) as usize;
            for n in 0..((next - time) * RATE as f32) as usize {
                let Some(o) = out.get_mut(start + n) else {
                    break;
                };
                let t = n as f32 / RATE as f32;
                let half = t % ((next - time) / 2.);
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = seed as i32 as f32 / i32::MAX as f32;
                *o += 0.05 * noise * (-70. * half).exp();
                *o += 0.1 * (TAU * root * 0.5 * t).sin() * (-3. * t).exp();
                for third in [1., 1.26, 1.4983] {
                    *o += 0.05 * (TAU * root * 2. * third * (time + t)).sin();
                }
                if position % 2 == 0 {
                    *o += 0.6 * (TAU * 55. * t).sin() * (-18. * t).exp();
                } else {
                    *o += (0.3 * noise + 0.2 * (TAU * 190. * t).sin()) * (-22. * t).exp();
                }
            }
        }
        out
    }

    fn follow(pcm: &[f32], start: f32) -> Pulse {
        track(pcm, &Onsets::new(pcm), &Harmony::new(pcm), start, pcm.len() as f32 / RATE as f32)
    }

    // Largest distance from the true beats to the grid, away from the ends.
    fn error(p: &Pulse, beats: &[(f32, usize)], end: f32) -> f32 {
        let grid = p.grid.beats(end);
        beats[4..beats.len() - 4]
            .iter()
            .map(|b| grid.iter().map(|g| (g.time - b.0).abs()).fold(f32::MAX, f32::min))
            .fold(0., f32::max)
    }

    #[test]
    fn a_steady_band_gets_one_tempo_and_the_first_bar() {
        for bpm in [92., 117.3, 128.] {
            // One pickup beat before the first bar.
            let beats: Vec<_> = (0..(60. * bpm / 60.) as usize)
                .map(|k| (0.4 + k as f32 * 60. / bpm, (k + 3) % 4))
                .collect();
            let p = follow(&band(&beats, 61.), 0.4);
            assert_eq!(p.grid.anchors().len(), 1, "{bpm} {:?}", p.grid);
            assert!((p.bpm - bpm).abs() < 0.02, "{bpm} {}", p.bpm);
            assert!((p.grid.start() - beats[1].0).abs() < 0.008, "{bpm} {:?}", p.grid);
            assert!(p.accent > FAINT);
        }
    }

    #[test]
    fn a_human_drummer_gets_a_grid_that_follows() {
        // 100 to 106 BPM over 90 seconds.
        let mut beats = vec![(0.5f32, 0)];
        while beats.last().unwrap().0 < 89. {
            let (t, k) = *beats.last().unwrap();
            beats.push((t + 60. / (100. + 6. * t / 90.), (k + 1) % 4));
        }
        let p = follow(&band(&beats, 90.), 0.5);
        assert!(p.grid.anchors().len() > 1);
        assert!(error(&p, &beats, 90.) < 0.02, "{}", error(&p, &beats, 90.));
        let bars = p.grid.bars(80.);
        for b in &bars[2..] {
            let near =
                beats.iter().min_by(|x, y| (x.0 - b).abs().total_cmp(&(y.0 - b).abs())).unwrap();
            assert_eq!(near.1, 0, "{b}");
        }
    }

    #[test]
    fn a_short_bar_moves_the_first_beat_after_it() {
        let period = 60. / 120.;
        // Two beats are missing in bar 17.
        let beats: Vec<_> = (0..130)
            .map(|k| (0.3 + k as f32 * period, if k < 66 { k % 4 } else { (k + 2) % 4 }))
            .collect();
        let p = follow(&band(&beats, 66.), 0.3);
        assert_eq!(p.grid.anchors().len(), 2, "{:?}", p.grid);
        assert!((p.grid.anchors()[1].time - beats[66].0).abs() < 0.01);
        assert!((p.grid.anchors()[1].bpm - 120.).abs() < 0.01);
    }

    #[test]
    fn noise_and_near_silence_still_return_a_usable_grid() {
        let mut seed = 5u32;
        let noise: Vec<_> = (0..RATE * 20)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.1
            })
            .collect();
        for pcm in [noise, vec![0.; RATE * 5]] {
            let p = follow(&pcm, 0.);
            let duration = pcm.len() as f32 / RATE as f32;
            assert!(
                p.grid.anchors().iter().all(|a| {
                    (30.0..=300.0).contains(&a.bpm) && (0.0..duration).contains(&a.time)
                })
            );
            assert!(p.grid.anchors().windows(2).all(|w| w[1].time - w[0].time > 0.1));
            assert!((30.0..=300.0).contains(&p.bpm));
        }
    }
}
