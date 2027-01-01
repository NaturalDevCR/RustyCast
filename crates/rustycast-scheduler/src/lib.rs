//! Decides what a station plays next.
//!
//! Everything here is a function of its inputs: the rules, what has been played, the clock and a
//! seed. There is no I/O, so a whole week can be simulated in a test, and the upcoming queue shown
//! in the panel is simply the same decision made ahead of time on a copy.

mod entry;
mod keys;
pub use entry::{EntryMode, EntrySettings};
mod planner;
mod rules;
mod sequence;
pub use sequence::Selection;
mod time;

pub use keys::{artist_key, artist_keys, simplify, title_key};
pub use planner::{
    Decision, Forecast, Inputs, Pick, Planner, Played, Reason, Relaxed, Source, State, TrackFacts,
};
pub use rules::{
    AutoDj, BeatPlanner, Candidate, Clockwheel, ClockwheelStep, EnergyCurve, Mix, Order, Playlist,
    PlaylistKind, Rules, Separation, StepContent, Tags, same_mood,
};
pub use time::{TimeOfDay, Window, is_active};
