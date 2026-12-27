//! Finds, installs and runs the programs that download music. Knows nothing about HTTP or the
//! database of the server.

pub mod archive;
pub mod check;
pub mod convert;
pub mod cookies;
pub mod deezer;
pub mod failure;
#[cfg(feature = "fake")]
#[doc(hidden)]
pub mod fake;
pub mod link;
pub mod matching;
pub mod memory;
pub mod naming;
pub mod process;
pub mod release;
pub mod song;
pub mod split;
pub mod spotify;
pub mod tools;
pub mod web;
pub mod ytdlp;
pub mod ytmusic;

/// Why a tool could not be installed or used.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("the download failed: {0}")]
    Download(String),
    #[error("the downloaded file is damaged")]
    Checksum,
    #[error("the archive is not as expected: {0}")]
    Archive(String),
    #[error("the disk is full")]
    DiskFull,
    /// Known before anything was written. In bytes.
    #[error("there is too little disk space: {} MB have to be free, and there are {} MB", needed >> 20, free >> 20)]
    NoRoom { needed: u64, free: u64 },
    #[error("the data folder does not allow programs to run")]
    NotExecutable,
    #[error("the test failed: {0}")]
    Test(String),
    #[error("a program took too long")]
    TimedOut,
    #[error("the system stopped a program, perhaps because there is not enough memory")]
    Killed,
    #[error("there is not enough memory: {0}")]
    Memory(String),
    #[error("this platform is not supported")]
    Unsupported,
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Io(std::io::Error),
}

impl ToolError {
    /// Stable identifier, translated in the panel.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Download(_) => "download",
            Self::Checksum => "checksum",
            Self::Archive(_) => "archive",
            Self::DiskFull => "disk_full",
            Self::NoRoom { .. } => "disk_full",
            Self::NotExecutable => "not_executable",
            Self::Test(_) => "test",
            Self::TimedOut => "timeout",
            Self::Killed => "killed",
            Self::Memory(_) => "memory",
            Self::Unsupported => "unsupported",
            Self::Cancelled => "cancelled",
            Self::Io(_) => "io",
        }
    }

    /// Whether a check that ended like this found a tool that does not work. Everything else has to
    /// do with the machine or the moment, and is no reason to replace the tool.
    pub fn is_damage(&self) -> bool {
        matches!(self, Self::Test(_))
    }
}

impl From<std::io::Error> for ToolError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        match e.kind() {
            K::StorageFull | K::QuotaExceeded => Self::DiskFull,
            _ => Self::Io(e),
        }
    }
}

impl From<process::ProcessError> for ToolError {
    fn from(e: process::ProcessError) -> Self {
        use process::ProcessError as P;
        match e {
            P::Start(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Self::NotExecutable,
            P::Start(e) => Self::Io(e),
            P::Wait(e) => Self::Io(e),
            P::Cancelled => Self::Cancelled,
            P::TimedOut => Self::TimedOut,
            P::Killed => Self::Killed,
            P::Memory(left) => Self::Memory(memory::ended_with(left)),
            e => Self::Test(e.to_string()),
        }
    }
}
