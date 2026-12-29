//! Select a start for this transition only. Keep the file and library cues intact.
use crate::{Candidate, Mix, Rules};
use rustycast_cues::{Section, SectionKind};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntryMode {
    #[default]
    Original,
    Conservative,
    Smart,
    Dj,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct EntrySettings {
    pub mode: EntryMode,
    #[schema(maximum = 90)]
    pub max_skip: u8,
    pub soft_intros_only: bool,
    pub follow_energy: bool,
    pub align_phrases: bool,
    pub keep_matching: bool,
    pub avoid_vocals: bool,
    pub learn: bool,
}

impl EntryMode {
    pub fn adaptive(self) -> bool {
        matches!(self, Self::Smart | Self::Dj)
    }
}

impl Default for EntrySettings {
    fn default() -> Self {
        Self {
            mode: EntryMode::Original,
            max_skip: 45,
            soft_intros_only: false,
            follow_energy: true,
            align_phrases: true,
            keep_matching: true,
            avoid_vocals: false,
            learn: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Start {
    pub section: Option<Section>,
    pub skip: f32,
    pub mix: Mix,
}

fn overlap(a: Mix, vocal_in: Option<f32>, fade: f32) -> bool {
    a.vocal_tail.zip(vocal_in).is_some_and(|(tail, lead)| tail + lead < fade)
}

pub(crate) fn vocal_clash(r: &Rules, a: Mix, b: Mix) -> bool {
    let cfg = r.dj.entry;
    a.continuous
        && cfg.mode != EntryMode::Original
        && cfg.avoid_vocals
        && overlap(a, b.vocal_in, fade(r, a))
}

fn fade(r: &Rules, a: Mix) -> f32 {
    if r.dj.entry.mode.adaptive() && a.dry_end {
        return 0.;
    }
    a.overlap.unwrap_or(r.crossfade).min(r.crossfade).max(0.)
}

pub(crate) fn choose(r: &Rules, a: Mix, c: &Candidate) -> Start {
    let cfg = r.dj.entry;
    let original = Start { mix: c.mix, ..Default::default() };
    let fade = fade(r, a);
    if cfg.mode == EntryMode::Original
        || r.crossfade <= 0.
        || (fade <= 0. && !a.dry_end)
        || c.mix.evidence.is_some_and(|e| e.tempo < 0.17 || (cfg.align_phrases && e.bar < 0.3))
        || !a.continuous
        || c.entries.is_empty()
        || !c.mix.reliable_beats
        || cfg.max_skip == 0
    {
        return original;
    }
    let Some(initial) = c.mix.energy_start else { return original };
    let Some(target) = a.energy_end.or_else(|| (!cfg.follow_energy).then_some(initial)) else {
        return original;
    };
    // Balance the immediate attack against the longer window after it.
    let local = |energy, p: Option<rustycast_cues::Profile>| {
        p.map_or(energy, |p| 0.55 * energy + 0.45 * p.energy)
    };
    let initial = local(initial, c.mix.opening);
    let target = local(target, a.exit);
    let difference = |energy: f32| if cfg.follow_energy { (target - energy).abs() } else { 0. };
    let texture = |profile| {
        if cfg.follow_energy { a.exit.zip(profile).map_or(0., |(x, y)| x.distance(y)) } else { 0. }
    };
    let gap = difference(initial) + texture(c.mix.opening);
    let clash = vocal_clash(r, a, c.mix);
    if cfg.follow_energy && cfg.keep_matching && gap <= 1.5 && !clash {
        return original;
    }
    let mut best = original;
    let mut score = gap + if clash { 5. } else { 0. };
    if !cfg.follow_energy || !cfg.keep_matching {
        score += 1.5;
    }
    for mut point in c.entries.iter().copied() {
        let pickup = point.kind == SectionKind::LeadIn;
        let sung = matches!(
            point.kind,
            SectionKind::Verse | SectionKind::Chorus | SectionKind::PreChorus | SectionKind::LeadIn
        );
        if sung && !point.manual && c.mix.evidence.is_some_and(|e| e.voice < 0.58) {
            continue;
        }
        // Prefer the downbeat that leaves just enough space for the outgoing fade.
        let offset = point.vocal_in.unwrap_or_default() - fade;
        if pickup
            && (!(-0.45..=2.1).contains(&offset)
                || cfg.mode == EntryMode::Conservative && !point.soft_intro)
        {
            continue;
        }

        let skip = point.time - c.mix.start;
        if !(4.0..=f32::from(cfg.max_skip)).contains(&skip)
            || skip > c.seconds * 0.45
            || c.seconds - skip < 20.
            || c.mix.mix_at.is_some_and(|m| m - skip < 12.)
            || point.confidence < 0.55
            || (cfg.align_phrases && !point.phrase)
            || matches!(
                point.kind,
                SectionKind::Speech
                    | SectionKind::Intro
                    | SectionKind::Break
                    | SectionKind::Bridge
                    | SectionKind::Outro
            )
            || (cfg.soft_intros_only && !point.soft_intro)
            // A direct vocal on top of the outgoing voice is worse than keeping
            // the intro. The strict setting also excludes smaller overlaps.
            || (overlap(a, point.vocal_in, fade)
                && (cfg.avoid_vocals || cfg.mode.adaptive() &&
                    point.vocal_in.is_some_and(|v| v<fade*0.5)))
        {
            continue;
        }
        // Never jump over an already sung line just to reach a louder chorus.
        if c.mix.first_line.or(c.mix.vocal_in).is_some_and(|v| skip > v + 0.01) {
            continue;
        }
        let diff = difference(local(point.energy, point.profile)) + texture(point.profile);
        let confidence = c.mix.evidence.map_or(point.confidence, |e| {
            let voice = if sung && !point.manual { e.voice } else { 1. };
            let bar = if cfg.align_phrases { e.bar } else { 1. };
            (point.confidence * 0.45 + e.tempo * 0.2 + bar * 0.15 + voice * 0.2
                - diff.min(5.) * 0.04)
                .clamp(0., 1.)
        });
        if confidence < 0.5 {
            continue;
        }
        point.transition = Some(confidence);
        let penalty = match cfg.mode {
            EntryMode::Original => unreachable!(),
            EntryMode::Conservative => {
                if !point.soft_intro
                    || skip < 12.
                    || point.energy - initial < 2.0
                    || point.confidence < 0.75
                {
                    continue;
                }
                1.0
            }
            EntryMode::Smart => {
                if !point.soft_intro && !point.pulse && !sung {
                    continue;
                } else {
                    0.55
                }
            }
            EntryMode::Dj => {
                if point.pulse {
                    0.0
                } else {
                    1.25
                }
            }
        };
        let beat_start = point.pulse
            && point.phrase
            && point.confidence >= 0.75
            && matches!(point.kind, SectionKind::Rhythm | SectionKind::Drop | SectionKind::LeadIn);
        // Compare the handoff as well as the energy at the cue. A word
        // starting at the cue would be lost under a sustained loud ending.
        if cfg.mode.adaptive()
            && fade > 0.5
            && !a.fading_end
            && a.exit.is_some_and(|p| p.level >= 0.72)
            && point.vocal_in.is_some_and(|v| v < 0.25)
        {
            continue;
        }
        let clean_attack = cfg.mode.adaptive()
            && a.smart().direct_beat(rustycast_cues::SmartMix {
                beat_start,
                vocal_in: point.vocal_in.map(f64::from),
                ..Default::default()
            });
        let timing = if clean_attack {
            -0.75
        } else if pickup {
            offset.abs() * 0.75 - 0.8
        } else if sung && point.vocal_in.is_some_and(|v| v < fade * 0.5) {
            0.55
        } else {
            0.
        };
        let value = diff + penalty + (1. - confidence) * 0.5 + skip / 180. + timing;
        if value < score {
            score = value;
            let mut mix = c.mix;
            mix.energy_start = Some(point.energy);
            mix.opening = point.profile;
            mix.beat_start = beat_start;
            mix.mix_at = mix.mix_at.map(|m| m - skip);
            mix.vocal_in = point.vocal_in;
            mix.first_line = mix.first_line.map(|t| (t - skip).max(0.));
            mix.start = point.time;
            best = Start { section: Some(point), skip, mix };
        }
    }
    best
}
