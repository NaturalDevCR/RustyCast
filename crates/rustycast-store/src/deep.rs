//! The same exclusions govern the library, automatic imports and the durable queue.
use crate::{
    Store,
    db::{Json, Result},
    rules::{Prepared, genres, inside},
};
use rusqlite::{Connection, OptionalExtension, functions::FunctionFlags, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct DeepExclusions {
    pub folders: String,
    pub files: String,
    pub artists: String,
    pub genres: String,
    pub min_seconds: u16,
    pub max_seconds: u16,
}

impl Default for DeepExclusions {
    fn default() -> Self {
        Self {
            folders: String::new(),
            files: String::new(),
            artists: String::new(),
            genres: String::new(),
            min_seconds: 30,
            max_seconds: 600,
        }
    }
}

fn lines(s: &str) -> impl Iterator<Item = &str> {
    s.lines().map(str::trim).filter(|line| !line.is_empty())
}

impl DeepExclusions {
    pub fn valid(&self) -> bool {
        (30..=600).contains(&self.min_seconds)
            && (self.min_seconds..=600).contains(&self.max_seconds)
            && [&self.folders, &self.files, &self.artists, &self.genres]
                .into_iter()
                .all(|s| s.len() <= 8192 && !s.contains('\0') && lines(s).count() <= 200)
            && lines(&self.folders).chain(lines(&self.files)).all(|p| {
                !p.starts_with('/') && !p.split('/').any(|part| matches!(part, "." | ".."))
            })
    }
}

// Only '*' is special. Match literal punctuation and anchor both ends.
fn matches(pattern: &str, value: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else { return pattern == value };
    let Some(mut value) = value.strip_prefix(prefix) else { return false };
    let mut parts = rest.split('*');
    let suffix = parts.next_back().unwrap_or_default();
    let Some(middle) = value.strip_suffix(suffix) else { return false };
    value = middle;
    for part in parts {
        let Some((_, tail)) = value.split_once(part) else { return false };
        value = tail;
    }
    true
}

struct Matcher {
    folders: Vec<String>,
    files: Vec<String>,
    artists: Vec<String>,
    genres: Vec<String>,
    duration: std::ops::RangeInclusive<f64>,
}
impl Matcher {
    fn new(r: DeepExclusions) -> Self {
        let patterns = |s: &str| lines(s).map(str::to_lowercase).collect();
        Self {
            folders: lines(&r.folders).map(|p| p.trim_end_matches('/').to_lowercase()).collect(),
            files: patterns(&r.files),
            artists: patterns(&r.artists),
            genres: patterns(&r.genres),
            duration: f64::from(r.min_seconds)..=f64::from(r.max_seconds),
        }
    }
    fn excludes(&self, path: &str, artist: &str, genre: &str, duration: f64) -> bool {
        if !self.duration.contains(&duration) {
            return true;
        }
        if !self.folders.is_empty() || !self.files.is_empty() {
            let path = path.to_lowercase();
            let (folder, file) = path.rsplit_once('/').unwrap_or(("", &path));
            if self.folders.iter().any(|f| inside(folder, f))
                || self.files.iter().any(|p| matches(p, if p.contains('/') { &path } else { file }))
            {
                return true;
            }
        }
        let any = |patterns: &[String], text: &str| {
            let text = text.trim().to_lowercase();
            patterns.iter().any(|p| matches(p, &text))
        };
        (!self.artists.is_empty() && any(&self.artists, artist))
            || (!self.genres.is_empty() && genres(genre).any(|g| any(&self.genres, g)))
    }
}

pub(crate) fn register(c: &Connection) -> rusqlite::Result<()> {
    let known = Prepared::new("deep analysis exclusions", Matcher::new);
    c.create_scalar_function("deep_excluded", 5, FunctionFlags::SQLITE_UTF8, move |x| {
        Ok(known.get(x.get_raw(0).as_str()?).excludes(
            x.get_raw(1).as_str()?,
            x.get_raw(2).as_str()?,
            x.get_raw(3).as_str()?,
            x.get(4)?,
        ))
    })
}

pub(crate) const EXCLUDED: &str = "deep_excluded(
    coalesce((SELECT json_extract(value,'$.exclusions') FROM setting WHERE key='deep'),'{}'),
    t.path,t.artist,t.genre,coalesce(t.duration,0))";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeepState {
    Done,
    Queued,
    Excluded,
    Eligible,
}

pub(crate) fn filter(value: &'static str) -> String {
    format!("({}) = '{value}'", state())
}

pub(crate) fn state() -> String {
    format!("CASE
        WHEN t.analysis!='done' THEN NULL
        WHEN EXISTS (SELECT 1 FROM track_structure s WHERE s.track=t.id AND s.model IS NOT NULL) THEN 'done'
        WHEN t.missing_since IS NOT NULL OR t.trashed_at IS NOT NULL OR t.content_hash IS NULL
             OR t.duration NOT BETWEEN 30 AND 600 OR t.duration IS NULL
             OR NOT EXISTS (SELECT 1 FROM track_structure s WHERE s.track=t.id) THEN NULL
        WHEN {EXCLUDED} THEN 'excluded'
        WHEN EXISTS (SELECT 1 FROM deep_queue q WHERE q.track=t.id AND q.identity=t.content_hash) THEN 'queued'
        ELSE 'eligible' END")
}

#[derive(Clone, Serialize, ToSchema)]
pub struct DeepTrack {
    pub title: String,
    pub artist: String,
    pub path: String,
}

impl Store {
    pub fn deep_track(
        &self,
        id: Option<i64>,
        stations: Option<&[i64]>,
    ) -> Result<Option<DeepTrack>> {
        let Some(id) = id else { return Ok(None) };
        let allowed = crate::folders::usable("IN (SELECT value FROM json_each(?2))");
        self.read(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT t.title,t.artist,t.path FROM track t
            WHERE t.id=?1 AND (?2 IS NULL OR {allowed})"
                ),
                params![id, stations.map(Json)],
                |r| Ok(DeepTrack { title: r.get(0)?, artist: r.get(1)?, path: r.get(2)? }),
            )
            .optional()?)
        })
    }

    /// Commit the new policy and trim waiting work together. The current job may finish.
    pub fn save_deep_settings(&self, settings: &impl Serialize, running: &[i64]) -> Result<()> {
        self.write(|t| {
            t.execute("INSERT OR REPLACE INTO setting VALUES ('deep',?1)", [Json(settings)])?;
            t.execute(
                &format!(
                    "DELETE FROM deep_queue WHERE track NOT IN (SELECT value FROM json_each(?1))
                AND EXISTS (SELECT 1 FROM track t WHERE t.id=deep_queue.track AND {EXCLUDED})"
                ),
                [Json(running)],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusion_rules_match_whole_paths_and_individual_tags() {
        let rules = Matcher::new(DeepExclusions {
            folders: "FX/Ads/\n Voces ".into(),
            files: "*.WAV\n*ID-*live*.mp3\nOne/Spot.ogg\n[DJ].mp3".into(),
            artists: "Björk\n*radio*".into(),
            genres: "house\nspoken*".into(),
            min_seconds: 60,
            max_seconds: 240,
        });
        for path in [
            "fx/ADS/sub/a.mp3",
            "Voces/a.mp3",
            "test.wav",
            "a/id-X Live-01.mp3",
            "one/spot.ogg",
            "[DJ].mp3",
        ] {
            assert!(rules.excludes(path, "", "", 120.), "{path}");
        }
        for path in ["FX/AdsPlus/a.mp3", "Voces.mp3", "two/spot.ogg", "abc.wav.mp3", "dj.mp3"] {
            assert!(!rules.excludes(path, "", "", 120.), "{path}");
        }
        assert!(rules.excludes("a", "BJÖRK", "", 120.));
        assert!(rules.excludes("a", "FM Radio", "", 120.));
        assert!(rules.excludes("a", "", "Pop; House", 120.));
        assert!(rules.excludes("a", "", "Spoken word", 120.));
        for n in [59.9, 60., 240., 240.1] {
            assert_eq!(rules.excludes("a", "DJ", "Deep House", n), !(60.0..=240.0).contains(&n));
        }
    }
}
