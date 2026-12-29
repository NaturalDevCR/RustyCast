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
        && overlap(a, b.vocal_in, r.crossfade)
}

pub(crate) fn choose(r: &Rules, a: Mix, c: &Candidate) -> Start {
    let cfg = r.dj.entry;
    let original = Start { mix: c.mix, ..Default::default() };
    if cfg.mode == EntryMode::Original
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
    let difference = |energy: f32| if cfg.follow_energy { (target - energy).abs() } else { 0. };
    let gap = difference(initial);
    let clash = vocal_clash(r, a, c.mix);
    if cfg.follow_energy && cfg.keep_matching && gap <= 1.5 && !clash {
        return original;
    }
    let mut best = original;
    let mut score = gap + if clash { 5. } else { 0. };
    if !cfg.follow_energy || !cfg.keep_matching {
        score += 1.5;
    }
    for &point in c.entries.iter() {
        let skip = point.time - c.mix.start;
        if !(4.0..=f32::from(cfg.max_skip)).contains(&skip)
            || skip > c.seconds * 0.45
            || c.seconds - skip < 20.
            || c.mix.mix_at.is_some_and(|m| m - skip < 12.)
            || point.confidence < 0.55
            || (cfg.align_phrases && !point.phrase)
            || matches!(point.kind, SectionKind::Intro | SectionKind::Break | SectionKind::Outro)
            || (cfg.soft_intros_only && !point.soft_intro)
            || (cfg.avoid_vocals && overlap(a, point.vocal_in, r.crossfade))
        {
            continue;
        }
        // Never jump over an already sung line just to reach a louder chorus.
        if c.mix.vocal_in.is_some_and(|v| skip > v + 1.0) {
            continue;
        }
        let diff = difference(point.energy);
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
                if !point.soft_intro && !point.pulse && point.kind != SectionKind::Verse {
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
        let value = diff + penalty + (1. - point.confidence) * 0.5 + skip / 180.;
        if value < score {
            score = value;
            let mut mix = c.mix;
            mix.energy_start = Some(point.energy);
            mix.mix_at = mix.mix_at.map(|m| m - skip);
            mix.vocal_in = point.vocal_in;
            mix.start = point.time;
            best = Start { section: Some(point), skip, mix };
        }
    }
    best
}
