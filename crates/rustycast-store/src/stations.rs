use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use rustycast_dsp::DspSettings;
use rustycast_scheduler::{State, same_mood};

use crate::db::{Json, Result, found, unique};
use crate::folders::{belongs, members};
use crate::library::{PLAYABLE, SECONDS};
use crate::*;

fn station(r: &Row) -> rusqlite::Result<Station> {
    Ok(Station {
        id: r.get("id")?,
        slug: r.get("slug")?,
        name: r.get("name")?,
        description: r.get("description")?,
        enabled: r.get("enabled")?,
        paused: r.get("paused")?,
        volume: r.get("volume")?,
        settings: r.get::<_, Json<_>>("settings")?.0,
        dsp: r.get::<_, Json<_>>("dsp")?.0,
        access: r.get::<_, Json<_>>("access")?.0,
    })
}

fn link(r: &Row) -> rusqlite::Result<PlaylistLink> {
    Ok(PlaylistLink { playlist: r.get(0)?, station: r.get(1)?, name: r.get(2)? })
}

/// Gives playlists a copy of the tracks that they took from another one. `which` selects them.
fn release(t: &Transaction, which: &str, id: i64) -> Result<()> {
    t.execute(
        &format!(
            "INSERT OR IGNORE INTO playlist_track (playlist, track, position, weight)
             SELECT p.id, l.track, l.position, l.weight FROM playlist p
             JOIN playlist_track l ON l.playlist = p.source WHERE p.{which}"
        ),
        [id],
    )?;
    t.execute(
        &format!(
            "INSERT OR IGNORE INTO playlist_folder (playlist, folder)
             SELECT p.id, f.folder FROM playlist p
             JOIN playlist_folder f ON f.playlist = p.source WHERE p.{which}"
        ),
        [id],
    )?;
    t.execute(
        &format!(
            "INSERT OR IGNORE INTO playlist_excluded (playlist, track)
             SELECT p.id, e.track FROM playlist p
             JOIN playlist_excluded e ON e.playlist = p.source WHERE p.{which}"
        ),
        [id],
    )?;
    t.execute(
        &format!(
            "UPDATE playlist SET rules = (SELECT o.rules FROM playlist o WHERE o.id = playlist.source),
             source = NULL WHERE {which} AND source IS NOT NULL"
        ),
        [id],
    )?;
    Ok(())
}

fn readmit(t: &Transaction, id: i64, tracks: &[i64]) -> Result<()> {
    let mut s = t.prepare("DELETE FROM playlist_excluded WHERE playlist = ?1 AND track = ?2")?;
    for track in tracks {
        s.execute([id, *track])?;
    }
    Ok(())
}

fn playlist(c: &Connection, r: &Row) -> Result<Playlist> {
    let id: i64 = r.get("id")?;
    let source: Option<i64> = r.get("source")?;
    let folders = c
        .prepare_cached("SELECT folder FROM playlist_folder WHERE playlist = ?1 ORDER BY folder")?
        .query_map([source.unwrap_or(id)], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let (tracks, seconds) = c
        .prepare_cached(&format!(
            "SELECT count(*), coalesce(sum({SECONDS}), 0.0)
             FROM ({}) m JOIN track t ON t.id = m.id WHERE {PLAYABLE}",
            members()
        ))?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let rules: String = c
        .prepare_cached("SELECT rules FROM playlist WHERE id = ?1")?
        .query_row([source.unwrap_or(id)], |r| r.get(0))?;
    let source = c
        .prepare_cached("SELECT id, station, name FROM playlist WHERE id = ?1")?
        .query_row([source], link)
        .optional()?;
    let shared_with = c
        .prepare_cached("SELECT id, station, name FROM playlist WHERE source = ?1 ORDER BY id")?
        .query_map([id], link)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Playlist {
        id,
        station: r.get("station")?,
        name: r.get("name")?,
        enabled: r.get("enabled")?,
        settings: r.get::<_, Json<_>>("settings")?.0,
        folders,
        // Without readable rules, no track belongs to it because of them.
        rules: serde_json::from_str(&rules).unwrap_or_default(),
        tracks,
        seconds,
        source,
        shared_with,
    })
}

fn clockwheel(r: &Row) -> rusqlite::Result<Clockwheel> {
    Ok(Clockwheel {
        id: r.get("id")?,
        station: r.get("station")?,
        name: r.get("name")?,
        enabled: r.get("enabled")?,
        settings: r.get::<_, Json<_>>("settings")?.0,
    })
}

impl Store {
    pub fn stations(&self) -> Result<Vec<Station>> {
        self.read(|c| {
            let mut s =
                c.prepare_cached("SELECT * FROM station ORDER BY name COLLATE NOCASE, id")?;
            Ok(s.query_map([], station)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn station(&self, id: i64) -> Result<Station> {
        self.read(|c| {
            let s = c.query_row("SELECT * FROM station WHERE id = ?1", [id], station).optional()?;
            s.ok_or(StoreError::NotFound)
        })
    }

    pub fn create_station(&self, slug: &str, name: &str) -> Result<Station> {
        let id = self.write(|t| {
            t.execute(
                "INSERT INTO station (slug, name, settings, dsp, access, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    slug,
                    name,
                    Json(StationSettings::default()),
                    Json(DspSettings::default()),
                    Json(StationAccess::default()),
                    now()
                ],
            )
            .map_err(unique("this address"))?;
            Ok(t.last_insert_rowid())
        })?;
        self.station(id)
    }

    /// Saves everything except `dsp`, `access` and the playback state.
    pub fn update_station(&self, s: &Station) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE station SET slug = ?2, name = ?3, description = ?4, enabled = ?5, settings = ?6
                 WHERE id = ?1",
                params![s.id, s.slug, s.name, s.description, s.enabled, Json(&s.settings)],
            )
            .map_err(unique("this address"))
            .and_then(found)
        })
    }

    pub fn delete_station(&self, id: i64) -> Result<()> {
        self.write(|t| {
            release(t, "source IN (SELECT id FROM playlist WHERE station = ?1)", id)?;
            found(t.execute("DELETE FROM station WHERE id = ?1", [id])?)
        })
    }

    pub fn set_station_dsp(&self, id: i64, dsp: &DspSettings) -> Result<()> {
        self.write(|t| {
            found(t.execute("UPDATE station SET dsp = ?2 WHERE id = ?1", params![id, Json(dsp)])?)
        })
    }

    pub fn set_station_access(&self, id: i64, access: &StationAccess) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE station SET access = ?2 WHERE id = ?1",
                params![id, Json(access)],
            )?)
        })
    }

    pub fn set_station_volume(&self, id: i64, volume: f32) -> Result<()> {
        self.write(|t| {
            found(t.execute("UPDATE station SET volume = ?2 WHERE id = ?1", params![id, volume])?)
        })
    }

    pub fn set_station_paused(&self, id: i64, paused: bool) -> Result<()> {
        self.write(|t| {
            found(t.execute("UPDATE station SET paused = ?2 WHERE id = ?1", params![id, paused])?)
        })
    }

    pub fn planner_state(&self, station: i64) -> Result<Option<State>> {
        self.read(|c| {
            let json: Option<String> =
                c.query_row("SELECT planner FROM station WHERE id = ?1", [station], |r| r.get(0))?;
            // A state from another version is no reason to stay silent.
            Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
        })
    }

    pub fn set_planner_state(&self, station: i64, state: &State) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE station SET planner = ?2 WHERE id = ?1",
                params![station, Json(state)],
            )?;
            Ok(())
        })
    }

    pub fn playlists(&self, station: i64) -> Result<Vec<Playlist>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT * FROM playlist WHERE station = ?1 ORDER BY name COLLATE NOCASE, id",
            )?;
            let mut rows = s.query([station])?;
            let mut result = Vec::new();
            while let Some(row) = rows.next()? {
                result.push(playlist(c, row)?);
            }
            Ok(result)
        })
    }

    pub fn playlist(&self, id: i64) -> Result<Playlist> {
        self.read(|c| {
            let mut s = c.prepare_cached("SELECT * FROM playlist WHERE id = ?1")?;
            let mut rows = s.query([id])?;
            rows.next()?.map(|r| playlist(c, r)).ok_or(StoreError::NotFound)?
        })
    }

    pub fn create_playlist(
        &self,
        station: i64,
        name: &str,
        settings: &PlaylistSettings,
    ) -> Result<Playlist> {
        let id = self.write(|t| {
            t.execute(
                "INSERT INTO playlist (station, name, settings) VALUES (?1, ?2, ?3)",
                params![station, name, Json(settings)],
            )?;
            Ok(t.last_insert_rowid())
        })?;
        self.playlist(id)
    }

    pub fn update_playlist(
        &self,
        id: i64,
        name: &str,
        enabled: bool,
        settings: &PlaylistSettings,
    ) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE playlist SET name = ?2, enabled = ?3, settings = ?4 WHERE id = ?1",
                params![id, name, enabled, Json(settings)],
            )?)
        })
    }

    pub fn set_playlist_enabled(&self, id: i64, enabled: bool) -> Result<()> {
        self.write(|t| {
            found(
                t.execute("UPDATE playlist SET enabled = ?2 WHERE id = ?1", params![id, enabled])?,
            )
        })
    }

    /// All moods of the playlists of a station, each in one spelling.
    pub fn moods(&self, station: i64) -> Result<Vec<String>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT DISTINCT m.value FROM playlist, json_each(playlist.settings, '$.moods') m
                 WHERE station = ?1 ORDER BY m.value COLLATE NOCASE, m.value",
            )?;
            let mut moods: Vec<String> = Vec::new();
            for mood in s.query_map([station], |r| r.get::<_, String>(0))? {
                let mood = mood?;
                if !moods.iter().any(|m| same_mood(m, &mood)) {
                    moods.push(mood);
                }
            }
            Ok(moods)
        })
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.write(|t| {
            release(t, "source = ?1", id)?;
            found(t.execute("DELETE FROM playlist WHERE id = ?1", [id])?)
        })
    }

    /// Plays the tracks of another playlist from now on.
    pub fn link_playlist(&self, id: i64, source: i64) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE playlist SET source = (SELECT coalesce(source, id) FROM playlist WHERE id = ?2)
                 WHERE id = ?1 AND id != ?2",
                [id, source],
            )?)
        })
    }

    /// Replaces the link to another playlist by a copy of its tracks.
    pub fn unlink_playlist(&self, id: i64) -> Result<()> {
        self.write(|t| release(t, "id = ?1", id))
    }

    pub fn set_playlist_folders(&self, id: i64, folders: &[String]) -> Result<()> {
        self.write(|t| {
            t.execute("DELETE FROM playlist_folder WHERE playlist = ?1", [id])?;
            for folder in folders {
                t.execute(
                    "INSERT OR IGNORE INTO playlist_folder VALUES (?1, ?2)",
                    params![id, folder],
                )?;
            }
            Ok(())
        })
    }

    /// Adds tracks at the end, also those that were taken out before. Those already listed stay
    /// where they are.
    pub fn add_playlist_tracks(&self, id: i64, tracks: &[i64]) -> Result<()> {
        self.write(|t| {
            let mut insert = t.prepare(
                "INSERT OR IGNORE INTO playlist_track (playlist, track, position)
                 SELECT ?1, id, 1 + coalesce((SELECT max(position) FROM playlist_track WHERE playlist = ?1), 0)
                 FROM track WHERE id = ?2",
            )?;
            for track in tracks {
                insert.execute([id, *track])?;
            }
            readmit(t, id, tracks)
        })
    }

    /// Takes tracks out. Those that would remain because of a folder or a rule are remembered, so
    /// that they stay out.
    pub fn remove_playlist_tracks(&self, id: i64, tracks: &[i64]) -> Result<()> {
        self.write(|t| {
            let mut delete =
                t.prepare("DELETE FROM playlist_track WHERE playlist = ?1 AND track = ?2")?;
            let mut exclude = t.prepare(&format!(
                "INSERT OR IGNORE INTO playlist_excluded (playlist, track)
                 SELECT p.id, t.id FROM playlist p, track t WHERE p.id = ?1 AND t.id = ?2 AND {}",
                belongs()
            ))?;
            for track in tracks {
                delete.execute([id, *track])?;
                exclude.execute([id, *track])?;
            }
            Ok(())
        })
    }

    /// Tracks that were taken out of a playlist, although its folders or rules bring them.
    pub fn excluded_tracks(&self, id: i64) -> Result<Vec<Track>> {
        let ids: Vec<i64> = self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT t.id FROM playlist_excluded e JOIN track t ON t.id = e.track
                 WHERE e.playlist = (SELECT coalesce(source, id) FROM playlist WHERE id = ?1)
                 AND t.trashed_at IS NULL ORDER BY t.title COLLATE NOCASE, t.id",
            )?;
            Ok(s.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })?;
        ids.into_iter().map(|id| self.track(id)).collect()
    }

    /// Lets the folders and rules of a playlist decide about these tracks again.
    pub fn readmit_playlist_tracks(&self, id: i64, tracks: &[i64]) -> Result<()> {
        self.write(|t| readmit(t, id, tracks))
    }

    /// Sets a new order. Listed tracks that are not mentioned follow in their old order.
    pub fn order_playlist_tracks(&self, id: i64, tracks: &[i64]) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE playlist_track SET position = position + ?2 WHERE playlist = ?1",
                params![id, tracks.len() as i64 + 1],
            )?;
            let mut update = t.prepare(
                "UPDATE playlist_track SET position = ?3 WHERE playlist = ?1 AND track = ?2",
            )?;
            for (i, track) in tracks.iter().enumerate() {
                update.execute([id, *track, i as i64 + 1])?;
            }
            Ok(())
        })
    }

    pub fn set_playlist_track_weight(&self, id: i64, track: i64, weight: u32) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE playlist_track SET weight = ?3 WHERE playlist = ?1 AND track = ?2",
                params![id, track, weight],
            )?)
        })
    }

    pub fn clockwheels(&self, station: i64) -> Result<Vec<Clockwheel>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT * FROM clockwheel WHERE station = ?1 ORDER BY name COLLATE NOCASE, id",
            )?;
            Ok(s.query_map([station], clockwheel)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn clockwheel(&self, id: i64) -> Result<Clockwheel> {
        self.read(|c| {
            let w = c
                .query_row("SELECT * FROM clockwheel WHERE id = ?1", [id], clockwheel)
                .optional()?;
            w.ok_or(StoreError::NotFound)
        })
    }

    pub fn create_clockwheel(
        &self,
        station: i64,
        name: &str,
        settings: &ClockwheelSettings,
    ) -> Result<Clockwheel> {
        let id = self.write(|t| {
            t.execute(
                "INSERT INTO clockwheel (station, name, settings) VALUES (?1, ?2, ?3)",
                params![station, name, Json(settings)],
            )?;
            Ok(t.last_insert_rowid())
        })?;
        self.clockwheel(id)
    }

    pub fn update_clockwheel(
        &self,
        id: i64,
        name: &str,
        enabled: bool,
        s: &ClockwheelSettings,
    ) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE clockwheel SET name = ?2, enabled = ?3, settings = ?4 WHERE id = ?1",
                params![id, name, enabled, Json(s)],
            )?)
        })
    }

    pub fn delete_clockwheel(&self, id: i64) -> Result<()> {
        self.write(|t| found(t.execute("DELETE FROM clockwheel WHERE id = ?1", [id])?))
    }

    /// Whether tracks of a playlist play with this preset.
    pub fn is_preset_used(&self, id: &str) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS (SELECT 1 FROM playlist
                 WHERE json_extract(settings, '$.preset') = ?1)",
                [id],
                |r| r.get(0),
            )?)
        })
    }

    pub fn presets(&self) -> Result<Vec<(i64, String, DspSettings)>> {
        self.read(|c| {
            let mut s =
                c.prepare_cached("SELECT id, name, dsp FROM preset ORDER BY name COLLATE NOCASE")?;
            let rows =
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Json<_>>(2)?.0)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Creates a preset, or replaces the one with the same name.
    pub fn save_preset(&self, name: &str, dsp: &DspSettings) -> Result<i64> {
        self.write(|t| {
            Ok(t.query_row(
                "INSERT INTO preset (name, dsp) VALUES (?1, ?2)
                 ON CONFLICT (name) DO UPDATE SET name = excluded.name, dsp = excluded.dsp RETURNING id",
                params![name, Json(dsp)],
                |r| r.get(0),
            )?)
        })
    }

    pub fn delete_preset(&self, id: i64) -> Result<()> {
        self.write(|t| found(t.execute("DELETE FROM preset WHERE id = ?1", [id])?))
    }
}
