//! The music collection: files on disk and what the database knows about them.

mod analyze;
mod files;
mod scan;
mod upload;

pub use analyze::analyze_tracks;
pub use files::*;
pub use scan::{import, media_available, watch};
pub use upload::*;
