//! Why a song could not be downloaded.

use std::path::Path;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::ToolError;
use crate::link::LinkError;
use crate::process::ProcessError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// Worth another attempt.
    Network,
    /// The site wants no more requests for a while.
    Blocked,
    /// Only for people with an account, or of a certain age.
    NeedsLogin,
    /// Private, deleted, or not for this country.
    Unavailable,
    /// yt-dlp does not understand the site any more.
    Extractor,
    /// RustyCast does not understand Spotify or Deezer any more.
    Outdated,
    /// Nothing on YouTube is certainly this song.
    NoMatch,
    /// Something is missing in the file.
    Damaged,
    /// A live stream, or longer than 4 hours.
    TooLong,
    DiskFull,
    /// Too little memory, at least right now.
    Memory,
    /// Something else on this machine.
    Internal,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct Failure {
    pub kind: FailureKind,
    /// For people, in English. Without paths and cookies.
    pub message: String,
}

impl Failure {
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
}

/// What yt-dlp says, in lower case, and what it means. The first that fits counts.
const MEANINGS: &[(FailureKind, &[&str])] = &[
    (FailureKind::DiskFull, &["no space left on device", "disk quota exceeded"]),
    (
        FailureKind::Blocked,
        &[
            "not a bot",
            "http error 429",
            "too many requests",
            "rate-limited",
            "rate limited",
            "try again later",
        ],
    ),
    (
        FailureKind::Unavailable,
        &[
            "private video",
            "video is private",
            "playlist is private",
            "has been removed",
            "has been terminated",
            "video unavailable",
            "video is unavailable",
            "video is not available",
            "is no longer available",
            "in your country",
            "geo restrict",
            "geo-restrict",
            "from your location",
            "does not exist",
            "http error 404",
            "http error 410",
            "drm protect",
            "premieres in",
            "live event will begin",
            "unsupported url",
            "is not a valid url",
        ],
    ),
    (
        FailureKind::NeedsLogin,
        &[
            "confirm your age",
            "age-restricted",
            "inappropriate for some users",
            "members-only",
            "join this channel",
            "login required",
            "log in",
            "logged-in",
            "registered users",
            "http error 401",
            "--cookies",
        ],
    ),
    (
        FailureKind::Network,
        &[
            "timed out",
            "timeout",
            "unable to connect",
            "failed to resolve",
            "name resolution",
            "name or service not known",
            "nodename nor servname",
            "connection reset",
            "connection refused",
            "connection aborted",
            "connection broken",
            "network is unreachable",
            "no route to host",
            "remote end closed",
            "incompleteread",
            "incomplete read",
            "more expected",
            "http error 500",
            "http error 502",
            "http error 503",
            "http error 504",
            "certificate verify failed",
            "unexpected_eof",
        ],
    ),
];

/// What a failed run of yt-dlp means, from its last error.
pub(crate) fn classify(stderr: &str) -> FailureKind {
    let errors: Vec<&str> = stderr.lines().filter(|l| l.starts_with("ERROR")).collect();
    let line = match errors.last() {
        Some(line) => line,
        None => stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default(),
    };
    let line = line.to_lowercase().replace('’', "'");
    MEANINGS
        .iter()
        .find(|(_, texts)| texts.iter().any(|t| line.contains(t)))
        .map_or(FailureKind::Extractor, |(kind, _)| *kind)
}

/// The end of a message of yt-dlp without what only concerns this server: paths, and the parameters
/// of addresses, which can hold its own.
pub(crate) fn tidy(message: &str, folders: &[&Path]) -> String {
    let mut text = message.trim().to_owned();
    for folder in folders {
        text = text.replace(&*folder.to_string_lossy(), "…");
    }
    let words: Vec<String> = text
        .trim_start_matches("ERROR: ")
        .split_whitespace()
        .map(|word| match word.split_once('?') {
            Some((address, _)) if word.contains("://") => format!("{address}?…"),
            _ => word.to_owned(),
        })
        .collect();
    let text = words.join(" ");
    match text.char_indices().nth(500) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

impl From<ToolError> for Failure {
    fn from(e: ToolError) -> Self {
        let kind = match e {
            ToolError::Memory(_) | ToolError::Killed => FailureKind::Memory,
            ToolError::DiskFull | ToolError::NoRoom { .. } => FailureKind::DiskFull,
            ToolError::Cancelled => FailureKind::Cancelled,
            ToolError::TimedOut | ToolError::Download(_) => FailureKind::Network,
            _ => FailureKind::Internal,
        };
        Self::new(kind, e.to_string())
    }
}

impl From<LinkError> for Failure {
    fn from(e: LinkError) -> Self {
        Self::new(FailureKind::Unavailable, e.to_string())
    }
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        ToolError::from(e).into()
    }
}

/// For programs other than yt-dlp.
impl From<ProcessError> for Failure {
    fn from(e: ProcessError) -> Self {
        match e {
            ProcessError::Failed { ref stderr, .. }
                if classify(stderr) == FailureKind::DiskFull =>
            {
                Self::new(FailureKind::DiskFull, "the disk is full")
            }
            ProcessError::Failed { .. } | ProcessError::TooMuch => {
                Self::new(FailureKind::Damaged, tidy(&e.to_string(), &[]))
            }
            e => ToolError::from(e).into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_of_yt_dlp_are_understood() {
        use FailureKind::*;
        for (message, kind) in [
            ("ERROR: [youtube] aaaaaaaaaaa: This video is unavailable", Unavailable),
            (
                "ERROR: [youtube] x: Private video. Sign in if you've been granted access to this video. Use --cookies-from-browser or --cookies for the authentication.",
                Unavailable,
            ),
            (
                "ERROR: [youtube] x: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.",
                Blocked,
            ),
            (
                "ERROR: [youtube] x: Video unavailable. This content isn't available, try again later. Your account has been rate-limited",
                Blocked,
            ),
            (
                "ERROR: [youtube] x: Sign in to confirm your age. This video may be inappropriate for some users.",
                NeedsLogin,
            ),
            (
                "ERROR: [youtube] x: Join this channel to get access to members-only content like this video",
                NeedsLogin,
            ),
            (
                "ERROR: [soundcloud] a/b: Unable to download JSON metadata: HTTP Error 404: Not Found (caused by <HTTPError 404: Not Found>)",
                Unavailable,
            ),
            (
                "ERROR: [youtube] x: Unable to download API page: HTTP Error 429: Too Many Requests",
                Blocked,
            ),
            ("ERROR: Unable to download video: [Errno 28] No space left on device", DiskFull),
            (
                "ERROR: [youtube] x: Unable to download webpage: <urlopen error [Errno -3] Temporary failure in name resolution>",
                Network,
            ),
            ("ERROR: unable to download video data: HTTP Error 403: Forbidden", Extractor),
            (
                "ERROR: [youtube] x: Requested format is not available. Use --list-formats",
                Extractor,
            ),
            (
                "ERROR: [youtube] x: The uploader has not made this video available in your country",
                Unavailable,
            ),
            ("Traceback (most recent call last):\nKeyError: 'x'", Extractor),
            ("", Extractor),
        ] {
            assert_eq!(classify(message), kind, "{message}");
        }
        // Warnings before it do not count, and neither do those after.
        let text = "WARNING: HTTP Error 429\nERROR: Video unavailable\nWARNING: timed out\n";
        assert_eq!(classify(text), Unavailable);
    }

    #[test]
    fn messages_tell_nothing_about_the_server() {
        let message =
            "ERROR: Unable to open /data/x/audio.webm from https://a.test/v?ip=1.2.3.4&k=1";
        let tidy = tidy(message, &[Path::new("/data/x")]);
        assert_eq!(tidy, "Unable to open …/audio.webm from https://a.test/v?…");
        assert_eq!(super::tidy(&"é".repeat(600), &[]).chars().count(), 501);
    }
}
