//! What listeners tell the station: songs that they miss, and how they like those that play.

use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycast_scheduler::{artist_key, title_key};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::db::{Result, found};
use crate::{Store, StoreError, Track, now};

const DAY: i64 = 86_400;
/// How long a listener sees what became of a wish.
pub(crate) const SHOWN: i64 = 30 * DAY;

/// Requests and wishes must not reveal the cookie used for votes.
pub fn guest_device(token: &str) -> String {
    let hash = Sha256::digest(format!("guest {token}"));
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WishStatus {
    Open,
    /// The library has it now.
    Added,
    Rejected,
}

impl WishStatus {
    fn as_str(self) -> &'static str {
        match self {
            WishStatus::Open => "open",
            WishStatus::Added => "added",
            WishStatus::Rejected => "rejected",
        }
    }
}

/// A song that listeners asked for and that the station did not have.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Wish {
    pub id: i64,
    pub station: i64,
    pub title: String,
    pub artist: String,
    pub status: WishStatus,
    /// The song that fulfilled it.
    pub track: Option<i64>,
    /// How many listeners asked for it.
    pub guests: i64,
    /// What they wrote, the latest first.
    pub notes: Vec<String>,
    pub created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vote {
    Like,
    Dislike,
}

/// The songs that somebody rated.
#[derive(Clone, Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct Votes {
    pub likes: Vec<i64>,
    pub dislikes: Vec<i64>,
}

const WISH: &str = "SELECT w.*, (SELECT count(*) FROM wish_guest g WHERE g.wish = w.id) AS guests
                    FROM wish w";

fn wish(r: &Row) -> rusqlite::Result<Wish> {
    let status: String = r.get("status")?;
    Ok(Wish {
        id: r.get("id")?,
        station: r.get("station")?,
        title: r.get("title")?,
        artist: r.get("artist")?,
        status: match status.as_str() {
            "added" => WishStatus::Added,
            "rejected" => WishStatus::Rejected,
            _ => WishStatus::Open,
        },
        track: r.get("track")?,
        guests: r.get("guests")?,
        notes: Vec::new(),
        created_at: r.get("created_at")?,
    })
}

fn add_notes(c: &Connection, wishes: &mut [Wish]) -> Result<()> {
    let mut s = c.prepare_cached(
        "SELECT note FROM wish_guest WHERE wish = ?1 AND note != ''
         ORDER BY created_at DESC LIMIT 5",
    )?;
    for w in wishes {
        w.notes = s.query_map([w.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    }
    Ok(())
}

/// What makes two wishes the same. `None` if there is nothing to look for.
fn wish_key(title: &str, artist: &str) -> Option<String> {
    let title = title_key(title);
    (!title.is_empty()).then(|| format!("{}|{title}", artist_key(artist)))
}

pub(crate) fn add_ratings(c: &Connection, tracks: &mut [Track]) -> Result<()> {
    let mut s = c.prepare_cached(
        "SELECT coalesce(sum(likes), 0), coalesce(sum(NOT likes), 0) FROM rating WHERE track = ?1",
    )?;
    for t in tracks {
        (t.likes, t.dislikes) = s.query_row([t.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    }
    Ok(())
}

impl Store {
    /// Whether a title has anything that could be looked for.
    pub fn is_wish(title: &str) -> bool {
        wish_key(title, "").is_some()
    }

    /// Writes down that somebody misses a song, and whether this listener is new.
    pub fn add_wish(
        &self,
        station: i64,
        (title, artist, note): (&str, &str, &str),
        device: &str,
        ip: &str,
    ) -> Result<(Wish, bool)> {
        let key = wish_key(title, artist).ok_or(StoreError::NotFound)?;
        let (id, new) = self.write(|t| {
            let open = "SELECT id FROM wish WHERE station = ?1 AND key = ?2 AND status = 'open'";
            let known = t.query_row(open, params![station, key], |r| r.get(0)).optional()?;
            let id: i64 = match known {
                Some(id) => id,
                None => {
                    t.execute(
                        "INSERT INTO wish (station, title, artist, key, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![station, title, artist, key, now()],
                    )?;
                    t.last_insert_rowid()
                }
            };
            let new = t.execute(
                "INSERT INTO wish_guest (wish, device, ip, note, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT DO NOTHING",
                params![id, device, ip, note, now()],
            )? > 0;
            if !new {
                t.execute(
                    "UPDATE wish_guest SET note = ?3 WHERE wish = ?1 AND device = ?2",
                    params![id, device, note],
                )?;
            }
            Ok((id, new))
        })?;
        Ok((self.wish(id)?, new))
    }

    pub fn wish(&self, id: i64) -> Result<Wish> {
        self.read(|c| {
            let sql = format!("{WISH} WHERE w.id = ?1");
            let found = c.prepare_cached(&sql)?.query_row([id], wish).optional()?;
            let mut found = found.ok_or(StoreError::NotFound)?;
            add_notes(c, std::slice::from_mut(&mut found))?;
            Ok(found)
        })
    }

    /// The open wishes, those of most listeners first, and then the latest others.
    pub fn wishes(&self, station: i64) -> Result<Vec<Wish>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "{WISH} WHERE w.station = ?1
                 ORDER BY w.status != 'open', w.decided_at DESC, guests DESC, w.id LIMIT 500"
            ))?;
            let mut list: Vec<Wish> =
                s.query_map([station], wish)?.collect::<rusqlite::Result<_>>()?;
            add_notes(c, &mut list)?;
            Ok(list)
        })
    }

    /// Without the notes, which can be those of others.
    pub fn device_wishes(&self, station: i64, device: &str) -> Result<Vec<Wish>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "{WISH} JOIN wish_guest d ON d.wish = w.id AND d.device = ?2
                 WHERE w.station = ?1 AND coalesce(w.decided_at, ?3) >= ?3
                 ORDER BY w.id DESC LIMIT 20"
            ))?;
            let rows = s.query_map(params![station, device, now() - SHOWN], wish)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Whether somebody decided lately that the station does not want this song.
    pub fn is_unwanted(&self, station: i64, title: &str, artist: &str) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS (SELECT 1 FROM wish WHERE station = ?1 AND key = ?2
                                AND status = 'rejected' AND decided_at > ?3)",
                params![station, wish_key(title, artist), now() - SHOWN],
                |r| r.get(0),
            )?)
        })
    }

    /// Wishes of the last hour by device and by address, and how many are open.
    pub fn wish_counts(&self, station: i64, device: &str, ip: &str) -> Result<(u32, u32, u32)> {
        self.read(|c| {
            let recent = "SELECT count(*) FROM wish_guest g JOIN wish w ON w.id = g.wish
                          WHERE w.station = ?1 AND g.created_at > ?4 AND";
            let sql = format!(
                "SELECT ({recent} g.device = ?2), ({recent} g.ip = ?3),
                        (SELECT count(*) FROM wish WHERE station = ?1 AND status = 'open')"
            );
            Ok(c.prepare_cached(&sql)?
                .query_row(params![station, device, ip, now() - 3600], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?)
        })
    }

    /// Closes a wish, if it is still open. `track` is the song that fulfils it.
    pub fn close_wish(&self, id: i64, track: Option<i64>) -> Result<()> {
        let status = if track.is_some() { WishStatus::Added } else { WishStatus::Rejected };
        self.write(|t| {
            found(t.execute(
                "UPDATE wish SET status = ?2, track = ?3, decided_at = ?4
                 WHERE id = ?1 AND status = 'open'",
                params![id, status.as_str(), track, now()],
            )?)
        })
    }

    /// Changes or takes back what somebody thinks about a song.
    pub fn rate(&self, track: i64, voter: &str, ip: &str, vote: Option<Vote>) -> Result<()> {
        self.write(|t| {
            match vote {
                None => t.execute(
                    "DELETE FROM rating WHERE track = ?1 AND voter = ?2",
                    params![track, voter],
                )?,
                Some(vote) => t.execute(
                    "INSERT INTO rating (track, voter, likes, ip, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT DO UPDATE SET likes = excluded.likes",
                    params![track, voter, vote == Vote::Like, ip, now()],
                )?,
            };
            Ok(())
        })
    }

    pub fn vote(&self, track: i64, voter: &str) -> Result<Option<Vote>> {
        self.read(|c| {
            let likes = c
                .prepare_cached("SELECT likes FROM rating WHERE track = ?1 AND voter = ?2")?
                .query_row(params![track, voter], |r| r.get(0))
                .optional()?;
            Ok(likes.map(|likes| if likes { Vote::Like } else { Vote::Dislike }))
        })
    }

    pub fn votes(&self, voter: &str) -> Result<Votes> {
        self.read(|c| {
            let mut votes = Votes::default();
            let mut s = c.prepare_cached("SELECT track, likes FROM rating WHERE voter = ?1")?;
            let mut rows = s.query([voter])?;
            while let Some(r) = rows.next()? {
                let list = if r.get(1)? { &mut votes.likes } else { &mut votes.dislikes };
                list.push(r.get(0)?);
            }
            Ok(votes)
        })
    }

    /// Votes from an address during the last hour.
    pub fn votes_from(&self, ip: &str) -> Result<u32> {
        self.read(|c| {
            Ok(c.prepare_cached("SELECT count(*) FROM rating WHERE ip = ?1 AND created_at > ?2")?
                .query_row(params![ip, now() - 3600], |r| r.get(0))?)
        })
    }

    /// Whether a song is one of the last that listeners heard. Streams arrive with a delay.
    pub fn was_heard(&self, station: i64, track: i64) -> Result<bool> {
        self.read(|c| {
            Ok(c.prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM (
                    SELECT track, jingle FROM history WHERE station = ?1 ORDER BY id DESC LIMIT 5
                 ) WHERE track = ?2 AND NOT jingle)",
            )?
            .query_row([station, track], |r| r.get(0))?)
        })
    }
}
