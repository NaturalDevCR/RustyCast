//! One transition policy for the live decks and the panel's audition.
use crate::TrackRequest;
use serde::Serialize;
use utoipa::ToSchema;

pub use rustycast_cues::SmartMix;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Clean,
    OnBeat,
    Blend,
    Quick,
}

#[derive(Clone, Copy, Debug)]
pub struct Transition {
    pub kind: TransitionKind,
    pub fade_in: f64,
    pub fade_out: f64,
    pub bass_swap: bool,
    pub stem_vocal: Option<f64>,
    pub stem_bass: bool,
}

pub(crate) const QUICK_START_SECS: f64 = 0.02;

impl TrackRequest {
    pub(crate) fn mix_point(&self) -> Option<f64> {
        if self.smart.is_some_and(|s| s.dry_end)
            && let Some(end) = self.cue_out
        {
            // Only a tiny ramp against clicks. Keep the final hit and its natural tail.
            return Some((end - QUICK_START_SECS).max(self.cue_in));
        }
        self.mix_at
    }

    pub(crate) fn direct_beat(&self, next: &Self) -> bool {
        self.smart.zip(next.smart).is_some_and(|(a, b)| a.direct_beat(b))
    }

    /// The overlap is bounded by both the actual remaining audio and the station limit.
    pub fn transition_to(
        &self,
        next: &Self,
        overlap: f64,
        matched: Option<crate::BeatMatch>,
        swap: bool,
    ) -> Transition {
        self.plan_transition(next, overlap, matched, swap, None)
    }

    /// Predict without loading the samples for every track in the queue.
    pub fn forecast_transition(
        &self,
        next: &Self,
        at: f64,
        overlap: f64,
        matched: Option<crate::BeatMatch>,
        swap: bool,
    ) -> Transition {
        let covered = matched.is_none_or(|m| m.outgoing == 1.)
            && self.outro.as_ref().is_some_and(|o| o.covers_secs(at, overlap));
        self.plan_transition(next, overlap, matched, swap, covered.then_some(at))
    }

    pub(crate) fn plan_transition(
        &self,
        next: &Self,
        overlap: f64,
        matched: Option<crate::BeatMatch>,
        swap: bool,
        stem_at: Option<f64>,
    ) -> Transition {
        use TransitionKind::*;
        let mut plan = Transition {
            kind: Blend,
            fade_in: overlap,
            fade_out: overlap,
            bass_swap: false,
            stem_vocal: None,
            stem_bass: false,
        };
        if self.smart.is_some_and(|a| a.dry_end) {
            plan.kind = Clean;
            plan.fade_in = QUICK_START_SECS;
        } else if let Some(b) = next.smart {
            if self.direct_beat(next) && matched.is_none() {
                // The old recording has already decayed. Clear the remaining tail
                // without filtering the kick that marks the new downbeat.
                plan.kind = OnBeat;
                plan.fade_in = 0.005;
                plan.fade_out = overlap.min(0.35);
            } else if let Some(lead) = b.vocal_in {
                let speed = matched.map_or(1., |m| m.speed);
                // Leave room for the initial consonant, even when stretching.
                // An immediate vocal has no pickup. Use a short smooth handoff.
                let window = (lead / speed - 0.08).max(0.25).min(overlap);
                plan.fade_in = window;
                // A manual or beat-aligned mix may start well before the final
                // fade window. Vocal tail is relative to the actual cue out.
                let until_end = self.cue_out.zip(stem_at).map_or(overlap, |(end, at)| end - at);
                // Without a common beat, two accompaniments only get in each other's way.
                if stem_at.is_some()
                    && matched.is_some()
                    && lead / speed >= crate::stems::MIN_LEAD_SECS
                    && lead / speed < overlap
                    && self
                        .smart
                        .and_then(|m| m.vocal_tail)
                        .is_some_and(|tail| tail + lead / speed < until_end)
                {
                    // Bring the singer in on time, but keep the old accompaniment underneath.
                    plan.stem_vocal = Some(lead / speed);
                } else {
                    plan.fade_out = window;
                }
            }
        } else if self.mix_at.is_some() && matched.is_none() {
            plan.kind = Quick;
            plan.fade_in = QUICK_START_SECS;
        }
        plan.bass_swap = swap && plan.fade_out >= 0.2 && matches!(plan.kind, Blend | Quick);
        plan.stem_bass = plan.bass_swap && stem_at.is_some();
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn song(smart: SmartMix) -> TrackRequest {
        TrackRequest {
            smart: Some(smart),
            crossfade: true,
            mix_at: Some(116.),
            cue_out: Some(120.),
            ..Default::default()
        }
    }

    #[test]
    fn a_fading_ending_can_land_on_a_clean_attack_but_not_a_voice() {
        let a = song(SmartMix { fading_end: true, ..Default::default() });
        let mut b = song(SmartMix { beat_start: true, ..Default::default() });
        let plan = a.transition_to(&b, 4., None, true);
        assert_eq!(plan.kind, TransitionKind::OnBeat);
        assert!(plan.fade_in <= 0.02 && !plan.bass_swap);
        b.smart.as_mut().unwrap().vocal_in = Some(1.5);
        let safe = a.transition_to(&b, 4., None, true);
        assert_eq!(safe.kind, TransitionKind::Blend);
        assert!((1.3..=1.5).contains(&safe.fade_in));
        assert!(safe.fade_out <= 1.5);
    }

    #[test]
    fn an_early_mix_checks_the_vocal_against_the_actual_exit() {
        let a = song(SmartMix { vocal_tail: Some(4.), ..Default::default() });
        let mut b = song(SmartMix { vocal_in: Some(1.5), ..Default::default() });
        let beats = Some(crate::BeatMatch { outgoing: 1., start: 114., secs: 3., speed: 1. });
        let early = a.plan_transition(&b, 3., beats, true, Some(114.));
        assert_eq!(early.stem_vocal, Some(1.5));
        assert!(early.stem_bass);
        assert_eq!(early.fade_out, 3.);
        let late = a.plan_transition(&b, 3., beats, false, Some(117.));
        assert_eq!(late.stem_vocal, None);
        assert!(!late.stem_bass);
        // Without a common beat the old song has to make room, with its voice.
        let clash = a.plan_transition(&b, 3., None, true, Some(114.));
        assert_eq!((clash.stem_vocal, clash.fade_out), (None, clash.fade_in));
        // There has to be time to let the voice go.
        b.smart.as_mut().unwrap().vocal_in = Some(0.5);
        assert_eq!(a.plan_transition(&b, 3., beats, true, Some(114.)).stem_vocal, None);
    }

    #[test]
    fn a_dry_ending_is_heard_before_the_next_downbeat() {
        let mut a = song(SmartMix { dry_end: true, ..Default::default() });
        a.mix_at = Some(119.7);
        let b = song(SmartMix::default());
        let start = a.next_start(110., None, 4.);
        assert!(start.mix.as_secs_f64() >= 9.97);
        let plan = a.transition_to(&b, 0.02, None, true);
        assert_eq!(plan.kind, TransitionKind::Clean);
        assert!(!plan.bass_swap);
    }
}
