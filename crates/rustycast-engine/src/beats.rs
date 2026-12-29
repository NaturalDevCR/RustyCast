//! Decides whether the beats of two songs can be matched, and how.

use rustycast_media::{Energy, Grid, MusicalKey};

use crate::TrackRequest;
use crate::stretch::Glide;

/// A song that comes in changes its speed by 6 % at most.
const MAX_CHANGE: f64 = 0.06;
/// Beats further apart than this are heard as two.
const APART: f64 = 0.025;
/// A shorter mix has nothing to match.
const MIN_BEATS: f64 = 4.0;
/// How far the beats may move a mix from its place, in seconds.
const MAX_SHIFT: f64 = 4.0;
/// How long the new song takes to return to its own speed.
const BACK_SECS: f64 = 20.0;

/// What has to be known about a song to match its beats. Only for songs with a reliable beat.
#[derive(Clone, Debug, PartialEq)]
pub struct Beats {
    /// Estimated phrase boundaries, in source seconds. Empty when alignment is off.
    pub phrases: Vec<f32>,
    pub grid: Grid,
    /// Whether the first beat of every bar is known.
    pub bars: bool,
    pub key: MusicalKey,
    pub energy: Option<Energy>,
    /// A mix point that somebody has set. There the mix begins, while it ends at an automatic one.
    pub mix_at: Option<f64>,
}

/// How a song comes in with its beats on those of the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatMatch {
    /// Position in the file of the song before, in seconds.
    pub start: f64,
    /// Length of the mix.
    pub secs: f64,
    /// Speed of the new song during the mix. 1.02 is two percent faster.
    pub speed: f64,
}

impl BeatMatch {
    pub(crate) fn glide(&self) -> Glide {
        Glide { speed: self.speed, hold: self.secs, back: BACK_SECS }
    }
}

/// Mean distance of beats.
fn period(beats: &[f64]) -> Option<f64> {
    (beats.len() > 1).then(|| (beats[beats.len() - 1] - beats[0]) / (beats.len() - 1) as f64)
}

/// Where a mix should begin, before looking at the beats.
fn place(track: &TrackRequest, secs: f64) -> Option<f64> {
    let automatic = || Some(track.mix_at?.min(track.cue_out?) - secs);
    track.beats.as_ref()?.mix_at.or_else(automatic)
}

/// The earliest place in `track` where a mix with matched beats can begin.
pub(crate) fn earliest(track: &TrackRequest, crossfade: f64) -> Option<f64> {
    Some(place(track, crossfade)? - MAX_SHIFT)
}

/// `None` means that the usual crossfade is better.
pub fn beat_match(before: &TrackRequest, next: &TrackRequest, crossfade: f64) -> Option<BeatMatch> {
    if !before.crossfade
        || !next.crossfade
        || before.smart.is_some_and(|a| a.dry_end)
        || before.direct_beat(next)
    {
        return None;
    }
    let (old, new) = (before.beats.as_ref()?, next.beats.as_ref()?);
    if !old.key.compatible().contains(&new.key) {
        return None;
    }
    // A quiet start under a full band is no mix, even with the same beat.
    if old.energy.zip(new.energy).is_some_and(|(old, new)| !new.follows(&old)) {
        return None;
    }
    let end = before.cue_out?;
    let bars = old.bars && new.bars;
    let times = |grid: &Grid, from: f64, to: f64, bars: bool| -> Vec<f64> {
        let beats = grid.beats(to as f32).into_iter().filter(|b| b.first || !bars);
        beats.map(|b| b.time as f64).filter(|t| *t >= from).collect()
    };

    // Around the place where the mix should be.
    let near = place(before, crossfade)?;
    let (from, to) = (near - MAX_SHIFT, (near + crossfade + MAX_SHIFT).min(end));
    let beat = period(&times(&old.grid, from, to, false))?;
    let count = (crossfade / beat).round();
    let secs = count * beat;
    if count < MIN_BEATS {
        return None;
    }
    let target = place(before, secs)?;

    // Half and double the tempo have beats in common, too.
    let own = period(&times(&new.grid, next.cue_in, next.cue_in + secs * 1.1, false))?;
    let speed = [0.5, 1.0, 2.0]
        .map(|octave| own * octave / beat)
        .into_iter()
        .min_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs()))?;
    if (speed - 1.0).abs() > MAX_CHANGE {
        return None;
    }

    // The first beat of the new song meets the beat that keeps the start closest to its place.
    let first = *times(&new.grid, next.cue_in, next.cue_in + secs, bars).first()?;
    let lead = (first - next.cue_in) / speed;
    // When both tracks have a trustworthy phrase, prefer its first beat over
    // a closer bar. Stay inside the usual timing tolerance and honour manual exits.
    let aligned = bars
        && old.mix_at.is_none()
        && new.phrases.iter().any(|&p| (f64::from(p) - first).abs() <= APART);
    let preference = |t: f64| {
        let phrase =
            aligned && old.phrases.iter().any(|&p| (f64::from(p) - t - lead).abs() <= APART);
        (t - target).abs() + if aligned && !phrase { MAX_SHIFT + 1. } else { 0. }
    };
    let start = times(&old.grid, before.cue_in, end, bars)
        .into_iter()
        .map(|b| b - lead)
        .filter(|s| *s >= before.cue_in && s + secs <= end + 0.05)
        .filter(|s| (s - target).abs() <= MAX_SHIFT)
        .min_by(|a, b| preference(*a).total_cmp(&preference(*b)))?;

    // Moving the overlap earlier can reintroduce a vocal clash despite the
    // scheduler's choice of an instrumental pickup.
    if let Some((a, b)) = before.smart.zip(next.smart)
        && let Some((tail, lead)) = a.vocal_tail.zip(b.vocal_in)
        && start + lead / speed < end - tail
        && lead / speed < secs
    {
        return None;
    }
    // A tempo that changes meanwhile would pull the beats apart.
    let old = times(&old.grid, start, start + secs, false);
    let new: Vec<f64> = times(&new.grid, next.cue_in, next.cue_in + secs * speed, false)
        .into_iter()
        .map(|b| start + (b - next.cue_in) / speed)
        .collect();
    let (few, many) = if old.len() <= new.len() { (&old, &new) } else { (&new, &old) };
    // Beats at the edges may have their partner outside of the mix.
    let inside = |t: &&f64| **t > start + APART && **t < start + secs - APART;
    let meets = |t: &f64| many.iter().any(|m| (m - t).abs() <= APART);
    let within: Vec<&f64> =
        few.iter().filter(inside).filter(|t| **t >= start + lead - APART).collect();
    (within.len() >= 2 && within.into_iter().all(meets)).then_some(BeatMatch { start, secs, speed })
}

#[cfg(test)]
mod tests {
    use rustycast_media::Anchor;

    use super::*;

    fn key(code: &str) -> MusicalKey {
        MusicalKey::parse(code).unwrap()
    }

    /// 200 seconds with an automatic mix point at 190.
    fn song(bpm: f32, offset: f32) -> TrackRequest {
        let beats = Beats {
            phrases: vec![],
            grid: Grid::new(vec![Anchor { time: offset, bpm }]),
            bars: true,
            key: key("8A"),
            energy: None,
            mix_at: None,
        };
        TrackRequest {
            cue_out: Some(200.0),
            mix_at: Some(190.0),
            crossfade: true,
            beats: Some(beats),
            ..Default::default()
        }
    }

    fn change(mut track: TrackRequest, f: impl FnOnce(&mut Beats)) -> TrackRequest {
        f(track.beats.as_mut().unwrap());
        track
    }

    #[test]
    fn a_phrase_beats_a_nearer_bar_unless_the_exit_is_manual() {
        let a = change(song(120., 0.), |b| b.phrases = vec![184.]);
        let mut b = change(song(120., 0.), |b| b.phrases = vec![16.]);
        b.cue_in = 16.;
        assert_eq!(beat_match(&a, &b, 8.).unwrap().start, 184.);
        let manual = change(a, |b| b.mix_at = Some(182.));
        assert_eq!(beat_match(&manual, &b, 8.).unwrap().start, 182.);
    }

    #[test]
    fn first_beats_of_bars_meet() {
        let (a, b) = (song(120.0, 0.3), song(124.0, 1.0));
        let m = beat_match(&a, &b, 8.0).unwrap();
        assert!((m.speed - 120.0 / 124.0).abs() < 1e-6, "{m:?}");
        assert!((m.secs - 8.0).abs() < 1e-6);
        // It ends near the automatic mix point.
        assert!((m.start + m.secs - 190.0).abs() <= 1.01, "{m:?}");
        let meeting = m.start + 1.0 / m.speed;
        let bar = (meeting - 0.3) / 2.0;
        assert!((bar - bar.round()).abs() < 1e-3, "{m:?}");

        // Without bars, any beat will do.
        let m = beat_match(&a, &change(b.clone(), |b| b.bars = false), 8.0).unwrap();
        assert!((m.start + m.secs - 190.0).abs() <= 0.26, "{m:?}");
        // It begins where somebody said.
        let by_hand = change(a, |a| a.mix_at = Some(150.0));
        let m = beat_match(&by_hand, &b, 8.0).unwrap();
        assert!((m.start - 150.0).abs() <= 1.01, "{m:?}");
        assert_eq!(earliest(&by_hand, 8.0), Some(146.0));
    }

    #[test]
    fn half_and_double_the_tempo_match() {
        for (bpm, speed) in [(62.0, 60.0 / 62.0), (236.0, 240.0 / 236.0)] {
            let m = beat_match(&song(120.0, 0.0), &song(bpm, 0.5), 8.0).unwrap();
            assert!((m.speed - speed).abs() < 1e-6, "{bpm}: {m:?}");
        }
    }

    #[test]
    fn in_doubt_there_is_a_usual_crossfade() {
        let (a, b) = (song(120.0, 0.0), song(122.0, 0.0));
        assert!(beat_match(&a, &b, 8.0).is_some());
        assert!(beat_match(&a, &b, 1.5).is_none(), "less than a bar");
        assert!(beat_match(&a, &b, 0.0).is_none());
        assert!(beat_match(&a, &song(128.0, 0.0), 8.0).is_none(), "too fast");
        assert!(beat_match(&a, &song(112.0, 0.0), 8.0).is_none(), "too slow");
        let other = change(b.clone(), |b| b.key = key("2B"));
        assert!(beat_match(&a, &other, 8.0).is_none(), "the keys clash");
        let energy = |start, end| Some(Energy { whole: 5.0, start, end });
        let ends = change(a.clone(), |a| a.energy = energy(3.0, 8.0));
        let calm = change(b.clone(), |b| b.energy = energy(4.0, 8.0));
        assert!(beat_match(&ends, &calm, 8.0).is_none(), "it begins too calm");
        assert!(beat_match(&calm, &ends, 8.0).is_none());
        assert!(beat_match(&a, &calm, 8.0).is_some(), "nobody knows");
        let full = change(b.clone(), |b| b.energy = energy(6.0, 3.0));
        assert!(beat_match(&ends, &full, 8.0).is_some());
        let jingle = TrackRequest { crossfade: false, ..b.clone() };
        assert!(beat_match(&a, &jingle, 8.0).is_none() && beat_match(&jingle, &a, 8.0).is_none());
        let unknown = TrackRequest { beats: None, ..b.clone() };
        assert!(beat_match(&a, &unknown, 8.0).is_none() && beat_match(&unknown, &a, 8.0).is_none());
        let none = change(b.clone(), |b| b.grid = Grid::default());
        assert!(beat_match(&a, &none, 8.0).is_none() && beat_match(&none, &a, 8.0).is_none());
        // Somebody plays freely.
        let bars =
            (0..100).map(|i| Anchor { time: i as f32 * 2.0 + (i % 3) as f32 * 0.06, bpm: 120.0 });
        let free = change(b.clone(), |b| b.grid = Grid::new(bars.collect()));
        assert!(beat_match(&a, &free, 8.0).is_none() && beat_match(&free, &a, 8.0).is_none());
        // The beat begins only after a long introduction.
        let late = change(b, |b| b.grid = Grid::steady(122.0, 30.0));
        assert!(beat_match(&a, &late, 8.0).is_none());
    }

    #[test]
    fn a_mix_fits_into_the_song() {
        let b = song(120.0, 0.0);
        for end in [6.0, 9.0, 15.0, 190.2] {
            let a =
                TrackRequest { cue_out: Some(end), mix_at: Some(end - 0.3), ..song(120.0, 0.0) };
            if let Some(m) = beat_match(&a, &b, 8.0) {
                assert!(m.start >= 0.0 && m.start + m.secs <= end + 0.05, "{end}: {m:?}");
            }
        }
        // Not six seconds before the place that somebody has chosen.
        let late = change(song(120.0, 0.0), |a| a.mix_at = Some(198.0));
        assert!(beat_match(&late, &b, 8.0).is_none());
    }
}
