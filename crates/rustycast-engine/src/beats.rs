//! Decides whether the beats of two songs can be matched, and how.

use rustycast_media::{Energy, Grid, MusicalKey};

use crate::stretch::Glide;
use crate::{BeatMode, TrackRequest};
use rustycast_cues::Profile;
use std::sync::Arc;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BeatOutcome {
    Aligned,
    SharedTempo,
    Grid,
    Key,
    Energy,
    Tempo,
    Timing,
    Vocals,
    Ending,
    Late,
}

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
    /// Two-second source windows, including any corrected voice analysis.
    pub profiles: Arc<[Profile]>,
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
    /// Speed reached by the outgoing deck at the first shared beat.
    pub outgoing: f64,
    /// Position in the file of the song before, in seconds.
    pub start: f64,
    /// Length of the mix.
    pub secs: f64,
    /// Speed of the new song during the mix. 1.02 is two percent faster.
    pub speed: f64,
}

pub(crate) const RAMP: f64 = 20.;

impl BeatMatch {
    /// The integral of the linear ramp is the source distance it covers.
    pub fn ramp_start(self) -> f64 {
        self.start - RAMP * (1. + self.outgoing) / 2.
    }

    /// Remaining wall time even when the live position is partway through the ramp.
    pub fn starts_in(self, position: f64) -> f64 {
        if self.outgoing == 1. {
            return (self.start - position).max(0.);
        }
        let x = position - self.ramp_start();
        if x <= 0. {
            return RAMP - x;
        }
        // Invert x = t + (speed - 1) * t² / (2 * RAMP).
        let elapsed = 2. * x / (1. + (1. + 2. * (self.outgoing - 1.) * x / RAMP).sqrt());
        (RAMP - elapsed).max(0.)
    }

    pub fn outcome(self) -> BeatOutcome {
        if self.outgoing == 1. { BeatOutcome::Aligned } else { BeatOutcome::SharedTempo }
    }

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
    plan_beats(before, next, crossfade).ok()
}

#[derive(PartialEq)]
enum Texture {
    Unknown,
    Percussion,
    Instrumental,
}

fn texture(profiles: &[Profile], start: f64, end: f64) -> Texture {
    let range = (start / 2.).floor() as usize..(end / 2.).ceil() as usize;
    let Some(w) = profiles.get(range) else { return Texture::Unknown };
    if w.is_empty() || w.iter().any(|p| p.voice > 0.04 || p.level < 0.2) {
        return Texture::Unknown;
    }
    // Require a sustained rhythmic attack with little spectral occupancy.
    if w.iter().all(|p| p.rhythm >= 0.45 && p.density <= 0.32 && p.bass >= 0.12) {
        Texture::Percussion
    } else {
        Texture::Instrumental
    }
}

pub fn plan_beats(
    before: &TrackRequest,
    next: &TrackRequest,
    crossfade: f64,
) -> Result<BeatMatch, BeatOutcome> {
    use BeatOutcome::*;
    if !before.crossfade
        || !next.crossfade
        || before.smart.is_some_and(|a| a.dry_end)
        || before.direct_beat(next)
    {
        return Err(Ending);
    }
    let (old, new) = before.beats.as_ref().zip(next.beats.as_ref()).ok_or(Grid)?;
    let compatible = old.key.compatible().contains(&new.key);
    let extended = next.beat_mode != BeatMode::Conservative;
    if !compatible && (!extended || old.profiles.is_empty() || new.profiles.is_empty()) {
        return Err(Key);
    }
    if old.energy.zip(new.energy).is_some_and(|(a, b)| !b.follows(&a)) {
        return Err(Energy);
    }
    let end = before.cue_out.ok_or(Timing)?;
    let bars = old.bars && new.bars;
    let near = place(before, crossfade).ok_or(Timing)?;
    let (from, to) = (near - MAX_SHIFT, (near + crossfade + MAX_SHIFT).min(end));
    let times = |grid: &rustycast_media::Grid, from: f64, to: f64, bars: bool| -> Vec<f64> {
        grid.beats_between(from, to as f32)
            .into_iter()
            .filter(|b| b.first || !bars)
            .map(|b| f64::from(b.time))
            .collect()
    };
    let old_grid = &old.grid;
    let new_grid = &new.grid;
    let beat = period(&times(old_grid, from, to, false)).ok_or(Grid)?;
    let count = (crossfade / beat).round();
    if count < MIN_BEATS {
        return Err(Timing);
    }
    let mut reason = Timing;
    // Always try the original length, bar preference and single-deck speed first.
    // Only search other exits and shorter musical units after that attempt fails.
    let shorter = [32., 16., 8., 4.].into_iter().filter(|&n| extended && n < count);
    for n in std::iter::once(count).chain(shorter) {
        let span = n * beat;
        let target = place(before, span).ok_or(Timing)?;
        let Some(own) = period(&times(new_grid, next.cue_in, next.cue_in + span * 1.1, false))
        else {
            reason = Grid;
            continue;
        };
        let ratio = [0.5, 1.0, 2.0]
            .map(|octave| own * octave / beat)
            .into_iter()
            .min_by(|a, b| (a - 1.).abs().total_cmp(&(b - 1.).abs()))
            .unwrap();
        let outgoing = if (ratio - 1.).abs() <= MAX_CHANGE {
            1.
        } else if extended {
            2. / (1. + ratio)
        } else {
            return Err(Tempo);
        };
        let speed = ratio * outgoing;
        if (speed - 1.).abs().max((outgoing - 1.).abs()) > MAX_CHANGE {
            reason = Tempo;
            continue;
        }
        let secs = span / outgoing;
        let Some(&first) = times(new_grid, next.cue_in, next.cue_in + span, bars).first() else {
            reason = Grid;
            continue;
        };
        let lead = (first - next.cue_in) / speed;
        let aligned = bars
            && old.mix_at.is_none()
            && new.phrases.iter().any(|&p| (f64::from(p) - first).abs() <= APART);
        let preference = |t: f64| {
            let phrase = aligned
                && old.phrases.iter().any(|&p| (f64::from(p) - t - lead * outgoing).abs() <= APART);
            (t - target).abs() + if aligned && !phrase { MAX_SHIFT + 1. } else { 0. }
        };
        let mut starts: Vec<_> = times(
            old_grid,
            before.cue_in.max(target - MAX_SHIFT - 0.01),
            (target + MAX_SHIFT + lead * outgoing + 0.01).min(end),
            bars,
        )
        .into_iter()
        .map(|b| b - lead * outgoing)
        .filter(|s| {
            *s >= before.cue_in && s + span <= end + 0.05 && (s - target).abs() <= MAX_SHIFT
        })
        .collect();
        starts.sort_by(|a, b| preference(*a).total_cmp(&preference(*b)));
        if !extended {
            starts.truncate(1);
        }
        for start in starts {
            let plan = BeatMatch { start, secs, speed, outgoing };
            if outgoing != 1. && plan.ramp_start() < before.cue_in {
                reason = Timing;
                continue;
            }
            if let Some((a, b)) = before.smart.zip(next.smart)
                && let Some((tail, lead)) = a.vocal_tail.zip(b.vocal_in)
                && start + lead / speed * outgoing < end - tail
                && lead / speed < secs
                && !(outgoing == 1.
                    && lead / speed >= crate::stems::MIN_LEAD_SECS
                    && before.outro.as_ref().is_some_and(|o| o.covers_secs(start, secs)))
            {
                reason = Vocals;
                continue;
            }
            if !compatible {
                use Texture::*;
                let pair = (
                    texture(&old.profiles, start, start + span),
                    texture(&new.profiles, next.cue_in, next.cue_in + secs * speed),
                );
                if !matches!(pair, (Percussion, Percussion))
                    && !(secs <= 4.1
                        && matches!(pair, (Percussion, Instrumental) | (Instrumental, Percussion)))
                {
                    reason = Key;
                    continue;
                }
            }
            // Compare the two grids on the listener's clock.
            let a: Vec<_> = times(old_grid, start, start + span, false)
                .into_iter()
                .map(|t| if outgoing == 1. { t } else { start + (t - start) / outgoing })
                .collect();
            let b: Vec<_> = times(new_grid, next.cue_in, next.cue_in + secs * speed, false)
                .into_iter()
                .map(|b| start + (b - next.cue_in) / speed)
                .collect();
            let (few, many) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
            let mut checked = 0;
            let fits = few
                .iter()
                .filter(|&&t| {
                    t > start + APART && t < start + secs - APART && t >= start + lead - APART
                })
                .all(|t| {
                    checked += 1;
                    many.iter().any(|m| (m - t).abs() <= APART)
                });
            if fits && checked >= 2 {
                return Ok(plan);
            }
            reason = Grid;
        }
    }
    Err(reason)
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
            profiles: Default::default(),
            phrases: vec![],
            grid: Grid::new(vec![Anchor { time: offset, bpm }]),
            bars: true,
            key: key("8A"),
            energy: None,
            mix_at: None,
        };
        TrackRequest {
            beat_mode: BeatMode::Conservative,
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
    fn smart_preserves_existing_matches_and_limits_both_decks() {
        let a = song(120., 0.3);
        for bpm in [60., 115., 120., 124., 250.] {
            let b = song(bpm, 0.1);
            let original = beat_match(&a, &b, 8.).unwrap();
            for mode in [BeatMode::Smart, BeatMode::Dj] {
                let b = TrackRequest { beat_mode: mode, ..b.clone() };
                assert_eq!(beat_match(&a, &b, 8.), Some(original));
            }
        }
        let smart = |bpm| TrackRequest { beat_mode: BeatMode::Smart, ..song(bpm, 0.1) };
        for bpm in [110., 132., 66., 264.] {
            let m = plan_beats(&a, &smart(bpm), 8.).unwrap();
            assert_eq!(m.outcome(), BeatOutcome::SharedTempo);
            assert!((m.outgoing - 1.).abs() <= MAX_CHANGE && (m.speed - 1.).abs() <= MAX_CHANGE);
            assert!((m.outgoing + m.speed - 2.).abs() < 1e-6);
            for t in [0., 5., 15., 20.] {
                let position = m.ramp_start() + crate::stretch::exit_source(t, m.outgoing);
                assert!((m.starts_in(position) - (RAMP - t)).abs() < 1e-6);
            }
        }
        assert_eq!(plan_beats(&a, &smart(140.), 8.), Err(BeatOutcome::Tempo));
    }

    #[test]
    fn conflicting_keys_need_a_verified_percussive_window() {
        let drums =
            Profile { rhythm: 0.7, level: 0.6, bass: 0.3, density: 0.15, ..Default::default() };
        let tune = Profile { density: 0.7, ..drums };
        let song_with = |k, p| {
            let smart = TrackRequest { beat_mode: BeatMode::Smart, ..song(120., 0.) };
            change(smart, |b| {
                b.key = key(k);
                b.profiles = vec![p; 100].into();
            })
        };
        let a = song_with("8A", drums);
        let b = song_with("2B", tune);
        assert_eq!(plan_beats(&a, &b, 8.).unwrap().secs, 4.);
        assert_eq!(plan_beats(&a, &song_with("2B", drums), 8.).unwrap().secs, 8.);
        assert_eq!(plan_beats(&song_with("8A", tune), &b, 8.), Err(BeatOutcome::Key));
        let vocal = song_with("2B", Profile { voice: 0.5, ..drums });
        assert_eq!(plan_beats(&a, &vocal, 8.), Err(BeatOutcome::Key));
        assert!(
            beat_match(&a, &TrackRequest { beat_mode: BeatMode::Conservative, ..b }, 8.).is_none()
        );
    }

    #[test]
    fn another_bar_can_avoid_overlapping_voices() {
        let mut a = song(120., 0.);
        let mut b = song(120., 0.);
        a.smart = Some(crate::SmartMix { vocal_tail: Some(15.), ..Default::default() });
        b.smart = Some(crate::SmartMix { vocal_in: Some(1.), ..Default::default() });
        assert_eq!(plan_beats(&a, &b, 8.), Err(BeatOutcome::Vocals));
        b.beat_mode = BeatMode::Smart;
        assert_eq!(plan_beats(&a, &b, 8.).unwrap().start, 184.);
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
