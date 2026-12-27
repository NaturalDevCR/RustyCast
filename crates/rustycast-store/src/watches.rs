//! Playlists whose new songs are downloaded by themselves.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Row, Transaction, params};
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::Source;
use rustycast_downloads::song::Song;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::{Json, Result, found};
use crate::downloads::{DownloadOptions, NewBatch, insert_batch, name, named, stations, visible};
use crate::{Store, now};

/// Why a playlist is not looked at any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatchPause {
    /// Somebody wanted it.
    Person,
    /// The account it belongs to was deleted.
    OwnerGone,
    /// That account may not download any more.
    OwnerRole,
    /// That account may not use the folder any more.
    Folder,
    /// The station playlist is gone, or cannot be used any more.
    Playlist,
    /// Other sites were turned off, or that account may not use them.
    OtherSites,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Watch {
    pub id: i64,
    pub title: String,
    pub link: String,
    pub source: Source,
    pub options: DownloadOptions,
    /// Hours between two looks at it.
    pub every: u32,
    /// The account with whose permissions it downloads.
    pub owner: Option<String>,
    #[serde(skip)]
    pub owner_id: Option<i64>,
    pub created_at: i64,
    pub checked_at: Option<i64>,
    pub next_at: i64,
    pub paused: Option<WatchPause>,
    /// Why the last look failed.
    pub error: Option<FailureKind>,
    pub message: String,
    /// Only a part of the playlist can be read, so new songs can be missed.
    pub incomplete: bool,
    /// How many songs were seen in it so far.
    pub songs: i64,
}

pub struct NewWatch<'a> {
    pub title: &'a str,
    pub link: &'a str,
    pub source: Source,
    /// With the folder where the files go.
    pub options: &'a DownloadOptions,
    pub every: u32,
    pub owner: i64,
    pub incomplete: bool,
}

const WATCHES: &str = "SELECT t.*, u.name AS owner_name,
        (SELECT count(*) FROM watch_item i WHERE i.watch = t.id) AS songs
     FROM watch t LEFT JOIN user u ON u.id = t.owner";

fn optional<T: serde::de::DeserializeOwned>(r: &Row, column: &str) -> rusqlite::Result<Option<T>> {
    match r.get::<_, Option<String>>(column)? {
        Some(_) => named(r, column).map(Some),
        None => Ok(None),
    }
}

fn watch(r: &Row) -> rusqlite::Result<Watch> {
    let options = r.get::<_, Json<DownloadOptions>>("options")?.0;
    Ok(Watch {
        id: r.get("id")?,
        title: r.get("title")?,
        link: r.get("link")?,
        source: named(r, "source")?,
        // Folders can be moved.
        options: DownloadOptions { folder: r.get("folder")?, subfolder: false, ..options },
        every: r.get("every")?,
        owner: r.get("owner_name")?,
        owner_id: r.get("owner")?,
        created_at: r.get("created_at")?,
        checked_at: r.get("checked_at")?,
        next_at: r.get("next_at")?,
        paused: optional(r, "paused")?,
        error: optional(r, "error")?,
        message: r.get("message")?,
        incomplete: r.get("incomplete")?,
        songs: r.get("songs")?,
    })
}

/// Remembers songs, and gives those that were never seen before.
fn see<'a>(t: &Transaction, watch: i64, songs: &'a [Song]) -> Result<Vec<&'a Song>> {
    let mut insert =
        t.prepare("INSERT OR IGNORE INTO watch_item (watch, source_id) VALUES (?1, ?2)")?;
    let mut new = Vec::new();
    for song in songs {
        if insert.execute(params![watch, song.id])? > 0 {
            new.push(song);
        }
    }
    Ok(new)
}

/// Puts songs of a playlist into the queue.
fn queue(t: &Transaction, id: i64, songs: &[&Song]) -> Result<()> {
    if songs.is_empty() {
        return Ok(());
    }
    let w = t.query_row(&format!("{WATCHES} WHERE t.id = ?1"), [id], watch)?;
    let batch = NewBatch {
        title: &w.title,
        link: &w.link,
        source: w.source,
        options: &w.options,
        folder: &w.options.folder,
        created_by: w.owner.as_deref().unwrap_or_default(),
        watch: Some(id),
    };
    insert_batch(t, &batch, songs.iter().map(|song| (*song, false, None)))?;
    Ok(())
}

impl Store {
    /// Those that somebody limited to some stations may see.
    pub fn watches(&self, limit: Option<&[i64]>) -> Result<Vec<Watch>> {
        let limit = stations(limit)?;
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "{WATCHES} WHERE {} ORDER BY t.title COLLATE NOCASE, t.id",
                visible()
            ))?;
            Ok(s.query_map([limit], watch)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn watch(&self, id: i64) -> Result<Watch> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!("{WATCHES} WHERE t.id = ?1"))?;
            s.query_row([id], watch).optional()?.ok_or(crate::StoreError::NotFound)
        })
    }

    /// All of these songs count as seen. With `all`, they are downloaded now.
    pub fn create_watch(&self, new: &NewWatch, songs: &[Song], all: bool) -> Result<i64> {
        self.write(|t| {
            t.execute(
                "INSERT INTO watch (title, link, source, options, folder, every, owner,
                    created_at, checked_at, next_at, incomplete, partial)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9, ?10, ?11)",
                params![
                    new.title,
                    new.link,
                    name(&new.source),
                    Json(new.options),
                    new.options.folder,
                    new.every,
                    new.owner,
                    now(),
                    now() + i64::from(new.every) * 3600,
                    new.incomplete,
                    new.incomplete && !all
                ],
            )?;
            let id = t.last_insert_rowid();
            let songs = see(t, id, songs)?;
            if all {
                queue(t, id, &songs)?;
            }
            Ok(id)
        })
    }

    pub fn update_watch(&self, id: i64, options: &DownloadOptions, every: u32) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE watch SET options = ?2, folder = ?3, every = ?4,
                    next_at = min(next_at, ?5) WHERE id = ?1",
                params![id, Json(options), options.folder, every, now() + i64::from(every) * 3600],
            )?)
        })
    }

    /// Without a reason, it is looked at again as soon as possible.
    pub fn pause_watch(&self, id: i64, paused: Option<WatchPause>) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE watch SET paused = ?2, error = NULL, message = '',
                    next_at = iif(?2 IS NULL, ?3, next_at) WHERE id = ?1",
                params![id, paused.map(|p| name(&p)), now()],
            )?)
        })
    }

    pub fn set_watch_owner(&self, id: i64, owner: i64) -> Result<()> {
        self.write(|t| {
            found(t.execute("UPDATE watch SET owner = ?2 WHERE id = ?1", params![id, owner])?)
        })
    }

    /// Looks at it as soon as possible, or not before a moment.
    pub fn postpone_watch(&self, id: i64, next_at: i64) -> Result<()> {
        self.write(|t| {
            found(t.execute("UPDATE watch SET next_at = ?2 WHERE id = ?1", params![id, next_at])?)
        })
    }

    pub fn delete_watch(&self, id: i64) -> Result<()> {
        self.write(|t| found(t.execute("DELETE FROM watch WHERE id = ?1", [id])?))
    }

    /// The one that has waited longest for a look.
    pub fn next_watch(&self) -> Result<Option<Watch>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "{WATCHES} WHERE t.paused IS NULL AND t.next_at <= ?1
                 ORDER BY t.next_at, t.id LIMIT 1"
            ))?;
            Ok(s.query_row([now()], watch).optional()?)
        })
    }

    /// Puts the songs that were never seen before into the queue, and tells how many they are.
    /// `None` if somebody paused or changed it since `read` was read. Nothing happens then.
    pub fn watch_read(
        &self,
        read: &Watch,
        songs: &[Song],
        incomplete: bool,
    ) -> Result<Option<usize>> {
        self.write(|t| {
            let id = read.id;
            let (current, partial) = t
                .query_row(&format!("{WATCHES} WHERE t.id = ?1"), [id], |r| {
                    Ok((watch(r)?, r.get::<_, bool>("partial")?))
                })
                .optional()?
                .ok_or(crate::StoreError::NotFound)?;
            if current.paused.is_some()
                || (current.owner_id, &current.options) != (read.owner_id, &read.options)
            {
                return Ok(None);
            }
            t.execute(
                "UPDATE watch SET checked_at = ?2, next_at = ?2 + every * 3600, incomplete = ?3,
                    partial = partial AND ?3, error = NULL, message = '' WHERE id = ?1",
                params![id, now(), incomplete],
            )?;
            let mut new = see(t, id, songs)?;
            if partial {
                // What follows the last known one was there from the start, but could not be read.
                let ids: HashSet<&str> = new.iter().map(|s| s.id.as_str()).collect();
                // With none of them left, it is another playlist now.
                let known = songs.iter().rposition(|s| !ids.contains(s.id.as_str()));
                let before: HashSet<&str> =
                    songs[..known.unwrap_or(songs.len())].iter().map(|s| s.id.as_str()).collect();
                new.retain(|s| before.contains(s.id.as_str()));
            }
            queue(t, id, &new)?;
            Ok(Some(new.len()))
        })
    }

    pub fn watch_failed(&self, id: i64, failure: &Failure, next_at: i64) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE watch SET error = ?2, message = ?3, next_at = ?4 WHERE id = ?1",
                params![id, name(&failure.kind), failure.message, next_at],
            )?)
        })
    }
}

/// Songs that are not over will never arrive, so they are new again the next time.
pub(crate) fn forget_waiting(t: &Transaction) -> Result<()> {
    t.execute(
        "DELETE FROM watch_item WHERE (watch, source_id) IN (
            SELECT b.watch, d.source_id FROM download d
            JOIN download_batch b ON b.id = d.batch
            WHERE b.watch IS NOT NULL AND d.finished_at IS NULL)",
        [],
    )?;
    Ok(())
}
