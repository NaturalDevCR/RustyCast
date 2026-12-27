//! Finds a song of a catalogue among what a search on YouTube gives.

use crate::song::{Song, is_noise};
use rustycast_scheduler::simplify;

/// Differences up to this many seconds are usual between two copies of the same recording.
const SAFE: f64 = 10.0;
/// Up to here, people can decide.
const POSSIBLE: f64 = 30.0;
/// How many people get to choose from.
const CHOICES: usize = 5;

/// Words that make another recording of a song, and what kind that is.
const VERSIONS: [(&str, &str); 28] = [
    ("live", "live"),
    ("en vivo", "live"),
    ("en directo", "live"),
    ("ao vivo", "live"),
    ("en concierto", "live"),
    ("unplugged", "live"),
    ("remix", "remix"),
    ("rmx", "remix"),
    ("bootleg", "remix"),
    ("mashup", "remix"),
    ("rework", "remix"),
    ("acoustic", "acoustic"),
    ("acustico", "acoustic"),
    ("acustica", "acoustic"),
    ("instrumental", "instrumental"),
    ("karaoke", "karaoke"),
    ("cover", "cover"),
    ("tribute", "cover"),
    ("sped up", "fast"),
    ("speed up", "fast"),
    ("nightcore", "fast"),
    ("slowed", "slow"),
    ("reverb", "slow"),
    ("demo", "demo"),
    ("extended", "extended"),
    ("8d", "8d"),
    ("bass boosted", "bass"),
    ("a cappella", "voice"),
];
/// Remarks that say nothing about which recording it is.
const REMARKS: [&str; 17] = [
    "remaster",
    "remastered",
    "album version",
    "single version",
    "original version",
    "original mix",
    "radio edit",
    "radio version",
    "bonus track",
    "deluxe",
    "explicit",
    "clean",
    "mono",
    "stereo",
    "from",
    "soundtrack",
    "single",
];
const GUESTS: [&str; 5] = ["feat", "ft", "featuring", "with", "con"];

/// A title in parts: the song, what kind of recording it is, and other remarks.
#[derive(Debug, PartialEq)]
pub struct Title {
    song: String,
    versions: Vec<&'static str>,
    /// Of whom the remix is, or where it was played.
    details: String,
}

/// Whether some words are in a text, as whole words.
fn has(text: &str, words: &str) -> bool {
    format!(" {text} ").contains(&format!(" {words} "))
}

fn versions(text: &str) -> Vec<&'static str> {
    let mut found: Vec<&str> =
        VERSIONS.iter().filter(|(words, _)| has(text, words)).map(|(_, kind)| *kind).collect();
    found.sort_unstable();
    found.dedup();
    found
}

impl Title {
    pub fn new(title: &str) -> Self {
        // Everything in brackets, and what follows a dash, is a remark.
        let (mut main, mut remarks) = (String::new(), Vec::new());
        let mut rest = title;
        while let Some(start) = rest.find(['(', '[']) {
            let close = if rest[start..].starts_with('(') { ')' } else { ']' };
            let Some(len) = rest[start..].find(close) else { break };
            main.push_str(&rest[..start]);
            let inside = &rest[start + 1..start + len];
            if main.trim().is_empty() {
                // "(I Can't Get No) Satisfaction"
                main.push_str(inside);
            } else {
                remarks.push(inside.to_owned());
            }
            main.push(' ');
            rest = &rest[start + len + 1..];
        }
        main.push_str(rest);
        while let Some((song, remark)) = main.rsplit_once(" - ") {
            let (text, length) = (simplify(remark), song.len());
            let known = !versions(&text).is_empty() || REMARKS.iter().any(|r| has(&text, r));
            if !known || song.trim().is_empty() {
                break;
            }
            remarks.push(remark.to_owned());
            main.truncate(length);
        }
        let mut song = simplify(&main);
        // "Song feat. Somebody"
        for guest in ["feat", "ft", "featuring"] {
            if let Some(at) = format!("{song} ").find(&format!(" {guest} ")) {
                song.truncate(at);
            }
        }
        let (mut kinds, mut details) = (Vec::new(), Vec::new());
        for remark in remarks {
            let text = simplify(&remark);
            let first = text.split(' ').next().unwrap_or_default();
            if GUESTS.contains(&first) || is_noise(&remark) {
                continue;
            }
            let of_it = versions(&text);
            if !of_it.is_empty() {
                let mut words = text;
                for (known, _) in VERSIONS {
                    words = format!(" {words} ").replace(&format!(" {known} "), " ").trim().into();
                }
                details.push(words);
                kinds.extend(of_it);
            } else if !REMARKS.iter().any(|r| has(&text, r)) {
                // Part of the title for all that is known.
                song = format!("{song} {text}");
            }
        }
        kinds.sort_unstable();
        kinds.dedup();
        details.retain(|d| !d.is_empty());
        Self { song, versions: kinds, details: details.join(" ") }
    }

    fn same_recording(&self, other: &Self) -> bool {
        self.versions == other.versions
            && (self.details == other.details
                || self.details.is_empty()
                || other.details.is_empty())
    }

    /// Whether both name the same recording of the same song.
    pub fn is(&self, other: &Self) -> bool {
        self.song == other.song && self.same_recording(other)
    }

    /// Whether one has more words than the other: "Single Ladies (Put a Ring on It)".
    fn is_like(&self, other: &Self) -> bool {
        let longer = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rest| rest.starts_with(' '));
        self.song == other.song
            || longer(&self.song, &other.song)
            || longer(&other.song, &self.song)
    }
}

/// The names in "A, B & C feat. D", to compare them.
fn artists(text: &str) -> Vec<String> {
    let mut names = vec![Vec::new()];
    // Before the signs are lost.
    let text = text.replace([',', '&', '/', ';', '+', '×'], " , ");
    for word in text.split_whitespace() {
        let plain = simplify(word);
        let between = word == ","
            || matches!(&plain[..], "feat" | "ft" | "featuring" | "x" | "y" | "and" | "vs");
        if between {
            names.push(Vec::new());
        } else if !plain.is_empty() {
            names.last_mut().expect("never empty").push(plain);
        }
    }
    let mut names: Vec<String> = names
        .into_iter()
        .map(|words| words.join(" "))
        .map(|name| name.strip_prefix("the ").map(str::to_owned).unwrap_or(name))
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

fn share_an_artist(a: &str, b: &str) -> bool {
    let b = artists(b);
    artists(a).iter().any(|name| b.contains(name))
}

#[derive(Debug, Default, PartialEq)]
pub struct Match {
    /// Certainly the same recording.
    pub safe: Option<Song>,
    /// What else it could be, the most likely first.
    pub possible: Vec<Song>,
}

/// Compares a song with what a search gave.
pub fn choose(wanted: &Song, found: &[Song]) -> Match {
    let title = Title::new(&wanted.title);
    let mut safe: Vec<(i64, &Song)> = Vec::new();
    let mut possible: Vec<(bool, i64, &Song)> = Vec::new();
    for song in found {
        let other = Title::new(&song.title);
        if !title.is_like(&other) || !share_an_artist(&wanted.artist, &song.artist) {
            continue;
        }
        let same = title.is(&other);
        let difference = wanted.duration.zip(song.duration).map(|(a, b)| (a - b).abs());
        // Seconds are rounded in some places.
        let steps = difference.map_or(i64::MAX, |d| (d / 2.0) as i64);
        if same && difference.is_some_and(|d| d <= SAFE) {
            safe.push((steps, song));
        }
        let near = difference.is_none_or(|d| d <= POSSIBLE);
        if near || (!same && other.song == title.song) {
            possible.push((!same, steps, song));
        }
    }
    // Of two that are as close, that of YouTube Music, which has no other sounds in it.
    safe.sort_by_key(|(steps, song)| (*steps, !song.exact));
    possible.sort_by_key(|(other, steps, song)| (*other, *steps, !song.exact));
    Match {
        safe: safe.first().map(|(_, song)| (*song).clone()),
        possible: possible.into_iter().take(CHOICES).map(|(_, _, song)| song.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Source;

    fn song(artist: &str, title: &str, duration: f64, exact: bool) -> Song {
        Song {
            source: Source::Youtube,
            id: format!("{artist}{title}{duration}"),
            url: String::new(),
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            genre: String::new(),
            year: None,
            duration: Some(duration),
            artwork: None,
            exact,
        }
    }

    #[test]
    fn the_same_song_is_recognized() {
        for (a, b) in [
            (("Beyoncé", "Halo"), ("BEYONCE", "Halo (Official Video)")),
            (("Shakira", "La Tortura (feat. Alejandro Sanz)"), ("Shakira", "La Tortura")),
            (("The Beatles", "Help! - Remastered 2009"), ("Beatles", "Help!")),
            (("JAY-Z, Linkin Park", "Numb / Encore"), ("Linkin Park & JAY-Z", "Numb/Encore")),
            (("Queen", "Somebody To Love - Live"), ("Queen", "Somebody To Love (Live at Wembley)")),
            (
                ("Rolling Stones", "(I Can't Get No) Satisfaction (Mono)"),
                ("The Rolling Stones", "(I Can’t Get No) Satisfaction"),
            ),
            (
                ("Dua Lipa", "Dance The Night - From Barbie The Album"),
                ("Dua Lipa", "Dance The Night (From \"Barbie\")"),
            ),
            (("Simon & Garfunkel", "The Boxer"), ("Simon and Garfunkel", "The Boxer")),
            (("Luis Fonsi", "Despacito ft. Daddy Yankee"), ("Luis Fonsi", "Despacito")),
        ] {
            let found = choose(&song(a.0, a.1, 200.0, true), &[song(b.0, b.1, 203.0, false)]);
            assert!(found.safe.is_some(), "{a:?} {b:?}");
        }
    }

    #[test]
    fn another_recording_needs_a_decision() {
        for (a, b) in [
            ("Song", "Song (Live)"),
            ("Song", "Song - En Vivo"),
            ("Song", "Song (Karaoke Version)"),
            ("Song", "Song (Sped Up)"),
            ("Song", "Song - Slowed + Reverb"),
            ("Song - Acoustic", "Song"),
            ("Song (One Remix)", "Song (Two Remix)"),
            ("Song (Live at Wembley)", "Song (Live in Tokyo)"),
            ("Song", "Song Instrumental"),
            ("Song", "Song (Part 2)"),
            ("Live Song", "Live Song (Live)"),
        ] {
            let found = choose(&song("Band", a, 200.0, true), &[song("Band", b, 200.0, true)]);
            assert_eq!(found.safe, None, "{a} {b}");
            assert_eq!(found.possible.len(), 1, "{a} {b}");
        }
    }

    #[test]
    fn other_songs_are_never_offered() {
        let wanted = song("Band", "Song", 200.0, true);
        for other in [
            song("Band", "Another Song", 200.0, true),
            song("Somebody", "Song", 200.0, true),
            song("Band", "Song (Part 2)", 240.0, true),
            song("Band", "Song", 240.0, true),
            song("", "Song", 200.0, true),
        ] {
            assert_eq!(
                choose(&wanted, std::slice::from_ref(&other)),
                Match::default(),
                "{other:?}"
            );
        }
    }

    #[test]
    fn the_closest_one_wins() {
        let wanted = song("Band", "Song", 200.0, true);
        let video = song("Band", "Song", 199.4, false);
        let music = song("Band", "Song", 201.0, true);
        let long = song("Band", "Song", 209.0, true);
        let live = song("Band", "Song (Live)", 200.0, true);
        let found = [live.clone(), long.clone(), video.clone(), music.clone()];
        let m = choose(&wanted, &found);
        assert_eq!(m.safe, Some(music.clone()));
        assert_eq!(m.possible, [music, video, long, live]);
        // Too far away to be certain, but not to be offered.
        let m = choose(&wanted, &[song("Band", "Song", 225.0, true)]);
        assert_eq!((m.safe, m.possible.len()), (None, 1));
        // Nobody is certain without a duration.
        let unknown = Song { duration: None, ..song("Band", "Song", 200.0, true) };
        let m = choose(&wanted, &[unknown]);
        assert_eq!((m.safe, m.possible.len()), (None, 1));
    }
}
