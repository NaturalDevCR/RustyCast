//! Musical positions are absolute seconds in the source file, before trimming.
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Section {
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
pub struct Structure {
    pub sections: Vec<Section>,
    /// Starts of four-bar groups, including near the exit.
    pub phrases: Vec<f32>,
    /// Energy per four seconds from the beginning of the file.
    pub energy: Vec<f32>,
    /// Estimated voice activity as half-open time intervals.
    pub vocals: Vec<[f32; 2]>,
}

impl Structure {
    pub fn vocal_in(&self, at: f32) -> Option<f32> {
        self.vocals.iter().find(|v| v[1] > at).map(|v| (v[0] - at).max(0.))
    }
}
