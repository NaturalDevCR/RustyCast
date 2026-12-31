//! Moods of songs. What is known about a song decides them whenever somebody asks, so that nothing
//! has to be kept up to date. Only corrections by hand are stored, and they win.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use rustycast_scheduler::{same_mood, simplify};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::{Json, Result, found};
use crate::folders::usable;
use crate::library::{BPM, ENERGY, PLAYABLE, SECONDS, track};
use crate::listeners::add_ratings;
use crate::rules::{Prepared, RulePreview, TrackRule, as_shown, genres, waiting};
use crate::{Store, StoreError, Track};

/// How far the energy of a song may be outside when its genre helps.
const HELP: f64 = 2.0;

/// Which songs have a mood on their own. Without any limit or genre, none do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MoodLimits {
    /// From 1, very calm, to 10.
    pub energy_min: Option<f64>,
    pub energy_max: Option<f64>,
    /// Beats per minute.
    pub tempo_min: Option<f64>,
    pub tempo_max: Option<f64>,
    /// Songs of these genres may be up to 2 points outside of the energy, or have none. `House`
    /// includes `Deep House`.
    pub genres: Vec<String>,
    /// Songs of these genres never have the mood on their own.
    pub not_genres: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mood {
    pub id: i64,
    pub name: String,
    pub limits: MoodLimits,
}

/// A mood of a song.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct TrackMood {
    pub id: i64,
    pub name: String,
    /// `false` if somebody took it away by hand. Moods that a song simply does not have are not
    /// listed.
    pub has: bool,
    /// Decided by hand.
    pub manual: bool,
}

/// Limits with everything prepared that does not depend on the song.
pub(crate) struct Matcher {
    energy: Option<(f64, f64)>,
    tempo: Option<(f64, f64)>,
    genres: Vec<String>,
    not_genres: Vec<String>,
}

impl Matcher {
    pub fn new(limits: &MoodLimits) -> Self {
        let range = |min: Option<f64>, max: Option<f64>| {
            (min.is_some() || max.is_some()).then(|| as_shown(min, max))
        };
        // With a space on both sides, only complete words are found.
        let words = |names: &[String]| names.iter().map(|n| format!(" {} ", simplify(n))).collect();
        Self {
            energy: range(limits.energy_min, limits.energy_max),
            tempo: range(limits.tempo_min, limits.tempo_max),
            genres: words(&limits.genres),
            not_genres: words(&limits.not_genres),
        }
    }

    pub fn accepts(&self, energy: Option<f64>, bpm: Option<f64>, genre: &str) -> bool {
        let is = |names: &[String]| {
            !names.is_empty()
                && genres(genre).any(|g| {
                    let g = format!(" {} ", simplify(g));
                    names.iter().any(|n| g.contains(n.as_str()))
                })
        };
        if is(&self.not_genres)
            || self.tempo.is_some_and(|(min, max)| !bpm.is_some_and(|b| (min..=max).contains(&b)))
        {
            return false;
        }
        match (self.energy, energy) {
            (Some((min, max)), Some(e)) => {
                (min..=max).contains(&e)
                    || ((min - HELP..=max + HELP).contains(&e) && is(&self.genres))
            }
            (Some(_), None) => is(&self.genres),
            (None, _) if !self.genres.is_empty() => is(&self.genres),
            (None, _) => self.tempo.is_some(),
        }
    }
}

/// SQL that is true if track `t` has mood `m`.
pub(crate) fn has_mood() -> String {
    format!(
        "coalesce((SELECT x.has FROM track_mood x WHERE x.track = t.id AND x.mood = m.id),
            mood_matches(m.limits, {ENERGY}, {BPM}, t.genre))"
    )
}

/// Teaches the database `mood_matches(limits, energy, bpm, genre)`.
pub(crate) fn register(c: &Connection) -> rusqlite::Result<()> {
    let known = Prepared::new("the limits of a mood", |limits: MoodLimits| Matcher::new(&limits));
    let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8;
    c.create_scalar_function("mood_matches", 4, flags, move |x| {
        let matcher = known.get(x.get_raw(0).as_str()?);
        Ok(matcher.accepts(x.get(1)?, x.get(2)?, x.get_raw(3).as_str()?))
    })
}

fn all(c: &Connection) -> Result<Vec<Mood>> {
    let mut s = c.prepare_cached("SELECT id, name, limits FROM mood ORDER BY id")?;
    let rows = s.query_map([], |r| {
        Ok(Mood { id: r.get(0)?, name: r.get(1)?, limits: r.get::<_, Json<_>>(2)?.0 })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Fills in the moods of tracks that were just read.
/// Fills in what is not in the row of a track: ratings and moods.
pub(crate) fn add_moods(c: &Connection, tracks: &mut [Track]) -> Result<()> {
    add_ratings(c, tracks)?;
    let moods: Vec<(Mood, Matcher)> = all(c)?
        .into_iter()
        .map(|m| {
            let matcher = Matcher::new(&m.limits);
            (m, matcher)
        })
        .collect();
    if moods.is_empty() {
        return Ok(());
    }
    let mut s = c.prepare_cached("SELECT mood, has FROM track_mood WHERE track = ?1")?;
    for t in tracks {
        let manual: HashMap<i64, bool> = s
            .query_map([t.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let energy = t.energy.value.map(f64::from);
        t.moods = moods
            .iter()
            .filter_map(|(mood, matcher)| {
                let by_hand = manual.get(&mood.id).copied();
                let has =
                    by_hand.unwrap_or_else(|| matcher.accepts(energy, t.tempo.value, &t.genre));
                let manual = by_hand.is_some();
                (has || manual).then(|| TrackMood {
                    id: mood.id,
                    name: mood.name.clone(),
                    has,
                    manual,
                })
            })
            .collect();
    }
    Ok(())
}

/// Two moods with the same name could not be told apart.
fn check_name(t: &Transaction, name: &str, id: Option<i64>) -> Result<()> {
    match all(t)?.iter().any(|m| Some(m.id) != id && same_mood(&m.name, name)) {
        true => Err(StoreError::Taken("this name")),
        false => Ok(()),
    }
}

impl Store {
    pub fn library_moods(&self) -> Result<Vec<Mood>> {
        self.read(all)
    }

    /// How many tracks have each mood. `visible_to`: only from folders that one of these stations
    /// may use.
    pub fn count_moods(&self, visible_to: Option<&[i64]>) -> Result<HashMap<i64, i64>> {
        let stations = visible_to.map(serde_json::to_string).transpose()?;
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT m.id, (SELECT count(*) FROM track t WHERE t.trashed_at IS NULL
                    AND (?1 IS NULL OR {}) AND {}) FROM mood m",
                usable("IN (SELECT value FROM json_each(?1))"),
                has_mood()
            ))?;
            let rows = s.query_map([stations], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn add_mood(&self, name: &str, limits: &MoodLimits) -> Result<i64> {
        self.write(|t| {
            check_name(t, name, None)?;
            t.execute(
                "INSERT INTO mood (name, limits) VALUES (?1, ?2)",
                params![name, Json(limits)],
            )?;
            Ok(t.last_insert_rowid())
        })
    }

    pub fn set_mood(&self, id: i64, name: &str, limits: &MoodLimits) -> Result<()> {
        self.write(|t| {
            check_name(t, name, Some(id))?;
            found(t.execute(
                "UPDATE mood SET name = ?2, limits = ?3 WHERE id = ?1",
                params![id, name, Json(limits)],
            )?)
        })
    }

    /// Returns the name of a playlist whose rules need the mood, which then stays.
    pub fn delete_mood(&self, id: i64) -> Result<Option<String>> {
        self.write(|t| {
            let mut s = t.prepare("SELECT name, rules FROM playlist WHERE rules != '[]'")?;
            let mut rows = s.query([])?;
            while let Some(r) = rows.next()? {
                let Json(rules) = r.get::<_, Json<Vec<TrackRule>>>(1)?;
                let uses = |rule: &TrackRule| matches!(rule, TrackRule::Mood { values, .. } if values.contains(&id));
                if rules.iter().any(uses) {
                    return Ok(Some(r.get(0)?));
                }
            }
            found(t.execute("DELETE FROM mood WHERE id = ?1", [id])?)?;
            Ok(None)
        })
    }

    /// Gives a mood to tracks or takes it away. `None` returns to what its limits say.
    pub fn set_track_mood(&self, mood: i64, tracks: &[i64], has: Option<bool>) -> Result<()> {
        self.write(|t| {
            t.query_row("SELECT 1 FROM mood WHERE id = ?1", [mood], |_| Ok(()))
                .optional()?
                .ok_or(StoreError::NotFound)?;
            let mut forget = t.prepare("DELETE FROM track_mood WHERE track = ?1 AND mood = ?2")?;
            let mut set = t.prepare(
                "INSERT OR REPLACE INTO track_mood (track, mood, has)
                 SELECT id, ?2, ?3 FROM track WHERE id = ?1",
            )?;
            for track in tracks {
                match has {
                    Some(has) => set.execute(params![track, mood, has])?,
                    None => forget.execute([*track, mood])?,
                };
            }
            Ok(())
        })
    }

    /// Which tracks would have a mood on their own.
    pub fn preview_mood(&self, limits: &MoodLimits) -> Result<RulePreview> {
        let limits = serde_json::to_string(limits)?;
        let accepted = format!("mood_matches(?1, {ENERGY}, {BPM}, t.genre)");
        self.read(|c| {
            let (total, seconds) = c
                .prepare_cached(&format!(
                    "SELECT count(*), coalesce(sum({SECONDS}), 0.0) FROM track t
                     WHERE {PLAYABLE} AND {accepted}"
                ))?
                .query_row([&limits], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut first: Vec<Track> = c
                .prepare_cached(&format!(
                    "SELECT {} FROM track t WHERE {PLAYABLE} AND {accepted}
                     ORDER BY t.path LIMIT 5",
                    crate::library::columns()
                ))?
                .query_map([&limits], track)?
                .collect::<rusqlite::Result<_>>()?;
            add_moods(c, &mut first)?;
            let waiting = c
                .prepare_cached(&format!(
                    "SELECT count(*) FROM track t WHERE {PLAYABLE} AND {}",
                    waiting()
                ))?
                .query_row([], |r| r.get(0))?;
            Ok(RulePreview { total, seconds, first, waiting })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher(limits: &str) -> Matcher {
        Matcher::new(&serde_json::from_str(limits).unwrap())
    }

    #[test]
    fn the_energy_decides_and_a_genre_helps() {
        let party = matcher(
            r#"{"energy_min": 7, "energy_max": 9, "genres": ["Salsa"], "not_genres": ["Metal"]}"#,
        );
        for (energy, genre, yes) in [
            (Some(6.5), "", true),
            (Some(6.4), "", false),
            (Some(8.0), "Techno", true),
            // Up to 2 points outside.
            (Some(4.5), "Salsa", true),
            (Some(4.4), "Salsa", false),
            (Some(10.0), "Pop", false),
            (Some(10.0), "Pop; Salsa", true),
            // Too short or too long to have an energy.
            (None, "", false),
            (None, "salsa", true),
            (Some(8.0), "Heavy Metal", false),
            (Some(8.0), "Salsa, Metal", false),
        ] {
            assert_eq!(party.accepts(energy, None, genre), yes, "{energy:?} {genre}");
        }
    }

    #[test]
    fn genres_are_complete_words() {
        let mood = matcher(r#"{"genres": ["House", "Hip-Hop", "Música Latina", "Pop"]}"#);
        for (genre, yes) in [
            ("Deep House", true),
            ("hip hop", true),
            ("Rock / musica latina", true),
            ("Synth-Pop", true),
            ("Popular", false),
            ("Latina", false),
            ("", false),
        ] {
            assert_eq!(mood.accepts(Some(5.0), None, genre), yes, "{genre}");
        }
    }

    #[test]
    fn a_tempo_is_a_limit_that_no_genre_moves() {
        let mood = matcher(r#"{"energy_min": 7, "tempo_max": 120, "genres": ["Salsa"]}"#);
        for (bpm, yes) in [(Some(120.4), true), (Some(120.5), false), (None, false)] {
            assert_eq!(mood.accepts(Some(8.0), bpm, "Salsa"), yes, "{bpm:?}");
        }
        assert!(matcher(r#"{"tempo_min": 100}"#).accepts(None, Some(100.0), ""));
    }

    #[test]
    fn without_limits_a_mood_is_only_given_by_hand() {
        for limits in ["{}", r#"{"not_genres": ["Metal"]}"#] {
            assert!(!matcher(limits).accepts(Some(5.0), Some(100.0), "Pop"));
        }
    }
}
