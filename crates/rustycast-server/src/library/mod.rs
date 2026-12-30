//! The music collection: files on disk and what the database knows about them.

mod analyze;
mod comments;
pub(crate) mod deep;
mod files;
mod progress;
mod scan;
mod upload;

pub use analyze::analyze_tracks;
pub use comments::*;
pub use files::*;
pub use progress::{AnalysisProgress, AnalysisStatus, report_analysis};
pub use scan::{import, media_available, watch};
pub use upload::*;
