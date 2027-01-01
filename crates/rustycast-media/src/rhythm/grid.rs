//! Beat positions for a steady or a changing tempo.

/// From `time` on, beats follow at `bpm`. Every anchor is the first beat of a bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub time: f32,
    pub bpm: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    pub time: f32,
    /// First beat of a bar.
    pub first: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid(Vec<Anchor>);
impl Grid {
    pub fn new(anchors: Vec<Anchor>) -> Self {
        Self(anchors)
    }
    pub fn steady(bpm: f32, offset: f32) -> Self {
        Self(vec![Anchor { time: offset, bpm }])
    }
    pub fn anchors(&self) -> &[Anchor] {
        &self.0
    }
    pub fn start(&self) -> f32 {
        self.0.first().map_or(0., |a| a.time)
    }

    /// Every beat from the first anchor up to `end`.
    pub fn beats(&self, end: f32) -> Vec<Beat> {
        self.beats_between(f64::NEG_INFINITY, end)
    }

    /// Like filtering beats(end), but skip complete bars before a transition.
    pub fn beats_between(&self, start: f64, end: f32) -> Vec<Beat> {
        let mut out = vec![];
        for (i, a) in self.0.iter().enumerate() {
            let period = 60. / a.bpm as f64;
            // The next anchor takes over from the nearest beat.
            let limit = self
                .0
                .get(i + 1)
                .map_or(end as f64, |b| (b.time as f64 - period * 0.5).min(end as f64));
            let first = (((start - a.time as f64) / period) as usize).saturating_sub(1);
            for k in first.. {
                let time = a.time as f64 + k as f64 * period;
                if time >= limit {
                    break;
                }
                if f64::from(time as f32) >= start {
                    out.push(Beat { time: time as f32, first: k % 4 == 0 });
                }
            }
        }
        out
    }

    /// First beats of every bar up to `end`.
    pub fn bars(&self, end: f32) -> Vec<f32> {
        let beats = self.beats(end);
        beats.iter().filter(|b| b.first).map(|b| b.time).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steady_grid_has_four_beats_per_bar() {
        let g = Grid::steady(120., 0.25);
        let beats = g.beats(4.5);
        assert_eq!(beats.len(), 9);
        assert_eq!(beats[8], Beat { time: 4.25, first: true });
        assert_eq!(g.bars(4.5), [0.25, 2.25, 4.25]);
    }

    #[test]
    fn a_new_anchor_restarts_the_bar_and_changes_the_tempo() {
        // Two beats at 120, a short bar, then 100 BPM.
        let g = Grid::new(vec![Anchor { time: 0., bpm: 120. }, Anchor { time: 3., bpm: 100. }]);
        let times: Vec<_> = g.beats(5.).iter().map(|b| b.time).collect();
        assert_eq!(times, [0., 0.5, 1., 1.5, 2., 2.5, 3., 3.6, 4.2, 4.8]);
        assert_eq!(g.bars(5.), [0., 2., 3.]);
    }
}
