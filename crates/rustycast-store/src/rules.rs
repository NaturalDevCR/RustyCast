//! Rules by which a playlist takes songs on its own.
//!
//! Everything is decided here, for one song at a time. The database calls it for every song, so
//! that nothing has to be kept up to date.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, Transaction, params};
use rustycast_media::{MusicalKey, RHYTHM_VERSION};
use rustycast_scheduler::{artist_key, simplify};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::{Json, Result, found};
use crate::folders::{accepted, usable};
use crate::library::{PLAYABLE, SECONDS, track};
use crate::moods::add_moods;
use crate::{Store, Track};

/// One condition. A song must fulfil all rules of a playlist, and one value of each rule is
/// enough. Songs without the information do not fulfil a rule, unless it says `not`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrackRule {
    /// Beats per minute, both limits included.
    Tempo {
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
    /// From 1, very calm, to 10. Both limits are included.
    Energy {
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
    Key {
        /// Codes such as `8A`.
        #[schema(value_type = Vec<String>)]
        keys: Vec<MusicalKey>,
        /// Also the keys that mix well with them.
        #[serde(default)]
        compatible: bool,
    },
    /// Complete names. Case, accents and punctuation do not matter.
    Genre {
        values: Vec<String>,
        #[serde(default)]
        not: bool,
    },
    /// The main artist, without guests.
    Artist {
        values: Vec<String>,
        #[serde(default)]
        not: bool,
    },
    Year {
        #[serde(default)]
        min: Option<i64>,
        #[serde(default)]
        max: Option<i64>,
    },
    /// Folders with everything inside. The main folder is empty.
    Folder {
        values: Vec<String>,
        #[serde(default)]
        not: bool,
    },
    /// Moods of the library, by their numbers.
    Mood {
        values: Vec<i64>,
        #[serde(default)]
        not: bool,
    },
    /// When the song came to the library: in the last days, or between two dates.
    Added {
        #[serde(default)]
        days: Option<u32>,
        /// First day, in the time zone of the server.
        #[serde(default)]
        #[schema(value_type = Option<String>, format = Date)]
        from: Option<Date>,
        /// Last day.
        #[serde(default)]
        #[schema(value_type = Option<String>, format = Date)]
        to: Option<Date>,
    },
}

/// What the rules look at.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Song<'a> {
    pub bpm: Option<f64>,
    pub energy: Option<f64>,
    pub key: Option<i64>,
    pub genre: &'a str,
    pub artist: &'a str,
    pub year: Option<i64>,
    pub folder: &'a str,
    pub added_at: i64,
    /// Their numbers, separated by commas.
    pub moods: &'a str,
}

/// A rule with everything prepared that does not depend on the song.
enum Test {
    Tempo(f64, f64),
    Energy(f64, f64),
    Keys(Vec<i64>),
    Genre(Vec<String>, bool),
    Artist(Vec<String>, bool),
    Year(i64, i64),
    Folder(Vec<String>, bool),
    Mood(Vec<i64>, bool),
    AddedSince(i64),
    AddedBetween(i64, i64),
}

pub(crate) struct Matcher(Vec<Test>);

/// Start of a day in the time zone of the server.
fn midnight(day: Date) -> Option<i64> {
    Some(day.to_zoned_datetime(TimeZone::system()).ok()?.timestamp().as_second())
}

/// Limits for values that are shown as whole numbers: a tempo of 126.4 is shown as 126, and belongs
/// to a range that ends there.
pub(crate) fn as_shown(min: Option<f64>, max: Option<f64>) -> (f64, f64) {
    let whole = |v: f64| v.fract() == 0.0;
    (
        min.map_or(f64::MIN, |v| if whole(v) { v - 0.5 } else { v }),
        // The upper half belongs to the next number.
        max.map_or(f64::MAX, |v| if whole(v) { (v + 0.5).next_down() } else { v }),
    )
}

/// The genres of a tag such as `House; Techno`. The whole text counts as well, because `/` may be
/// part of a name.
pub(crate) fn genres(text: &str) -> impl Iterator<Item = &str> {
    let whole = text.contains([';', ',', '/']).then_some(text);
    text.split([';', ',', '/']).chain(whole).map(str::trim).filter(|g| !g.is_empty())
}

pub(crate) fn inside(folder: &str, outer: &str) -> bool {
    outer.is_empty()
        || folder.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Matcher {
    pub fn new(rules: &[TrackRule]) -> Self {
        let test = |rule: &TrackRule| match rule {
            TrackRule::Tempo { min, max } => {
                let (min, max) = as_shown(*min, *max);
                Test::Tempo(min, max)
            }
            TrackRule::Energy { min, max } => {
                let (min, max) = as_shown(*min, *max);
                Test::Energy(min, max)
            }
            TrackRule::Key { keys, compatible } => Test::Keys(
                keys.iter()
                    .flat_map(|k| k.compatible().into_iter().take(if *compatible { 4 } else { 1 }))
                    .map(|k| k.index() as i64)
                    .collect(),
            ),
            TrackRule::Genre { values, not } => {
                Test::Genre(values.iter().map(|v| simplify(v)).collect(), *not)
            }
            TrackRule::Artist { values, not } => {
                Test::Artist(values.iter().map(|v| artist_key(v)).collect(), *not)
            }
            TrackRule::Year { min, max } => {
                Test::Year(min.unwrap_or(i64::MIN), max.unwrap_or(i64::MAX))
            }
            TrackRule::Folder { values, not } => Test::Folder(values.clone(), *not),
            TrackRule::Mood { values, not } => Test::Mood(values.clone(), *not),
            TrackRule::Added { days: Some(days), .. } => Test::AddedSince(*days as i64 * 86_400),
            TrackRule::Added { days: None, from, to } => Test::AddedBetween(
                from.and_then(midnight).unwrap_or(i64::MIN),
                to.and_then(|d| midnight(d.tomorrow().ok()?)).unwrap_or(i64::MAX),
            ),
        };
        Self(rules.iter().map(test).collect())
    }

    /// Without rules, no song is accepted.
    pub fn accepts(&self, song: &Song, now: i64) -> bool {
        !self.0.is_empty() && self.0.iter().all(|t| t.accepts(song, now))
    }
}

impl Test {
    fn accepts(&self, song: &Song, now: i64) -> bool {
        match self {
            Self::Tempo(min, max) => song.bpm.is_some_and(|b| (*min..=*max).contains(&b)),
            Self::Energy(min, max) => song.energy.is_some_and(|e| (*min..=*max).contains(&e)),
            Self::Keys(keys) => song.key.is_some_and(|k| keys.contains(&k)),
            Self::Genre(values, not) => {
                genres(song.genre).any(|g| values.contains(&simplify(g))) != *not
            }
            Self::Artist(values, not) => {
                let first = song.artist.split([';', ',']).next().unwrap_or_default();
                [song.artist, first].iter().any(|a| {
                    let key = artist_key(a);
                    !key.is_empty() && values.contains(&key)
                }) != *not
            }
            Self::Year(min, max) => song.year.is_some_and(|y| (*min..=*max).contains(&y)),
            Self::Folder(values, not) => values.iter().any(|v| inside(song.folder, v)) != *not,
            Self::Mood(values, not) => {
                let mut moods = song.moods.split(',').filter_map(|m| m.parse().ok());
                moods.any(|m| values.contains(&m)) != *not
            }
            Self::AddedSince(age) => song.added_at >= now - age,
            Self::AddedBetween(from, before) => (*from..*before).contains(&song.added_at),
        }
    }
}

/// Conditions that were read from JSON once, because the database asks for every song.
pub(crate) struct Prepared<T, M> {
    what: &'static str,
    make: fn(T) -> M,
    known: Mutex<HashMap<String, Arc<M>>>,
}

impl<T: DeserializeOwned + Default, M> Prepared<T, M> {
    pub fn new(what: &'static str, make: fn(T) -> M) -> Self {
        Self { what, make, known: Mutex::default() }
    }

    /// What cannot be read accepts no song.
    pub fn get(&self, json: &str) -> Arc<M> {
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(made) = known.get(json) {
            return made.clone();
        }
        let parsed = serde_json::from_str(json).unwrap_or_else(|e| {
            tracing::error!("{} cannot be read: {e}", self.what);
            T::default()
        });
        // Previews leave many behind.
        if known.len() >= 100 {
            known.clear();
        }
        let made = Arc::new((self.make)(parsed));
        known.insert(json.to_owned(), made.clone());
        made
    }
}

/// Teaches the database `song_matches(rules, bpm, key, genre, artist, year, folder, added_at,
/// energy, moods)`.
pub(crate) fn register(c: &Connection) -> rusqlite::Result<()> {
    let known =
        Prepared::new("the rules of a playlist", |rules: Vec<TrackRule>| Matcher::new(&rules));
    c.create_scalar_function("song_matches", 10, FunctionFlags::SQLITE_UTF8, move |x| {
        let matcher = known.get(x.get_raw(0).as_str()?);
        let song = Song {
            bpm: x.get(1)?,
            key: x.get(2)?,
            genre: x.get_raw(3).as_str()?,
            artist: x.get_raw(4).as_str()?,
            year: x.get(5)?,
            folder: x.get_raw(6).as_str()?,
            added_at: x.get(7)?,
            energy: x.get(8)?,
            moods: x.get_raw(9).as_str()?,
        };
        Ok(matcher.accepts(&song, crate::now()))
    })
}

/// Changes the folders in rules when a folder gets another name.
pub(crate) fn move_folder(t: &Transaction, from: &str, to: &str) -> Result<()> {
    let all: Vec<(i64, String)> = t
        .prepare("SELECT id, rules FROM playlist WHERE rules != '[]'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, json) in all {
        let Ok(mut rules) = serde_json::from_str::<Vec<TrackRule>>(&json) else { continue };
        for rule in &mut rules {
            let TrackRule::Folder { values, .. } = rule else { continue };
            for folder in values.iter_mut().filter(|f| inside(f, from)) {
                *folder = format!("{to}{}", &folder[from.len()..]);
            }
        }
        t.execute("UPDATE playlist SET rules = ?2 WHERE id = ?1", params![id, Json(&rules)])?;
    }
    Ok(())
}

/// SQL that is true if tempo, key and energy of track `t` may still change on their own.
pub(crate) fn waiting() -> String {
    format!("(t.analysis = 'pending' OR t.rhythm < {RHYTHM_VERSION})")
}

/// What a playlist would take because of some rules.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RulePreview {
    /// Playable tracks.
    pub total: i64,
    pub seconds: f64,
    /// The first of them.
    pub first: Vec<Track>,
    /// Tracks of the library whose tempo, key and energy are not all known yet, because their
    /// analysis has not finished.
    pub waiting: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueField {
    Genre,
    Artist,
}

/// A genre or an artist of the library.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct TrackValue {
    pub value: String,
    pub tracks: i64,
}

impl Store {
    pub fn set_playlist_rules(&self, id: i64, rules: &[TrackRule]) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE playlist SET rules = ?2 WHERE id = ?1",
                params![id, Json(rules)],
            )?)
        })
    }

    pub fn preview_rules(&self, playlist: i64, rules: &[TrackRule]) -> Result<RulePreview> {
        let from = format!(
            "FROM playlist o JOIN track t WHERE o.id = ?1 AND {PLAYABLE} AND {}",
            usable("= o.station")
        );
        let accepted = accepted("?2");
        let rules = serde_json::to_string(rules)?;
        self.read(|c| {
            let (total, seconds) = c
                .prepare_cached(&format!(
                    "SELECT count(*), coalesce(sum({SECONDS}), 0.0) {from} AND {accepted}"
                ))?
                .query_row(params![playlist, rules], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut first: Vec<Track> = c
                .prepare_cached(&format!(
                    "SELECT {} {from} AND {accepted} ORDER BY t.path LIMIT 5",
                    crate::library::columns()
                ))?
                .query_map(params![playlist, rules], track)?
                .collect::<rusqlite::Result<_>>()?;
            add_moods(c, &mut first)?;
            let waiting = c
                .prepare_cached(&format!("SELECT count(*) {from} AND {}", waiting()))?
                .query_row([playlist], |r| r.get(0))?;
            Ok(RulePreview { total, seconds, first, waiting })
        })
    }

    /// Whether a playlist of a station changes just because time passes.
    pub fn has_moving_rules(&self, station: i64) -> Result<bool> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT o.rules FROM playlist p JOIN playlist o ON o.id = coalesce(p.source, p.id)
                 WHERE p.station = ?1 AND o.rules != '[]'",
            )?;
            let all: Vec<String> =
                s.query_map([station], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            Ok(all
                .iter()
                .filter_map(|json| serde_json::from_str::<Vec<TrackRule>>(json).ok())
                .flatten()
                .any(|rule| matches!(rule, TrackRule::Added { days: Some(_), .. })))
        })
    }

    /// Genres or artists that contain a text, the most frequent ones first. `visible_to`: only from
    /// folders that one of these stations may use.
    pub fn track_values(
        &self,
        field: ValueField,
        search: &str,
        visible_to: Option<&[i64]>,
    ) -> Result<Vec<TrackValue>> {
        let column = match field {
            ValueField::Genre => "genre",
            ValueField::Artist => "artist",
        };
        let usable = usable("IN (SELECT value FROM json_each(?1))");
        let stations = visible_to.map(serde_json::to_string).transpose()?;
        let rows: Vec<(String, i64)> = self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT t.{column}, count(*) FROM track t
                 WHERE t.trashed_at IS NULL AND t.{column} != '' AND (?1 IS NULL OR {usable})
                 GROUP BY t.{column} ORDER BY count(*) DESC, t.{column}"
            ))?;
            let rows = s.query_map([stations], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        // By what is compared, with the most frequent way to write it.
        let mut merged: HashMap<String, TrackValue> = HashMap::new();
        for (text, tracks) in &rows {
            let parts: Vec<(String, &str)> = match field {
                ValueField::Genre => {
                    text.split([';', ',', '/']).map(|g| (simplify(g), g.trim())).collect()
                }
                ValueField::Artist => vec![(artist_key(text), text.trim())],
            };
            for (key, value) in parts.into_iter().filter(|(key, _)| !key.is_empty()) {
                merged
                    .entry(key)
                    .or_insert_with(|| TrackValue { value: value.to_owned(), tracks: 0 })
                    .tracks += tracks;
            }
        }
        let search = simplify(search);
        let mut values: Vec<TrackValue> = merged
            .into_iter()
            .filter(|(key, _)| key.contains(search.trim()))
            .map(|(_, value)| value)
            .collect();
        values.sort_by(|a, b| b.tracks.cmp(&a.tracks).then_with(|| a.value.cmp(&b.value)));
        values.truncate(50);
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn accepts(rules: &str, song: Song) -> bool {
        Matcher::new(&serde_json::from_str::<Vec<TrackRule>>(rules).unwrap()).accepts(&song, NOW)
    }

    #[test]
    fn a_tempo_is_compared_as_it_is_shown() {
        let bpm = |bpm| Song { bpm, ..Default::default() };
        let rule = r#"[{"type": "tempo", "min": 120, "max": 126}]"#;
        for (value, yes) in [(119.4, false), (119.5, true), (126.4, true), (126.5, false)] {
            assert_eq!(accepts(rule, bpm(Some(value))), yes, "{value}");
        }
        assert!(!accepts(rule, bpm(None)));
        assert!(accepts(r#"[{"type": "tempo", "min": 120}]"#, bpm(Some(180.0))));
        assert!(!accepts(r#"[{"type": "tempo", "max": 99.5}]"#, bpm(Some(99.6))));
    }

    #[test]
    fn an_energy_is_compared_as_it_is_shown() {
        let energy = |energy| Song { energy, ..Default::default() };
        let rule = r#"[{"type": "energy", "min": 7, "max": 9}]"#;
        for (value, yes) in [(6.4, false), (6.5, true), (9.4, true), (9.5, false)] {
            assert_eq!(accepts(rule, energy(Some(value))), yes, "{value}");
        }
        assert!(!accepts(rule, energy(None)));
        assert!(accepts(r#"[{"type": "energy", "max": 3}]"#, energy(Some(1.0))));
        assert!(accepts(r#"[{"type": "energy", "min": 10}]"#, energy(Some(10.0))));
    }

    #[test]
    fn keys_can_include_those_that_mix_well() {
        let key = |code| Song {
            key: MusicalKey::parse(code).map(|k| k.index() as i64),
            ..Default::default()
        };
        let exact = r#"[{"type": "key", "keys": ["8A", "1B"]}]"#;
        let wide = r#"[{"type": "key", "keys": ["8A", "1B"], "compatible": true}]"#;
        for (code, in_exact, in_wide) in [
            ("8A", true, true),
            ("1B", true, true),
            ("9A", false, true),
            ("8B", false, true),
            ("12B", false, true),
            ("9B", false, false),
            ("", false, false),
        ] {
            assert_eq!((accepts(exact, key(code)), accepts(wide, key(code))), (in_exact, in_wide));
        }
    }

    #[test]
    fn genres_are_complete_names_and_a_song_can_have_several() {
        let genre = |genre| Song { genre, ..Default::default() };
        let is = r#"[{"type": "genre", "values": ["house", "Música latina", "Drum/Bass"]}]"#;
        let not = r#"[{"type": "genre", "values": ["Navidad"], "not": true}]"#;
        for (text, yes) in [
            ("House", true),
            ("Techno; House", true),
            ("musica  LATINA", true),
            ("Drum/Bass", true),
            ("Deep House", false),
            ("", false),
        ] {
            assert_eq!(accepts(is, genre(text)), yes, "{text}");
        }
        assert!(accepts(not, genre("House")) && accepts(not, genre("")));
        assert!(!accepts(not, genre("Pop, Navidad")));
    }

    #[test]
    fn artists_are_found_without_their_guests() {
        let artist = |artist| Song { artist, ..Default::default() };
        let is = r#"[{"type": "artist", "values": ["Shakira", "Tyler, The Creator"]}]"#;
        let not = r#"[{"type": "artist", "values": ["Shakira"], "not": true}]"#;
        for (text, yes) in [
            ("Shakira feat. Rihanna", true),
            ("SHAKIRA, Rihanna", true),
            ("Tyler, The Creator", true),
            ("Rihanna, Shakira", false),
            ("", false),
        ] {
            assert_eq!(accepts(is, artist(text)), yes, "{text}");
        }
        assert!(accepts(not, artist("")) && !accepts(not, artist("Shakira ft. Wyclef")));
    }

    #[test]
    fn years_and_folders() {
        let year = |year| Song { year, ..Default::default() };
        let nineties = r#"[{"type": "year", "min": 1990, "max": 1999}]"#;
        assert!(accepts(nineties, year(Some(1990))) && accepts(nineties, year(Some(1999))));
        assert!(!accepts(nineties, year(Some(2000))) && !accepts(nineties, year(None)));

        let folder = |folder| Song { folder, ..Default::default() };
        let inside = r#"[{"type": "folder", "values": ["Fiesta"]}]"#;
        let outside = r#"[{"type": "folder", "values": ["Fiesta"], "not": true}]"#;
        for (path, yes) in [("Fiesta", true), ("Fiesta/80s", true), ("Fiestas", false), ("", false)]
        {
            assert_eq!(
                (accepts(inside, folder(path)), accepts(outside, folder(path))),
                (yes, !yes)
            );
        }
        assert!(accepts(r#"[{"type": "folder", "values": [""]}]"#, folder("Fiesta")));
    }

    #[test]
    fn the_time_in_the_library() {
        let added = |added_at| Song { added_at, ..Default::default() };
        let recent = r#"[{"type": "added", "days": 30}]"#;
        assert!(accepts(recent, added(NOW - 30 * 86_400)));
        assert!(!accepts(recent, added(NOW - 30 * 86_400 - 1)));

        let start = |day: &str| midnight(day.parse().unwrap()).unwrap();
        let days = r#"[{"type": "added", "from": "2026-01-01", "to": "2026-01-31"}]"#;
        assert!(accepts(days, added(start("2026-01-01"))));
        assert!(!accepts(days, added(start("2026-01-01") - 1)));
        assert!(accepts(days, added(start("2026-02-01") - 1)), "the last day counts completely");
        assert!(!accepts(days, added(start("2026-02-01"))));
    }

    #[test]
    fn moods_are_numbers() {
        let moods = |moods| Song { moods, ..Default::default() };
        let is = r#"[{"type": "mood", "values": [2, 30]}]"#;
        let not = r#"[{"type": "mood", "values": [2], "not": true}]"#;
        for (text, in_is, in_not) in
            [("1,2", true, false), ("30", true, true), ("3,20", false, true), ("", false, true)]
        {
            assert_eq!((accepts(is, moods(text)), accepts(not, moods(text))), (in_is, in_not));
        }
    }

    #[test]
    fn all_rules_count_and_none_accept_nothing() {
        let song = Song { genre: "House", year: Some(1995), ..Default::default() };
        let both = r#"[{"type": "genre", "values": ["House"]}, {"type": "year", "max": 1999}]"#;
        assert!(accepts(both, song));
        assert!(!accepts(both, Song { year: Some(2001), ..song }));
        assert!(!accepts("[]", song));
    }
}
