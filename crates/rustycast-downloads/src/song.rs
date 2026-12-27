//! What is known about a song before it is in the library.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::link::Source;

/// Longest song that is downloaded, in seconds.
pub const LONGEST: f64 = 4.0 * 3600.0;
/// Most songs that are taken from one link.
pub const MOST: usize = 2000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Song {
    pub source: Source,
    /// Identifies the song within its source.
    pub id: String,
    pub url: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub year: Option<i32>,
    /// In seconds.
    #[serde(default)]
    pub duration: Option<f64>,
    /// Address of a picture.
    #[serde(default)]
    pub artwork: Option<String>,
    /// Title and artist come from a catalogue of music, not from the name of a video.
    #[serde(default)]
    pub exact: bool,
    /// How many songs its site names within it, by chapters or times in the description. 0 for a
    /// single song.
    #[serde(default)]
    pub parts: usize,
}

/// What a link leads to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    /// Of the album or playlist. Empty for a song or a search.
    pub title: String,
    pub songs: Vec<Song>,
    /// Live streams and what is too long.
    pub left_out: usize,
    /// How many there are, if that is known.
    pub total: Option<usize>,
    /// There are more, or could be, than those that were read.
    pub cut: bool,
}

/// Words that say something about a video and nothing about the song.
const NOISE: [&str; 34] = [
    "official",
    "oficial",
    "officiel",
    "officielle",
    "offizielles",
    "ufficiale",
    "music",
    "musical",
    "video",
    "vídeo",
    "videoclip",
    "clip",
    "audio",
    "lyric",
    "lyrics",
    "letra",
    "letras",
    "visualizer",
    "visualiser",
    "visualizador",
    "hd",
    "hq",
    "uhd",
    "4k",
    "8k",
    "1080p",
    "720p",
    "mv",
    "m/v",
    "full",
    "original",
    "con",
    "with",
    "new",
];
/// Of these there has to be at least one: "(Original)" or "(New)" can belong to a title.
const TELLING: [&str; 22] = [
    "video",
    "vídeo",
    "videoclip",
    "clip",
    "audio",
    "lyric",
    "lyrics",
    "letra",
    "letras",
    "visualizer",
    "visualiser",
    "visualizador",
    "hd",
    "hq",
    "uhd",
    "4k",
    "8k",
    "1080p",
    "720p",
    "mv",
    "m/v",
    "official",
];

pub(crate) fn is_noise(text: &str) -> bool {
    let text = text.to_lowercase();
    let words: Vec<&str> = text.split_whitespace().collect();
    words.iter().all(|w| NOISE.contains(w)) && words.iter().any(|w| TELLING.contains(w))
}

/// Takes out what is in brackets if it is only about the video.
fn without_noise(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut rest = title;
    while let Some(start) = rest.find(['(', '[', '【']) {
        let open = rest[start..].chars().next().expect("found");
        let close = match open {
            '(' => ')',
            '[' => ']',
            _ => '】',
        };
        let inside = start + open.len_utf8();
        let Some(len) = rest[inside..].find(close) else { break };
        let end = inside + len + close.len_utf8();
        out.push_str(&rest[..start]);
        if !is_noise(&rest[inside..inside + len]) {
            out.push_str(&rest[start..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    let parts: Vec<&str> = out.split('|').map(str::trim).filter(|p| !p.is_empty()).collect();
    let kept: Vec<&str> = parts.iter().copied().filter(|p| !is_noise(p)).collect();
    let text = if kept.is_empty() { title.trim().to_owned() } else { kept.join(" | ") };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only letters and digits, for comparing.
fn key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The artist behind a channel.
fn of_channel(channel: &str) -> &str {
    let name = channel.trim();
    let name = name.strip_suffix(" - Topic").unwrap_or(name);
    name.strip_suffix("VEVO").filter(|n| !n.is_empty()).unwrap_or(name).trim()
}

/// Artist and title from the name of a video, usually `Artist - Title (Official Video)`.
pub fn split(name: &str, channel: &str) -> (String, String) {
    let channel = of_channel(channel);
    let name = without_noise(name);
    let parts = [" - ", " – ", " — ", " ― "]
        .iter()
        .filter_map(|separator| Some((name.find(separator)?, separator.len())))
        .min()
        .map(|(at, len)| (name[..at].trim(), name[at + len..].trim()));
    match parts {
        Some((a, b)) if !a.is_empty() && !b.is_empty() => {
            let (first, second, owner) = (key(a), key(b), key(channel));
            // Some write it the other way round. The channel tells.
            let swapped = !owner.is_empty()
                && second.starts_with(&owner)
                && !first.contains(&owner)
                && !owner.contains(&first);
            let (artist, title) = if swapped { (b, a) } else { (a, b) };
            (artist.to_owned(), title.to_owned())
        }
        _ => (channel.to_owned(), name),
    }
}

/// Until the site tells the title: the last part of the address.
pub fn from_address(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    let last = path.rsplit('/').find(|p| !p.starts_with("s-")).unwrap_or(path);
    let text = last.replace(['-', '_'], " ");
    let mut letters = text.trim().chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => last.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_videos_are_split() {
        for (name, channel, artist, title) in [
            (
                "Daft Punk - Get Lucky (Official Audio) ft. Pharrell Williams",
                "Daft Punk",
                "Daft Punk",
                "Get Lucky ft. Pharrell Williams",
            ),
            (
                "BELLAKEO (Video Oficial) - Peso Pluma, Anitta",
                "Peso Pluma",
                "Peso Pluma, Anitta",
                "BELLAKEO",
            ),
            ("Arcángel - FN8 ( Video Lyric )", "Arcangel", "Arcángel", "FN8"),
            ("Get Lucky", "Daft Punk - Topic", "Daft Punk", "Get Lucky"),
            ("Song [4K] [Official Music Video] | Official Video", "BandVEVO", "Band", "Song"),
            ("Band – Song (Live at Wembley)", "Fan", "Band", "Song (Live at Wembley)"),
            ("Band - Song (Original Mix)", "Label", "Band", "Song (Original Mix)"),
            ("Band - Video Killed the Radio Star", "Band", "Band", "Video Killed the Radio Star"),
            ("Official Video", "Band", "Band", "Official Video"),
            ("Song (unclosed", "", "", "Song (unclosed"),
            ("A-ha - Take On Me", "a-ha", "A-ha", "Take On Me"),
        ] {
            assert_eq!(split(name, channel), (artist.into(), title.into()), "{name}");
        }
    }

    #[test]
    fn an_address_gives_a_name_for_now() {
        for (url, name) in [
            ("https://soundcloud.com/the-band/world-on-fire-1", "World on fire 1"),
            ("https://soundcloud.com/the-band/secret_song/s-AbC?x=1", "Secret song"),
            ("https://example.com/", "Example.com"),
        ] {
            assert_eq!(from_address(url), name);
        }
    }
}
