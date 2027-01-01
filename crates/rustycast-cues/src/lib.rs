//! Musical positions are absolute seconds in the source file, before trimming.
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum BeatMode {
    Conservative,
    #[default]
    Smart,
    Dj,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    Speech,
    LeadIn,
    PreChorus,
    Bridge,
    #[default]
    Intro,
    Instrumental,
    Rhythm,
    Build,
    Verse,
    Chorus,
    Break,
    Drop,
    Outro,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ToSchema, Default)]
pub struct Section {
    #[serde(default)]
    pub manual: bool,
    #[serde(default)]
    pub profile: Option<Profile>,
    #[serde(default)]
    pub transition: Option<f32>,
    pub time: f32,
    pub kind: SectionKind,
    /// Energy during the first few bars here, on the same scale as the whole song.
    pub energy: f32,
    /// A sustained change from a quiet or bass-light introduction.
    pub soft_intro: bool,
    pub pulse: bool,
    pub phrase: bool,
    /// Confidence in the boundary, not the semantic label.
    pub confidence: f32,
    /// Seconds until likely vocals, relative to this point.
    pub vocal_in: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Structure {
    pub speech: Vec<[f32; 2]>,
    pub profiles: Vec<Profile>,
    pub evidence: Option<Evidence>,
    pub bars: Vec<f32>,
    pub marks: Vec<Mark>,
    pub deep: bool,
    pub cached: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub separator: Option<Separator>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stems: Option<bool>,
    pub available: bool,
    pub processing: bool,
    pub failed: bool,
    pub sections: Vec<Section>,
    /// Starts of four-bar groups, including near the exit.
    pub phrases: Vec<f32>,
    /// Energy per four seconds from the beginning of the file.
    pub energy: Vec<f32>,
    /// Estimated voice activity as half-open time intervals.
    pub vocals: Vec<[f32; 2]>,
}

impl Structure {
    /// Protect sung lines even if a short spoken tag came first. For overlap
    /// detection every voice still counts, including the tag.
    pub fn first_line(&self, at: f32) -> Option<f32> {
        self.vocals
            .iter()
            .copied()
            .filter(|v| v[1] > at)
            .find(|&[a, b]| {
                b - a > 4.
                    || !self.speech.iter().any(|[x, y]| y.min(b) - x.max(a) >= (b - a) * 0.8)
                    || self.marks.iter().any(|m| {
                        matches!(m.kind, Some(SectionKind::Verse | SectionKind::Chorus))
                            && (a..b).contains(&m.time)
                    })
            })
            .map(|v| (v[0] - at).max(0.))
            .or_else(|| self.vocal_in(at))
    }

    pub fn spoken_at(&self, time: f32) -> bool {
        self.speech.iter().any(|v| v[0] <= time + 1. && v[1] > time)
    }

    pub fn vocal_in(&self, at: f32) -> Option<f32> {
        self.vocals.iter().find(|v| v[1] > at).map(|v| (v[0] - at).max(0.))
    }
}

/// Two-second measurements. Each dimension is relative to this recording (0..1),
/// except for movement (-1..1) and the calibrated energy (1..10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Profile {
    pub energy: f32,
    pub rhythm: f32,
    pub bass: f32,
    pub voice: f32,
    pub density: f32,
    pub level: f32,
    pub movement: f32,
}
impl Profile {
    pub fn distance(self, b: Self) -> f32 {
        (self.rhythm - b.rhythm).abs() * 0.8
            + (self.bass - b.bass).abs() * 0.6
            + (self.density - b.density).abs() * 0.4
            + (self.level - b.level).abs() * 0.7
            + (self.movement - b.movement).abs() * 0.25
            + (self.voice - b.voice).abs() * 0.25
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Evidence {
    pub tempo: f32,
    pub bar: f32,
    pub voice: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Mark {
    pub time: f32,
    /// No label means the proposed entry should never be used.
    pub kind: Option<SectionKind>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Separator {
    #[default]
    Demucs,
    Small,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Deep {
    #[serde(default)]
    pub separator: Separator,
    #[serde(default)]
    pub stem_digest: Option<String>,
    pub vocals: Vec<[f32; 2]>,
    pub sections: Vec<Mark>,
    pub bars: Vec<f32>,
}

impl Structure {
    pub fn profile(&self, t: f32) -> Option<Profile> {
        self.profiles.get((t.max(0.) / 2.) as usize).copied()
    }
    pub fn rejected(&self, t: f32) -> bool {
        self.marks.iter().any(|m| m.kind.is_none() && (m.time - t).abs() < 0.75)
    }
    fn make(&self, t: f32, kind: SectionKind, manual: bool) -> Section {
        let p = self.profile(t + 0.1);
        let energy = p
            .map(|p| p.energy)
            .or_else(|| self.energy.get((t / 4.) as usize).copied())
            .unwrap_or(1.);
        let soft_intro = self.profiles.first().is_some_and(|f| energy - f.energy >= 2.);
        Section {
            time: t,
            kind,
            energy,
            soft_intro,
            pulse: p.is_some_and(|p| p.rhythm > 0.22 && p.bass > 0.12),
            phrase: self.phrases.iter().any(|b| (b - t).abs() < 0.55),
            confidence: if manual { 1. } else { 0.85 },
            vocal_in: self.vocal_in(t),
            manual,
            profile: p,
            ..Default::default()
        }
    }

    /// Overlay model output without discarding the fast detector's measurements.
    pub fn apply_deep(&mut self, model: &Deep) {
        self.deep = true;
        self.vocals.clone_from(&model.vocals);
        for (i, p) in self.profiles.iter_mut().enumerate() {
            let t = i as f32 * 2.;
            p.voice = self
                .vocals
                .iter()
                .map(|[a, b]| (b.min(t + 2.) - a.max(t)).max(0.) * 0.5)
                .sum::<f32>()
                .min(1.);
        }
        if !model.bars.is_empty() {
            // A second model can corroborate the beat grid. Playback still uses the native grid.
            if let Some(e) = self.evidence.as_mut() {
                let agree = self
                    .bars
                    .iter()
                    .filter(|b| model.bars.iter().any(|a| (*a - **b).abs() < 0.10))
                    .count() as f32
                    / self.bars.len().max(1) as f32;
                if agree > 0.8 {
                    e.bar = e.bar.max(agree);
                } else if agree < 0.3 {
                    e.bar *= 0.5;
                }
            }
        }
        if let Some(e) = self.evidence.as_mut() {
            e.voice = if self.vocals.is_empty() { 0. } else { 0.9 };
        }
        self.sections.retain(|s| s.kind == SectionKind::Rhythm);
        for mark in &model.sections {
            if let Some(k) = mark.kind {
                self.sections.retain(|s| (s.time - mark.time).abs() > 0.35);
                let mut section = self.make(mark.time, k, false);
                if self.spoken_at(mark.time) {
                    section.kind = SectionKind::Speech;
                    section.confidence = 0.3;
                }
                self.sections.push(section);
            }
        }
    }

    /// Corrections live separately from the analysis. Undo replays the remaining edits.
    pub fn apply_marks(&mut self) {
        for i in 0..self.marks.len() {
            let Mark { time, kind } = self.marks[i];
            self.sections.retain(|s| (s.time - time).abs() >= 0.75);
            let Some(kind) = kind else { continue };
            if matches!(kind, SectionKind::Verse | SectionKind::Chorus) {
                if let Some(span) =
                    self.vocals.iter_mut().find(|v| (v[0] - time).abs() < 1.5 && v[1] > time)
                {
                    span[0] = time;
                } else if !self.vocals.iter().any(|v| v[0] <= time && time < v[1]) {
                    self.vocals.push([time, time + 0.5]);
                }
                self.vocals.sort_by(|a, b| a[0].total_cmp(&b[0]));
            }
            self.sections.push(self.make(time, kind, true));
        }
        self.sections.sort_by(|a, b| a.time.total_cmp(&b.time));
        for i in 0..self.sections.len() {
            let time = self.sections[i].time;
            self.sections[i].vocal_in = self.vocal_in(time);
        }
    }

    /// Generate possible pickups on real downbeats. The planner selects one once
    /// the outgoing song's overlap is known. No fixed lead-in is written to disk.
    pub fn add_pickups(&mut self, from: f32) {
        let Some(offset) = self.first_line(from) else { return };
        let vocal = from + offset;
        let Some(verse) = self
            .sections
            .iter()
            .find(|s| {
                matches!(s.kind, SectionKind::Verse | SectionKind::Chorus)
                    && (s.time - vocal).abs() < 2.0
                    && s.confidence >= 0.55
            })
            .copied()
        else {
            return;
        };
        for &t in &self.bars {
            if !(0.5..=18.).contains(&(vocal - t)) || self.rejected(t) || t <= from {
                continue;
            }
            let mut point = self.make(t, SectionKind::LeadIn, false);
            if point.vocal_in.is_some_and(|v| t + v < vocal - 0.1) {
                continue;
            }
            point.confidence = verse.confidence;
            point.phrase = verse.phrase;
            point.soft_intro = verse.soft_intro;
            self.sections.push(point);
        }
    }
}
#[test]
fn corrections_replace_estimates_without_changing_the_source() {
    let mut map =
        Structure { vocals: vec![[32., 40.]], energy: vec![7.; 12], ..Default::default() };
    map.marks =
        vec![Mark { time: 31.6, kind: Some(SectionKind::Verse) }, Mark { time: 18., kind: None }];
    map.apply_marks();
    assert_eq!(map.sections[0].time, 31.6);
    assert_eq!(map.vocals[0][0], 31.6);
    assert!(map.sections[0].manual);
    assert!(map.rejected(18.2));
    assert!(!map.rejected(19.5));
}

#[test]
fn an_isolated_speech_tag_cannot_be_promoted_to_a_verse_by_the_second_model() {
    let mut map = Structure { speech: vec![[20., 28.]], ..Default::default() };
    let model = Deep {
        separator: Default::default(),
        stem_digest: None,
        vocals: vec![[20.2, 28.]],
        sections: vec![Mark { time: 20.21, kind: Some(SectionKind::Verse) }],
        bars: vec![18., 20.],
    };
    map.apply_deep(&model);
    assert_eq!(map.sections[0].kind, SectionKind::Speech);
    assert!(map.sections[0].confidence < 0.55);
}

#[test]
fn a_short_spoken_tag_does_not_mask_the_first_verse_or_allow_cutting_it() {
    let mut map = Structure {
        bars: vec![4., 8., 28., 30.],
        speech: vec![[3., 6.]],
        vocals: vec![[3., 6.], [32., 50.]],
        marks: vec![Mark { time: 32., kind: Some(SectionKind::Verse) }],
        ..Default::default()
    };
    map.apply_marks();
    map.add_pickups(0.);
    assert_eq!(map.vocal_in(0.), Some(3.));
    assert!(map.sections.iter().any(|s| s.kind == SectionKind::LeadIn && s.time == 28.));
    assert!(!map.sections.iter().any(|s| s.kind == SectionKind::LeadIn && s.time == 4.));
}

/// Cues that affect both the choice of entry and the live mix.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SmartMix {
    pub dry_end: bool,
    pub fading_end: bool,
    pub beat_start: bool,
    pub overlap: Option<f64>,
    pub vocal_in: Option<f64>,
    pub vocal_tail: Option<f64>,
}

impl SmartMix {
    /// A direct downbeat needs a verified decay, no outgoing vocal in the
    /// overlap, and space after the attack before another voice starts.
    pub fn direct_beat(self, next: Self) -> bool {
        self.fading_end
            && self.vocal_tail.is_none_or(|t| t >= self.overlap.unwrap_or(0.))
            && next.beat_start
            && next.vocal_in.is_none_or(|v| v >= 2.)
    }
}
