//! Which stations may use which folders.

use std::collections::BTreeMap;

use rusqlite::params;

use crate::Store;
use crate::db::Result;
use crate::library::{BPM, ENERGY, KEY};
use crate::moods::has_mood;

/// SQL that is true if track `t` belongs to a folder that `a` limits.
const LIMITED: &str =
    "(t.folder = a.folder OR substr(t.folder, 1, length(a.folder) + 1) = a.folder || '/')";

/// SQL that is true if stations may use track `t`. The stations are given as a comparison, for
/// example `= ?1`.
pub(crate) fn usable(stations: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM folder_access a WHERE {LIMITED} AND NOT EXISTS (
            SELECT 1 FROM folder_station x WHERE x.folder = a.folder AND x.station {stations}))"
    )
}

/// SQL that is true if track `t` belongs to playlist `p`: listed, or because of its folder or the
/// rules.
pub(crate) fn belongs() -> String {
    format!(
        "EXISTS (SELECT 1 FROM playlist o WHERE o.id = coalesce(p.source, p.id) AND (
            EXISTS (SELECT 1 FROM playlist_track l WHERE l.playlist = o.id AND l.track = t.id)
            OR (EXISTS (SELECT 1 FROM playlist_folder f WHERE f.playlist = o.id AND {IN_FOLDER})
                OR {}) AND NOT {EXCLUDED})
         AND {})",
        accepted("o.rules"),
        usable("= o.station")
    )
}

/// SQL that is true if somebody took track `t` out of playlist `o`. That only matters for songs
/// that nobody added by hand.
pub(crate) const EXCLUDED: &str =
    "EXISTS (SELECT 1 FROM playlist_excluded e WHERE e.playlist = o.id AND e.track = t.id)";

/// SQL that is true if track `t` is somewhere in folder `f`.
pub(crate) const IN_FOLDER: &str = "(f.folder = '' OR t.folder = f.folder
     OR substr(t.folder, 1, length(f.folder) + 1) = f.folder || '/')";

/// SQL that is true if track `t` fulfils rules, given as an expression. The moods are only looked
/// up for rules that ask for them.
pub(crate) fn accepted(rules: &str) -> String {
    format!(
        "({rules} != '[]' AND song_matches({rules}, {BPM}, {KEY}, t.genre, t.artist, t.year,
            t.folder, t.added_at, {ENERGY}, CASE WHEN instr({rules}, '\"type\":\"mood\"')
            THEN (SELECT coalesce(group_concat(m.id), '') FROM mood m WHERE {}) ELSE '' END))",
        has_mood()
    )
}

/// Tracks of playlist `?1` with their position and weight.
pub(crate) fn members() -> String {
    const OWNER: &str = "(SELECT coalesce(source, id) FROM playlist WHERE id = ?1)";
    let usable = usable("= o.station");
    let accepted = accepted("o.rules");
    format!(
        "SELECT t.id, l.position, l.weight FROM playlist o
         JOIN playlist_track l ON l.playlist = o.id JOIN track t ON t.id = l.track
         WHERE o.id = {OWNER} AND {usable}
         UNION ALL
         SELECT t.id, 1 << 40, 5 FROM playlist o JOIN track t
         WHERE o.id = {OWNER} AND {usable}
         AND (EXISTS (SELECT 1 FROM playlist_folder f WHERE f.playlist = o.id AND {IN_FOLDER})
            OR {accepted})
         AND NOT {EXCLUDED}
         AND t.id NOT IN (SELECT track FROM playlist_track WHERE playlist = {OWNER})"
    )
}

/// Folders with limits, and the stations that may use them. Folders inside inherit the limit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderRules(pub BTreeMap<String, Vec<i64>>);

/// Compared without case, because some file systems do not distinguish it.
fn contains(outer: &str, inner: &str) -> bool {
    let (outer, inner) = (outer.to_lowercase(), inner.to_lowercase());
    inner == outer || inner.strip_prefix(&outer).is_some_and(|rest| rest.starts_with('/'))
}

impl FolderRules {
    /// Whether one of the stations may use a folder.
    pub fn allow(&self, folder: &str, stations: &[i64]) -> bool {
        self.0
            .iter()
            .filter(|(limited, _)| contains(limited, folder))
            .all(|(_, allowed)| allowed.iter().any(|s| stations.contains(s)))
    }

    /// The stations that may use a folder. `None`: all of them.
    pub fn stations(&self, folder: &str) -> Option<Vec<i64>> {
        let limits = self.0.iter().filter(|(limited, _)| contains(limited, folder));
        limits.map(|(_, allowed)| allowed.clone()).reduce(|mut all, allowed| {
            all.retain(|s| allowed.contains(s));
            all
        })
    }

    /// Like `allow`, but also for everything inside.
    pub fn allow_all(&self, folder: &str, stations: &[i64]) -> bool {
        self.allow(folder, stations)
            && self
                .0
                .iter()
                .filter(|(limited, _)| folder.is_empty() || contains(folder, limited))
                .all(|(_, allowed)| allowed.iter().any(|s| stations.contains(s)))
    }
}

impl Store {
    pub fn folder_rules(&self) -> Result<FolderRules> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT a.folder, x.station FROM folder_access a
                 LEFT JOIN folder_station x ON x.folder = a.folder ORDER BY a.folder, x.station",
            )?;
            let mut rules = FolderRules::default();
            let mut rows = s.query([])?;
            while let Some(r) = rows.next()? {
                let stations = rules.0.entry(r.get(0)?).or_default();
                stations.extend(r.get::<_, Option<i64>>(1)?);
            }
            Ok(rules)
        })
    }

    /// Limits a folder to some stations. `None` lifts the limit.
    pub fn set_folder_stations(&self, folder: &str, stations: Option<&[i64]>) -> Result<()> {
        self.write(|t| {
            t.execute("DELETE FROM folder_access WHERE folder = ?1", [folder])?;
            if let Some(stations) = stations {
                t.execute("INSERT INTO folder_access VALUES (?1)", [folder])?;
                for station in stations {
                    t.execute(
                        "INSERT OR IGNORE INTO folder_station VALUES (?1, ?2)",
                        params![folder, station],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// Forgets the limits of a deleted folder, unless tracks from it wait in the trash.
    pub fn forget_folder(&self, folder: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                &format!(
                    "DELETE FROM folder_access AS a
                     WHERE (a.folder = ?1 OR substr(a.folder, 1, length(?1) + 1) = ?1 || '/')
                     AND NOT EXISTS (SELECT 1 FROM track t WHERE {LIMITED})
                     -- Downloads make the folder again, also those that somebody tries again later.
                     AND NOT EXISTS (SELECT 1 FROM download_batch t WHERE {LIMITED})
                     AND NOT EXISTS (SELECT 1 FROM watch t WHERE {LIMITED})
                     AND NOT EXISTS (SELECT 1 FROM (SELECT folder FROM split
                        UNION ALL SELECT target FROM split) t WHERE {LIMITED})"
                ),
                [folder],
            )?;
            Ok(())
        })
    }

    /// Those of the given tracks that none of the stations may use. With `playing`, tracks that they
    /// receive through a playlist of another station count as usable.
    pub fn unusable_tracks(
        &self,
        tracks: &[i64],
        stations: &[i64],
        playing: bool,
    ) -> Result<Vec<i64>> {
        let received = if playing {
            format!(
                "AND NOT EXISTS (SELECT 1 FROM playlist p WHERE p.source IS NOT NULL
                 AND p.station IN (SELECT value FROM json_each(?2)) AND {})",
                belongs()
            )
        } else {
            String::new()
        };
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT t.id FROM track t WHERE t.id IN (SELECT value FROM json_each(?1))
                 AND NOT {} {received}",
                usable("IN (SELECT value FROM json_each(?2))")
            ))?;
            let rows = s.query_map(
                [serde_json::to_string(tracks)?, serde_json::to_string(stations)?],
                |r| r.get(0),
            )?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }
}
