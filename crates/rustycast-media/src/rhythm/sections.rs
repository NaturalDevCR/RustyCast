//! Phrase alignment, voice boundaries and repeated chord groups adapted from
//! The J (589c2e4). Reuse RustyCast's spectral frames and harmony pass.
use super::{
    DOUBTFUL_BPM, energy,
    harmony::{self, Chroma, Harmony},
    tempo::{FPS, Pulse, Sound},
    voice,
};
use rustycast_cues::{Section, SectionKind, Structure};

// Position of every bar inside its eight-bar phrase. A short bar starts a new count.
fn phrases(bars: &[f32], delta: &[f32]) -> Vec<usize> {
    let n = bars.len();
    let length = |i: usize| bars[i + 1] - bars[i];
    let mut out = vec![0; n];
    let mut start = 0;
    for i in 1..=n {
        let broken = i == n || (i + 1 < n && i > start + 1 && length(i - 1) < length(i) * 0.8);
        if !broken {
            continue;
        }
        // Most changes happen between phrases. Move the count only for clear evidence.
        let mut sums = [0f32; 8];
        for k in start..i {
            sums[(k - start) % 8] += (delta[k] - 0.1).max(0.);
        }
        let support = |p: usize| sums[p] + 0.5 * sums[(p + 4) % 8];
        let best = (0..8).max_by(|&a, &b| support(a).total_cmp(&support(b)));
        let first = best.filter(|&p| support(p) > support(0) * 1.3 + 0.2).unwrap_or(0);
        for (k, o) in out[start..i].iter_mut().enumerate() {
            *o = (k + 8 - first) % 8;
        }
        start = i;
    }
    out
}

// The most repeated section with the most level and voice is the chorus. Other sung ones are verses.
fn choruses(chords: &[Vec<Chroma>], level: &[f32], sung: &[bool]) -> Option<Vec<bool>> {
    let n = chords.len();
    let alike = |a: usize, b: usize| {
        let len = chords[a].len().min(chords[b].len()).min(8);
        if len < 4 {
            return 0.;
        }
        let score = |shift: usize| {
            (0..len)
                .map(|i| harmony::similarity(&chords[a][i], &chords[b][(i + shift) % len]))
                .sum::<f32>()
                / len as f32
        };
        // The same progression in the same order, at a comparable level.
        let order = score(0) - 0.5 * (score(1) + score(len - 1));
        score(0) + 0.5 * order - 0.8 * (level[a] - level[b]).abs()
    };
    let mut best: Option<(f32, Vec<bool>)> = None;
    for a in (0..n).filter(|&a| sung[a]) {
        let group: Vec<_> = (0..n).map(|b| a == b || (sung[b] && alike(a, b) > 0.9)).collect();
        let count = group.iter().filter(|&&g| g).count();
        if count < 2 || group == sung {
            continue;
        }
        let mean = |inside: bool| {
            let values: Vec<_> =
                (0..n).filter(|&i| sung[i] && group[i] == inside).map(|i| level[i]).collect();
            values.iter().sum::<f32>() / values.len().max(1) as f32
        };
        let score = mean(true) - mean(false) + 0.03 * count as f32;
        if mean(true) > mean(false) * 1.03 && best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, group));
        }
    }
    best.map(|b| b.1)
}

struct Song<'a> {
    frames: &'a [Sound],
    /// Start of every bar, followed by the end of the last one.
    bars: Vec<f32>,
    voice: &'a [u8],
    harmony: &'a Harmony,
}

impl Song<'_> {
    // Mean spectral values between two bars.
    fn stats(&self, a: usize, b: usize) -> [f32; 5] {
        let pos = |i: usize| ((self.bars[i] * FPS) as usize).min(self.frames.len());
        let chunk = &self.frames[pos(a)..pos(b).max(pos(a))];
        Self::measure(chunk)
    }
    fn measure(chunk: &[Sound]) -> [f32; 5] {
        let mut out = [0.; 5];
        for f in chunk {
            for (o, v) in out.iter_mut().zip([
                f.power.sqrt(),
                f.bass.sqrt(),
                (f.power - f.bass).max(0.).sqrt(),
                f.treble,
                f.attack,
            ]) {
                *o += v;
            }
        }
        out.map(|v| v / chunk.len().max(1) as f32)
    }

    // A sparse kick can have far less average attack than the later vocals.
    // Require repeated low-frequency pulses on the grid across two bars.
    fn opening_kicks(&self) -> bool {
        let frame = |i: usize| ((self.bars[i] * FPS) as usize).min(self.frames.len());
        (0..2).all(|bar| {
            let a = frame(bar);
            let len = frame(bar + 1) - a;
            if len < 40 {
                return false;
            }
            let mut hits = 0;
            for k in 0..4 {
                let start = a + k * len / 4;
                let end = a + (k + 1) * len / 4;
                let onset = &self.frames[start.saturating_sub(5)..start + (end - start) / 3];
                let tail = &self.frames[start + (end - start) / 2..end];
                let peak = onset.iter().map(|f| f.bass).fold(0., f32::max);
                let floor = tail.iter().map(|f| f.bass).sum::<f32>() / tail.len() as f32;
                if peak > 0.12 && peak > 4. * floor {
                    hits += 1;
                }
            }
            hits >= 3
        })
    }

    /// Cues on phrase boundaries, labelled by their role in the song.
    fn sections(&self, result: &mut Structure) {
        let bars = self.bars.len() - 1;
        let end = self.bars[bars];
        let mean = self.stats(0, bars);
        let mut edges = vec![0];
        if bars < 6 {
            return;
        }
        let mut delta = vec![0.; bars + 1];
        let phrase;
        {
            let space = match bars {
                48.. => 4,
                16.. => 2,
                _ => 1,
            };

            for (i, d) in delta.iter_mut().enumerate().skip(1).take(bars - 1) {
                let (from, to) = (i.saturating_sub(2), (i + 2).min(bars));
                let (a, b) = (self.stats(from, i), self.stats(i, to));
                *d = (0..5).map(|j| ((a[j] - b[j]) / (mean[j] + 1e-6)).abs().min(2.)).sum::<f32>()
                    / 5.;
                // Favour transitions into or out of a sustained vocal phrase.
                let t = self.bars[i];
                let before = voice::coverage(self.voice, self.bars[from], t);
                let after = voice::coverage(self.voice, t, self.bars[to]);
                *d += 0.45 * (before - after).abs();
            }
            // Harmonic changes can mark a new section even at constant loudness.
            for (i, d) in delta.iter_mut().enumerate().take(bars - 1).skip(1) {
                let diff = self.harmony.change(self.bars[i - 1], self.bars[i], self.bars[i + 1]);
                *d += diff.clamp(0., 1.) * 0.09;
            }
            phrase = phrases(&self.bars[..bars], &delta);
            let worth = |i: usize| {
                delta[i]
                    + match phrase[i] {
                        0 => 0.11,
                        4 => 0.055,
                        _ => 0.,
                    }
            };
            let mut candidates: Vec<_> =
                (space..=bars - space).filter(|&i| delta[i] > 0.095).collect();
            candidates.sort_by(|&a, &b| worth(b).total_cmp(&worth(a)));
            // Reserve a mix-out before the strongest early transitions fill every pad.
            if bars >= 32 {
                let tail = (bars / 4).min(16);
                let outro = candidates.iter().find(|&&i| i >= bars - tail).copied();
                edges
                    .push(outro.unwrap_or(((bars - tail).div_ceil(8) * 8).min((bars - 8) / 8 * 8)));
            }
            // Mixes and presenters have to be out of the way when the singer comes in.
            if let Some(t) = voice::entrance(self.voice) {
                let near = self.bars[..bars].partition_point(|&b| b < t);
                let bar = (near.saturating_sub(1).max(space)..=near.min(bars - space))
                    .filter(|&i| self.bars[i] <= t + voice::HOP_SECONDS)
                    .max_by(|&a, &b| worth(a).total_cmp(&worth(b)));
                edges.extend(bar.filter(|&i| edges.iter().all(|&j| i.abs_diff(j) >= space)));
            }
            for i in candidates {
                if edges.len() >= (bars / 8).clamp(8, 24) {
                    break;
                }
                if edges.iter().all(|&j| i.abs_diff(j) >= space) {
                    edges.push(i);
                }
            }
            // Fill remaining slots in the largest gaps, on 16-bar phrases.
            while bars >= 32 && edges.len() < 8 {
                edges.sort();
                let gap = |i: &usize| {
                    let left = edges.iter().rev().find(|j| *j <= i).unwrap();
                    let right = edges.iter().find(|j| *j >= i).unwrap_or(&bars);
                    ((i - left).min(right - i), right - left)
                };
                let Some(next) =
                    (16..=bars - space).step_by(16).filter(|i| gap(i).0 >= 8).max_by_key(gap)
                else {
                    break;
                };
                edges.push(next);
            }
            if edges.len() == 1 && bars >= 12 {
                edges.push(bars - space * 2);
            }
        }
        edges.sort();
        let until = |i: usize| *edges.get(i + 1).unwrap_or(&bars);
        let metrics: Vec<_> = (0..edges.len()).map(|i| self.stats(edges[i], until(i))).collect();
        let ratios = |i: usize, k: usize| metrics[i][k] / (mean[k] + 1e-6);
        let vocal: Vec<_> = (0..edges.len())
            .map(|i| {
                let stop = if until(i) == bars { end } else { self.bars[until(i)] };
                voice::coverage(self.voice, self.bars[edges[i]], stop)
            })
            .collect();
        let sung: Vec<_> = vocal.iter().map(|&v| v >= voice::SUNG).collect();
        let mut labels: Vec<_> = (0..edges.len())
            .map(|i| {
                let (level, bass) = (ratios(i, 0), ratios(i, 1));
                if i == 0 {
                    SectionKind::Intro
                } else if i == edges.len() - 1 {
                    SectionKind::Outro
                } else if level > 1.08 && bass > 1.02 && level > ratios(i - 1, 0) * 1.14 {
                    // Require repetition before calling a louder vocal a chorus.
                    if sung[i] { SectionKind::Verse } else { SectionKind::Drop }
                } else if sung[i] {
                    SectionKind::Verse
                } else if bass < 0.65 && level < 0.85 {
                    if ratios(i, 3) > 0.55 {
                        SectionKind::Build
                    } else if ratios(i, 2) > 1.0 && ratios(i + 1, 0) > 1.0 {
                        SectionKind::Instrumental
                    } else {
                        SectionKind::Break
                    }
                } else if ratios(i + 1, 0) > level * 1.22 && ratios(i, 4) > 0.85 {
                    SectionKind::Build
                } else {
                    SectionKind::Instrumental
                }
            })
            .collect();
        {
            let harmony = self.harmony;
            let chords: Vec<Vec<_>> = (0..edges.len())
                .map(|i| {
                    (edges[i]..until(i))
                        .map(|b| harmony.chord(self.bars[b], self.bars[b + 1]))
                        .collect()
                })
                .collect();
            let level: Vec<_> = (0..edges.len()).map(|i| ratios(i, 0)).collect();
            // The first and the last cue mark where to mix, not a part of the song.
            let inner = 1..edges.len().max(2) - 1;
            let sung: Vec<_> = (0..edges.len()).map(|i| sung[i] && inner.contains(&i)).collect();
            if let Some(chorus) = choruses(&chords, &level, &sung) {
                for i in 0..edges.len() {
                    if chorus[i] {
                        labels[i] = SectionKind::Chorus;
                    } else if sung[i] {
                        labels[i] = SectionKind::Verse;
                    }
                }
            }
        }
        // A build immediately before a repeated refrain is a likely pre-chorus.
        // A unique contrasting passage between the last refrains is a possible bridge.
        let refrains: Vec<_> = labels
            .iter()
            .enumerate()
            .filter_map(|(i, k)| (*k == SectionKind::Chorus).then_some(i))
            .collect();
        for &i in &refrains {
            if i > 1 && labels[i - 1] == SectionKind::Build && ratios(i - 1, 0) < ratios(i, 0) {
                labels[i - 1] = SectionKind::PreChorus;
            }
        }
        if let [.., prev, last] = refrains.as_slice()
            && last - prev >= 2
        {
            for i in prev + 1..*last {
                if matches!(labels[i], SectionKind::Break | SectionKind::Instrumental)
                    && ratios(i, 1) < 0.75
                    && delta[edges[i]] > 0.2
                {
                    labels[i] = SectionKind::Bridge;
                }
            }
        }
        result.phrases = phrase
            .iter()
            .enumerate()
            .filter(|(_, p)| **p % 4 == 0)
            .map(|(i, _)| self.bars[i])
            .collect();
        // Also consider the first sustained rhythm and a clean lead-in before a vocal.
        let mut points: Vec<_> = edges.iter().copied().zip(labels).collect();
        let early = (1..bars - 2).take_while(|&i| self.bars[i] < 95.);
        if let Some(i) = early.clone().find(|&i| {
            let before = self.stats(i.saturating_sub(2), i);
            let after = self.stats(i, i + 2);
            self.stats(i, i + 1)[1] > mean[1] * 0.7
                && after[1] > mean[1] * 0.8
                && after[1] > before[1] * 1.65
                && after[4] > mean[4] * 0.8
                && after[0] > mean[0] * 0.65
        }) {
            match points.iter_mut().find(|p| p.0 == i) {
                Some((_, kind @ (SectionKind::Intro | SectionKind::Instrumental))) => {
                    *kind = SectionKind::Rhythm
                }
                None => points.push((i, SectionKind::Rhythm)),
                _ => {}
            }
        }
        if let Some(t) = voice::entrance(self.voice) {
            for i in early.filter(|&i| phrase[i] == 0 && (4.0..=18.).contains(&(t - self.bars[i])))
            {
                points.push((i, SectionKind::Instrumental));
            }
        }
        points.sort_by_key(|p| p.0);
        points.dedup_by_key(|p| p.0);
        for (i, mut kind) in points {
            let time = self.bars[i];
            let first = ((time * FPS) as usize).min(self.frames.len());
            let last = (first + 8 * FPS as usize).min(self.frames.len());
            let after = self.stats(i, (i + 3).min(bars));
            // Grid tracking can start at the first kick, well into the file.
            // Compare it against actual audio before the grid, including ambience.
            let before = Self::measure(&self.frames[..first]);
            let soft_intro = (i >= 2 || time >= 8.)
                && (before[0] < after[0] * 0.62
                    || (before[1] < after[1] * 0.38 && before[4] < after[4] * 0.65));
            let pulse =
                after[1] > mean[1] * 0.7 && after[4] > mean[4] * 0.65 && after[0] > mean[0] * 0.55;
            let aligned = phrase[i].is_multiple_of(4);
            let lead_in = pulse
                && phrase[i] == 0
                && result.vocal_in(time).is_some_and(|v| (4.0..=18.).contains(&v));
            let first_pulse = i == 0
                && time >= 8.
                && soft_intro
                && (self.opening_kicks()
                    || pulse
                        && (0..3).all(|j| {
                            let bar = self.stats(j, j + 1);
                            bar[1] > before[1] * 1.8 && bar[4] > mean[4] * 0.55
                        }));
            if first_pulse {
                kind = SectionKind::Rhythm;
                if !aligned {
                    result.phrases.insert(0, time);
                }
            }
            let confidence = if result.spoken_at(time) {
                kind = SectionKind::Speech;
                0.3
            } else if first_pulse {
                0.85
            } else if delta[i] < 0.095 && !lead_in {
                0.2
            } else {
                (delta[i] * 1.5
                    + if lead_in { 0.25 } else { 0. }
                    + if aligned { 0.35 } else { 0. }
                    + if soft_intro { 0.25 } else { 0. })
                .min(1.)
            };
            result.sections.push(Section {
                time,
                kind,
                energy: energy::rate(&self.frames[first..last]),
                soft_intro,
                pulse: pulse || first_pulse,
                phrase: aligned || first_pulse,
                confidence,
                vocal_in: result.vocal_in(time),
                profile: result.profile(time + 0.1),
                ..Default::default()
            });
        }
    }
}

pub(super) fn analyze(
    speech: &[f32],
    pulse: &Pulse,
    sound: &[Sound],
    harmony: &Harmony,
    end: f32,
    cancelled: &impl Fn() -> bool,
) -> Structure {
    let mut result = Structure {
        energy: sound.chunks(4 * FPS as usize).map(energy::rate).collect(),
        ..Default::default()
    };
    let detection = voice::detect(speech, cancelled);
    result.vocals = detection.intervals;
    result.speech = result
        .vocals
        .iter()
        .filter(|v| voice::coverage(&detection.song, v[0], v[1]) < 0.25)
        .copied()
        .collect();
    result.evidence = Some(rustycast_cues::Evidence {
        tempo: pulse.strength,
        bar: pulse.accent,
        voice: detection.confidence,
    });
    result.profiles = sound
        .chunks(2 * FPS as usize)
        .enumerate()
        .map(|(i, frames)| {
            let a = i as f32 * 2.;
            let v = result
                .vocals
                .iter()
                .map(|[start, stop]| (stop.min(a + 2.) - start.max(a)).max(0.) / 2.)
                .sum();
            energy::profile(frames, v)
        })
        .collect();
    if pulse.strength < DOUBTFUL_BPM || !(20.0..=300.).contains(&pulse.bpm) {
        return result;
    }
    let mut bars = pulse.grid.bars(end);
    result.bars = bars.iter().copied().take_while(|t| *t <= 110.).collect();
    bars.push(end);
    Song { frames: sound, bars, voice: &detection.song, harmony }.sections(&mut result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_louder_repeated_sung_progression_marks_the_chorus() {
        let progression = |offset: usize| -> Vec<Chroma> {
            (0..8)
                .map(|i| {
                    let mut chord = [0.; 12];
                    chord[offset + i % 4] = 1.;
                    chord
                })
                .collect()
        };
        let chords = [progression(0), progression(4), progression(8), progression(4)];
        assert_eq!(
            choruses(&chords, &[0.9, 1.2, 0.85, 1.2], &[true; 4]),
            Some(vec![false, true, false, true])
        );
        assert_eq!(choruses(&chords, &[1.; 4], &[true; 4]), None);
    }

    #[test]
    fn the_first_sung_phrase_is_an_entry_even_without_a_change_in_level() {
        let frames =
            vec![
                Sound { density: 0.45, power: 1., bass: 0.25, peak: 2., attack: 1., treble: 0.6 };
                128 * FPS as usize
            ];
        let mut scores = vec![0; 134];
        scores[33..67].fill(255);
        scores[83..100].fill(255);
        let song = Song {
            frames: &frames,
            bars: (0..=64).map(|i| i as f32 * 2.).collect(),
            voice: &scores,
            harmony: &Harmony::new(&[]),
        };
        let mut result =
            Structure { vocals: vec![[31.68, 64.32], [79.68, 96.]], ..Default::default() };
        song.sections(&mut result);
        assert!(result.sections.windows(2).all(|w| w[0].time < w[1].time));
        let verse = result.sections.iter().find(|s| s.kind == SectionKind::Verse).unwrap();
        assert_eq!(verse.time, 32.);
        assert!(verse.phrase && verse.confidence > 0.75);
        assert!(
            result
                .sections
                .iter()
                .any(|s| s.time == 16. && s.vocal_in.unwrap() > 15. && s.confidence >= 0.55)
        );
    }
}

#[cfg(test)]
mod boundaries {
    use super::*;
    #[test]
    fn a_soft_intro_does_not_make_every_later_phrase_a_change() {
        let mut frames =
            vec![
                Sound { density: 0.45, power: 1., bass: 0.5, peak: 2., attack: 1., treble: 0.5 };
                12800
            ];
        for f in &mut frames[..1700] {
            f.power = 0.001;
            f.bass = 0.;
            f.attack = 0.;
        }
        let song = Song {
            frames: &frames,
            voice: &[],
            harmony: &Harmony::new(&[]),
            bars: (0..=64).map(|i| i as f32 * 2.).collect(),
        };
        let mut result = Structure::default();
        song.sections(&mut result);
        assert!(
            result.sections.iter().filter(|s| s.time > 22.).all(|s| s.confidence < 0.55),
            "{:?}",
            result.sections
        );
    }
}

#[test]
fn a_late_first_downbeat_after_an_ambient_opening_is_itself_an_entry() {
    let mut frames =
        vec![
            Sound { density: 0.45, power: 1., bass: 0.5, peak: 2., attack: 1., treble: 0.5 };
            8000
        ];
    for f in &mut frames[..1600] {
        f.power = 0.01;
        f.bass = 0.;
        f.attack = 0.;
    }
    let song = Song {
        frames: &frames,
        voice: &[],
        harmony: &Harmony::new(&[]),
        bars: (8..=40).map(|i| i as f32 * 2.).collect(),
    };
    let mut result = Structure::default();
    song.sections(&mut result);
    assert!(result.sections.iter().any(|s| s.time == 16.
        && s.kind == SectionKind::Rhythm
        && s.soft_intro
        && s.confidence >= 0.75));

    let mut spoken =
        Structure { speech: vec![[15.9, 22.]], vocals: vec![[15.9, 22.]], ..Default::default() };
    song.sections(&mut spoken);
    assert!(
        spoken
            .sections
            .iter()
            .any(|s| s.time == 16. && s.kind == SectionKind::Speech && s.confidence < 0.55)
    );
}

#[test]
fn a_sparse_kick_pattern_is_still_rhythm_before_a_dense_vocal_part() {
    let mut frames =
        vec![
            Sound { density: 0.45, power: 1., bass: 0.5, peak: 2., attack: 1., treble: 0.5 };
            8000
        ];
    for (i, f) in frames[..2000].iter_mut().enumerate() {
        let kick = i >= 1600 && i % 50 < 10;
        f.power = if kick { 4. } else { 0.0001 };
        f.bass = if kick { 3. } else { 0. };
        f.attack = if kick { 1. } else { 0. };
    }
    let song = Song {
        frames: &frames,
        voice: &[],
        harmony: &Harmony::new(&[]),
        bars: (8..=40).map(|i| i as f32 * 2.).collect(),
    };
    let mut result = Structure::default();
    song.sections(&mut result);
    assert_eq!(result.sections[0].kind, SectionKind::Rhythm);
    assert!(result.sections[0].phrase);
}
