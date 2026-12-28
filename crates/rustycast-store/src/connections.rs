//! Which playlists songs and folders belong to.

use std::collections::BTreeMap;

use rusqlite::params;
use serde::Serialize;
use utoipa::ToSchema;

use crate::Store;
use crate::db::Result;
use crate::folders::{EXCLUDED, IN_FOLDER, accepted, belongs, usable};

/// A playlist that contains a song.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct TrackPlaylist {
    pub playlist: i64,
    pub station: i64,
    pub name: String,
    pub enabled: bool,
    /// Somebody added the song itself.
    pub listed: bool,
    /// The folder of the playlist that contains the song. An empty text is the main folder.
    pub folder: Option<String>,
    /// The song fulfils the rules of the playlist.
    pub rules: bool,
}

/// A playlist that contains songs of a folder.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct FolderPlaylist {
    pub playlist: i64,
    pub station: i64,
    pub name: String,
    pub enabled: bool,
    /// The folder of the playlist that brings all songs, now and later: this one, or one around
    /// it. An empty text is the main folder.
    pub folder: Option<String>,
    /// Songs from here and from folders inside that belong to the playlist, for whatever reason.
    pub tracks: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct TrackConnections {
    pub track: i64,
    pub playlists: Vec<TrackPlaylist>,
}

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct FolderConnections {
    pub folder: String,
    pub playlists: Vec<FolderPlaylist>,
}

/// Whether a folder is another one or somewhere inside of it.
fn within(outer: &str, inner: &str) -> bool {
    outer.is_empty()
        || inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// SQL for the stations whose playlists count: those of `?1`, or all if it is `null`.
const SEEN: &str = "(?1 IS NULL OR p.station IN (SELECT value FROM json_each(?1)))";

/// SQL that sorts playlists `p` like the panel does: by station, then by name.
const SORTED: &str = "(SELECT name FROM station WHERE id = p.station) COLLATE NOCASE, p.station,
     p.name COLLATE NOCASE, p.id";

impl Store {
    /// The playlists of some songs. With `stations`, only playlists of these.
    pub fn track_playlists(
        &self,
        tracks: &[i64],
        stations: Option<&[i64]>,
    ) -> Result<Vec<TrackConnections>> {
        let accepted = accepted("o.rules");
        let usable = usable("= o.station");
        let sql = format!(
            "SELECT * FROM (
                SELECT t.id, p.id, p.station, p.name, p.enabled,
                    EXISTS (SELECT 1 FROM playlist_track l WHERE l.playlist = o.id
                        AND l.track = t.id) AS listed,
                    (SELECT f.folder FROM playlist_folder f WHERE f.playlist = o.id
                        AND {IN_FOLDER} ORDER BY length(f.folder) DESC LIMIT 1) AS folder,
                    {accepted} AS rules, {EXCLUDED} AS excluded
                FROM playlist p JOIN playlist o ON o.id = coalesce(p.source, p.id)
                JOIN track t ON t.id IN (SELECT value FROM json_each(?2))
                WHERE {SEEN} AND {usable} ORDER BY {SORTED}
             ) WHERE listed OR (folder IS NOT NULL OR rules) AND NOT excluded"
        );
        let mut found: BTreeMap<i64, Vec<TrackPlaylist>> = BTreeMap::new();
        self.read(|c| {
            let args = params![stations.map(serde_json::to_string).transpose()?, json(tracks)?];
            let mut s = c.prepare_cached(&sql)?;
            let mut rows = s.query(args)?;
            while let Some(r) = rows.next()? {
                found.entry(r.get(0)?).or_default().push(TrackPlaylist {
                    playlist: r.get(1)?,
                    station: r.get(2)?,
                    name: r.get(3)?,
                    enabled: r.get(4)?,
                    listed: r.get(5)?,
                    folder: r.get(6)?,
                    rules: r.get(7)?,
                });
            }
            Ok(())
        })?;
        let of = |&track: &i64| TrackConnections {
            track,
            playlists: found.get(&track).cloned().unwrap_or_default(),
        };
        Ok(tracks.iter().map(of).collect())
    }

    /// The playlists of some folders with everything inside. With `stations`, only playlists of
    /// these.
    pub fn folder_playlists(
        &self,
        folders: &[String],
        stations: Option<&[i64]>,
    ) -> Result<Vec<FolderConnections>> {
        let mut inside: Vec<String> = self.track_folders()?.into_keys().collect();
        inside.retain(|f| folders.iter().any(|outer| within(outer, f)));
        let stations = stations.map(serde_json::to_string).transpose()?;
        let (all, counts, connected) = self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT p.id, p.station, p.name, p.enabled, coalesce(p.source, p.id)
                 FROM playlist p WHERE {SEEN} ORDER BY {SORTED}"
            ))?;
            let rows = s.query_map([&stations], |r| {
                let playlist = FolderPlaylist {
                    playlist: r.get(0)?,
                    station: r.get(1)?,
                    name: r.get(2)?,
                    enabled: r.get(3)?,
                    folder: None,
                    tracks: 0,
                };
                Ok((playlist, r.get::<_, i64>(4)?))
            })?;
            let all: Vec<_> = rows.collect::<rusqlite::Result<_>>()?;
            // Shared playlists contain the same songs, so that only the originals are asked.
            let owners: Vec<i64> = all.iter().map(|x| x.1).collect();
            let mut s = c.prepare_cached(&format!(
                "SELECT p.id, t.folder, count(*) FROM playlist p JOIN track t
                 WHERE p.id IN (SELECT value FROM json_each(?1))
                 AND t.folder IN (SELECT value FROM json_each(?2)) AND t.trashed_at IS NULL
                 AND {} GROUP BY p.id, t.folder",
                belongs()
            ))?;
            let rows = s.query_map(params![json(&owners)?, json(&inside)?], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            let counts: Vec<(i64, String, i64)> = rows.collect::<rusqlite::Result<_>>()?;
            let mut s = c.prepare_cached("SELECT playlist, folder FROM playlist_folder")?;
            let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let connected: Vec<(i64, String)> = rows.collect::<rusqlite::Result<_>>()?;
            Ok((all, counts, connected))
        })?;
        let of = |folder: &String| {
            let playlists = all.iter().filter_map(|(playlist, owner)| {
                let around = connected.iter().filter(|(p, f)| p == owner && within(f, folder));
                let counted = counts.iter().filter(|(p, f, _)| p == owner && within(folder, f));
                let playlist = FolderPlaylist {
                    folder: around.map(|x| x.1.clone()).max_by_key(String::len),
                    tracks: counted.map(|x| x.2).sum(),
                    ..playlist.clone()
                };
                (playlist.folder.is_some() || playlist.tracks > 0).then_some(playlist)
            });
            FolderConnections { folder: folder.clone(), playlists: playlists.collect() }
        };
        Ok(folders.iter().map(of).collect())
    }
}

fn json<T: Serialize>(list: &[T]) -> Result<String> {
    Ok(serde_json::to_string(list)?)
}
