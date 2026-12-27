//! Finds a song of a catalogue among what a search on YouTube gives.

use unicode_normalization::UnicodeNormalization;

use crate::song::{Song, is_noise};

/// Differences up to this many seconds are usual between two copies of the same recording.
const SAFE: f64 = 10.0;
/// Up to here, people can decide.
const POSSIBLE: f64 = 30.0;
/// How many people get to choose from.
const CHOICES: usize = 5;

/// Words that make another recording of a song, and what kind that is.
const VERSIONS: [(&str, &str); 31] = [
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
    ("re recorded", "again"),
    ("rerecorded", "again"),
    ("re recording", "again"),
];
/// Remarks that say nothing about which recording it is.
const REMARKS: [&str; 20] = [
    "remaster",
    "remastered",
    "album version",
    "single version",
    "original version",
    "original mix",
    "original motion picture soundtrack",
    "original soundtrack",
    "radio edit",
    "radio version",
    "bonus track",
    "deluxe",
    "explicit",
    "clean",
    "mono",
    "stereo",
    "soundtrack",
    "single",
    "anniversary",
    "digital",
];
/// Words that say nothing next to those.
const FILLERS: [&str; 7] = ["version", "edition", "mix", "digitally", "in", "the", "and"];
const GUESTS: [&str; 5] = ["feat", "ft", "featuring", "with", "con"];

/// Lower case letters and digits without accents, whatever way they are written.
fn simplify(text: &str) -> String {
    let marks = '\u{300}'..='\u{36f}';
    let plain: String = text
        .nfkd()
        .filter(|c| !marks.contains(c))
        .map(|c| match c {
            'ł' | 'Ł' => 'l',
            'đ' | 'Đ' | 'ð' | 'Ð' => 'd',
            'ø' | 'Ø' => 'o',
            'ı' => 'i',
            c => c,
        })
        .nfc()
        .collect();
    rustycast_scheduler::simplify(&plain)
}

/// Like `simplify`, but "!!!" stays what it is.
fn simple_or_whole(text: &str) -> String {
    let simple = simplify(text);
    if simple.is_empty() { text.trim().to_lowercase() } else { simple }
}

/// A title in parts: the song, what kind of recording it is, and other remarks.
#[derive(Debug, PartialEq)]
pub struct Title {
    song: String,
    versions: Vec<&'static str>,
    /// Of whom the remix is, or where it was played.
    details: String,
    /// Who else is there.
    guests: Vec<String>,
    /// They came with "with", which is often another recording. "feat." is often left out.
    with: bool,
}

/// Whether some words are in a text, as whole words.
fn has(text: &str, words: &str) -> bool {
    format!(" {text} ").contains(&format!(" {words} "))
}

fn without(text: &str, words: &str) -> String {
    format!(" {text} ").replace(&format!(" {words} "), " ").trim().to_owned()
}

/// Whether a remark says nothing about the recording: "2011 Remaster", or "From the film …".
fn is_remark(text: &str) -> bool {
    if text.starts_with("from ") {
        return true;
    }
    let mut left = text.to_owned();
    for known in REMARKS {
        left = without(&left, known);
    }
    let year = |word: &str| {
        let digits = word.trim_end_matches("th");
        digits.len() <= 4 && digits.bytes().all(|b| b.is_ascii_digit())
    };
    left.len() < text.len() && left.split_whitespace().all(|w| FILLERS.contains(&w) || year(w))
}

/// The kinds of recording that some words name, and the other words.
fn version(text: &str) -> (Vec<&'static str>, String) {
    let kinds = versions(text);
    let mut words = if kinds.is_empty() { String::new() } else { text.to_owned() };
    for (known, _) in VERSIONS {
        words = without(&words, known);
    }
    (kinds, words)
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
        let title = title.replace(['（', '［', '【'], " (").replace(['）', '］', '】'], ")");
        let mut rest = title.as_str();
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
            let known = !versions(&text).is_empty() || is_remark(&text);
            if !known || song.trim().is_empty() {
                break;
            }
            remarks.push(remark.to_owned());
            main.truncate(length);
        }
        let mut song = simple_or_whole(&main);
        let (mut kinds, mut details, mut guests) = (Vec::new(), Vec::new(), Vec::new());
        // "Song feat. Somebody"
        for guest in ["feat", "ft", "featuring"] {
            if let Some(at) = format!("{song} ").find(&format!(" {guest} ")) {
                let tail = song.split_off(at);
                let tail = tail.trim_start().strip_prefix(guest).unwrap_or_default().trim();
                let (kind, words) = version(tail);
                if kind.is_empty() {
                    guests.extend(artists(tail));
                } else {
                    details.push(words);
                    kinds.extend(kind);
                }
            }
        }
        let mut with = false;
        for remark in remarks {
            let text = simplify(&remark);
            let (first, others) = text.split_once(' ').unwrap_or((&text, ""));
            let (kind, words) = version(&text);
            if !kind.is_empty() {
                details.push(words);
                kinds.extend(kind);
            } else if GUESTS.contains(&first) && !others.is_empty() {
                with |= matches!(first, "with" | "con");
                // The signs between the names are needed.
                let names = remark.trim().split_once(char::is_whitespace);
                guests.extend(artists(names.map_or("", |(_, names)| names)));
            } else if !is_noise(&remark) && !is_remark(&text) {
                // Part of the title for all that is known.
                song = format!("{song} {}", simple_or_whole(&remark));
            }
        }
        kinds.sort_unstable();
        kinds.dedup();
        details.retain(|d| !d.is_empty());
        Self { song, versions: kinds, details: details.join(" "), guests, with }
    }

    fn same_recording(&self, other: &Self) -> bool {
        self.versions == other.versions
            && (self.details == other.details
                || self.details.is_empty()
                || other.details.is_empty())
    }

    /// Whether both name the same recording of the same song.
    fn is(&self, other: &Self) -> bool {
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
pub fn artists(text: &str) -> Vec<String> {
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
    if names.is_empty() && !text.trim().is_empty() {
        // "!!!", or somebody called "X".
        names.push(text.trim().to_lowercase());
    }
    names.sort_unstable();
    names.dedup();
    names
}

/// A song as people name it.
#[derive(Debug)]
pub struct Name {
    artists: Vec<String>,
    title: Title,
}

impl Name {
    pub fn new(artist: &str, title: &str) -> Self {
        Self::of(artists(artist), title)
    }

    /// With the result of [`artists`].
    pub fn of(artists: Vec<String>, title: &str) -> Self {
        Self { artists, title: Title::new(title) }
    }

    pub fn artists(&self) -> &[String] {
        &self.artists
    }

    fn shares_an_artist(&self, other: &Self) -> bool {
        self.artists.iter().any(|name| other.artists.contains(name))
    }

    /// Whether the other one names all guests of this one, wherever.
    fn has_guests_of(&self, other: &Self) -> bool {
        let named = |g| self.artists.contains(g) || self.title.guests.contains(g);
        other.title.guests.iter().all(named)
    }

    /// Whether both name the same recording of the same song.
    pub fn is(&self, other: &Self) -> bool {
        self.shares_an_artist(other)
            && self.title.is(&other.title)
            && (!self.title.with || other.has_guests_of(self))
            && (!other.title.with || self.has_guests_of(other))
            // One can leave out the guests, but not name others.
            && (self.has_guests_of(other) || other.has_guests_of(self))
    }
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
    let name = Name::new(&wanted.artist, &wanted.title);
    let mut safe: Vec<(bool, i64, &Song)> = Vec::new();
    let mut possible: Vec<(bool, i64, bool, &Song)> = Vec::new();
    for song in found {
        let other = Name::new(&song.artist, &song.title);
        if !name.title.is_like(&other.title) || !name.shares_an_artist(&other) {
            continue;
        }
        let same = name.is(&other);
        let fewer = !(name.has_guests_of(&other) && other.has_guests_of(&name));
        let difference = wanted.duration.zip(song.duration).map(|(a, b)| (a - b).abs());
        // Seconds are rounded in some places.
        let steps = difference.map_or(i64::MAX, |d| (d / 2.0) as i64);
        if same && difference.is_some_and(|d| d <= SAFE) {
            safe.push((fewer, steps, song));
        }
        let near = difference.is_none_or(|d| d <= POSSIBLE);
        if near || (!same && other.title.song == name.title.song) {
            possible.push((!same, steps, fewer, song));
        }
    }
    // The one with the same names, and then the closest. Of two that are as close, that of YouTube
    // Music, which has no other sounds in it.
    safe.sort_by_key(|(fewer, steps, song)| (*fewer, *steps, !song.exact));
    possible.sort_by_key(|(other, steps, fewer, song)| (*other, *steps, *fewer, !song.exact));
    Match {
        safe: safe.first().map(|(.., song)| (*song).clone()),
        possible: possible.into_iter().take(CHOICES).map(|(.., song)| song.clone()).collect(),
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
            parts: 0,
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
            (("JAŸ-Z", "Encore"), ("JAY-Z", "Encore (2011 Digital Remaster)")),
            (("Dvořák", "Largo"), ("Dvorak", "Largo (From the Film)")),
            (("Rosali\u{301}a", "Malamente"), ("ROSALÍA", "MALAMENTE")),
            (("BTS", "봄날 (Live)"), ("BTS", "봄날（Live）")),
            (("!!!", "Hello"), ("!!!", "Hello")),
            (("X", "Los Angeles"), ("X", "Los Angeles")),
            (
                ("Sam Fender, Olivia Dean", "Rein Me In (with Olivia Dean)"),
                ("Sam Fender & Olivia Dean", "Rein Me In"),
            ),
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
            ("Song", "Song (Re-Recorded / Remastered)"),
            ("Song", "Song (Piano Version from the Film)"),
            ("Song", "Song (Clean Bandit Version)"),
            ("Song", "Song ft. Somebody Remix"),
            ("Song", "Song ft. Somebody Live at the Grammys 2001"),
            ("Song", "Song (with The Royal Philharmonic Orchestra)"),
            ("Song (feat. Ann)", "Song (feat. Bob)"),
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
            song("Band", "❤️", 200.0, true),
        ] {
            assert_eq!(
                choose(&wanted, std::slice::from_ref(&other)),
                Match::default(),
                "{other:?}"
            );
        }
    }

    #[test]
    fn signs_and_parts_of_a_work_are_titles_too() {
        for (a, b) in [
            ("❤️", "💔"),
            ("!!!", "???"),
            ("Work - Overture from Work", "Work - Habanera from Work"),
        ] {
            let m = choose(&song("Band", a, 200.0, true), &[song("Band", b, 200.0, true)]);
            assert_eq!(m, Match::default(), "{a} {b}");
        }
        let m = choose(&song("Band", "❤️", 200.0, true), &[song("Band", "❤️", 200.0, true)]);
        assert!(m.safe.is_some());
    }

    #[test]
    fn the_one_with_the_same_guests_wins() {
        let wanted = song("Band", "Song (feat. Ann)", 200.0, true);
        let (alone, both) =
            (song("Band", "Song", 200.0, true), song("Band, Ann", "Song", 203.0, true));
        assert_eq!(choose(&wanted, &[alone, both.clone()]).safe, Some(both));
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
