use rustycast_engine::{BeatMode, BeatOutcome};
use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{OptionalExtension, Row, params};
use rustycast_scheduler::{Pick, Relaxed, Source, TrackFacts, artist_keys, title_key};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::{Json, Result, found};
use crate::library::{PLAYABLE, mix, mix_columns};
use crate::{Store, StoreError, now};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Pending,
    Approved,
    Playing,
    Played,
    Rejected,
}

impl RequestStatus {
    fn as_str(self) -> &'static str {
        match self {
            RequestStatus::Pending => "pending",
            RequestStatus::Approved => "approved",
            RequestStatus::Playing => "playing",
            RequestStatus::Played => "played",
            RequestStatus::Rejected => "rejected",
        }
    }
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SongRequest {
    pub id: i64,
    pub station: i64,
    pub track: i64,
    pub title: String,
    pub artist: String,
    pub status: RequestStatus,
    pub created_at: i64,
    pub ip: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct HistoryEntry {
    pub id: i64,
    pub station: i64,
    pub track: Option<i64>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source: Source,
    /// Name of the playlist at that time.
    pub playlist: String,
    pub jingle: bool,
    pub relaxed: Relaxed,
    pub started_at: i64,
    /// Time on air. `null` while playing.
    pub seconds: Option<f64>,
    /// `finished`, `skipped` or `broken`.
    pub ending: Option<String>,
    pub listeners: u32,
}

#[derive(Clone, Debug)]
pub struct NewHistory<'a> {
    pub station: i64,
    pub track: i64,
    pub source: Source,
    pub playlist: &'a str,
    pub jingle: bool,
    pub relaxed: Relaxed,
    pub listeners: u32,
}

/// What a history entry adds to the anti-repetition memory of a station.
#[derive(Clone, Debug)]
pub struct RecentPlay {
    pub tags: rustycast_scheduler::Tags,
    pub at: i64,
    pub track: i64,
    pub artists: Arc<[String]>,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AudienceHour {
    /// Start of the hour, in seconds since 1970.
    pub hour: i64,
    pub peak: u32,
    pub average: f64,
}

fn entry(r: &Row) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: r.get("id")?,
        station: r.get("station")?,
        track: r.get("track")?,
        title: r.get("title")?,
        artist: r.get("artist")?,
        album: r.get("album")?,
        source: r.get::<_, Json<_>>("source")?.0,
        playlist: r.get("playlist")?,
        jingle: r.get("jingle")?,
        relaxed: r.get::<_, Json<_>>("relaxed")?.0,
        started_at: r.get("started_at")?,
        seconds: r.get("seconds")?,
        ending: r.get("ending")?,
        listeners: r.get("listeners")?,
    })
}

const REQUEST: &str = "SELECT r.*, t.title, t.artist FROM request r JOIN track t ON t.id = r.track";

fn request(r: &Row) -> rusqlite::Result<SongRequest> {
    let status: String = r.get("status")?;
    Ok(SongRequest {
        id: r.get("id")?,
        station: r.get("station")?,
        track: r.get("track")?,
        title: r.get("title")?,
        artist: r.get("artist")?,
        status: match status.as_str() {
            "approved" => RequestStatus::Approved,
            "playing" => RequestStatus::Playing,
            "played" => RequestStatus::Played,
            "rejected" => RequestStatus::Rejected,
            _ => RequestStatus::Pending,
        },
        created_at: r.get("created_at")?,
        ip: r.get("ip")?,
    })
}

fn pick(r: &Row) -> rusqlite::Result<Pick> {
    Ok(Pick {
        id: r.get(0)?,
        track: TrackFacts {
            tags: crate::library::separation_tags(r)?,
            id: r.get(1)?,
            artists: artist_keys(r.get_ref(2)?.as_str()?),
            title: Arc::from(title_key(r.get_ref(3)?.as_str()?)),
            seconds: r.get(4)?,
            mix: mix(r)?,
        },
    })
}

fn facts() -> String {
    format!(
        "t.id, t.artist, t.title, coalesce(t.cue_out, t.auto_cue_out, t.duration, 180.0)
             - coalesce(t.cue_in, t.auto_cue_in, 0.0), {}",
        mix_columns(true)
    )
}

pub type BeatStats = BTreeMap<BeatMode, BTreeMap<BeatOutcome, u64>>;

impl Store {
    /// Mode and outcome use their serialized names, independent of enum ordering.
    pub fn count_beat(&self, station: i64, mode: BeatMode, outcome: BeatOutcome) -> Result<()> {
        self.write(|t| {
            t.execute(
                "INSERT INTO beat_stats(station,mode,outcome,count)
                       VALUES (?1,json_extract(?2,'$'),json_extract(?3,'$'),1)
                       ON CONFLICT(station,mode,outcome) DO UPDATE SET count=count+1",
                params![station, Json(mode), Json(outcome)],
            )?;
            Ok(())
        })
    }

    pub fn beat_stats(&self, station: i64) -> Result<BeatStats> {
        self.read(|c| {
            let mut query = c.prepare_cached(
                "SELECT json_quote(mode),json_quote(outcome),count
                                            FROM beat_stats WHERE station=?1",
            )?;
            let mut rows = query.query([station])?;
            let mut stats = BeatStats::new();
            while let Some(r) = rows.next()? {
                let Json(mode) = r.get(0)?;
                let Json(outcome) = r.get(1)?;
                stats.entry(mode).or_default().insert(outcome, r.get::<_, i64>(2)? as u64);
            }
            Ok(stats)
        })
    }

    /// Aggregate likes and total votes for songs that reach the minimum.
    pub fn dj_ratings(&self, minimum: u32) -> Result<std::collections::HashMap<i64, (u32, u32)>> {
        self.read(|c| {
            let mut query = c.prepare_cached(
                "SELECT track, sum(likes), count(*) FROM rating GROUP BY track HAVING count(*) >= ?1"
            )?;
            let rows = query.query_map([minimum], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn queue(&self, station: i64) -> Result<Vec<Pick>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT q.id, {} FROM queue q JOIN track t ON t.id = q.track
                 WHERE q.station = ?1 AND {PLAYABLE} ORDER BY q.position, q.id",
                facts()
            ))?;
            Ok(s.query_map([station], pick)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn approved_requests(&self, station: i64) -> Result<Vec<Pick>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT r.id, {} FROM request r JOIN track t ON t.id = r.track
                 WHERE r.station = ?1 AND r.status = 'approved' AND {PLAYABLE} ORDER BY r.id",
                facts()
            ))?;
            Ok(s.query_map([station], pick)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn facts(&self, track: i64) -> Result<TrackFacts> {
        self.read(|c| {
            let sql = format!("SELECT 0, {} FROM track t WHERE t.id = ?1", facts());
            let pick = c.prepare_cached(&sql)?.query_row([track], pick).optional()?;
            Ok(pick.ok_or(StoreError::NotFound)?.track)
        })
    }

    /// Adds a track at the front or at the end of the queue.
    pub fn enqueue(&self, station: i64, track: i64, first: bool, by: &str) -> Result<i64> {
        self.write(|t| {
            t.execute(
                "INSERT INTO queue (station, track, position, added_by)
                 SELECT ?1, ?2, CASE WHEN ?3 THEN coalesce(min(position), 0) - 1
                                     ELSE coalesce(max(position), 0) + 1 END, ?4
                 FROM queue WHERE station = ?1",
                params![station, track, first, by],
            )?;
            Ok(t.last_insert_rowid())
        })
    }

    pub fn dequeue(&self, station: i64, item: i64) -> Result<()> {
        self.write(|t| {
            found(t.execute("DELETE FROM queue WHERE id = ?1 AND station = ?2", [item, station])?)
        })
    }

    pub fn clear_queue(&self, station: i64) -> Result<()> {
        self.write(|t| {
            t.execute("DELETE FROM queue WHERE station = ?1", [station])?;
            Ok(())
        })
    }

    pub fn add_request(
        &self,
        station: i64,
        track: i64,
        device: &str,
        ip: &str,
        approved: bool,
    ) -> Result<SongRequest> {
        let status = if approved { RequestStatus::Approved } else { RequestStatus::Pending };
        let id = self.write(|t| {
            t.execute(
                "INSERT INTO request (station, track, device, ip, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![station, track, device, ip, status.as_str(), now()],
            )?;
            Ok(t.last_insert_rowid())
        })?;
        self.request(id)
    }

    pub fn request(&self, id: i64) -> Result<SongRequest> {
        self.read(|c| {
            let r = c.query_row(&format!("{REQUEST} WHERE r.id = ?1"), [id], request).optional()?;
            r.ok_or(StoreError::NotFound)
        })
    }

    /// The latest requests. `open` limits them to those that have not played yet.
    pub fn requests(&self, station: i64, open: bool) -> Result<Vec<SongRequest>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "{REQUEST} WHERE r.station = ?1 AND (NOT ?2 OR r.status IN ('pending', 'approved'))
                 ORDER BY r.id DESC LIMIT 200"
            ))?;
            Ok(s.query_map(params![station, open], request)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn device_requests(&self, station: i64, device: &str) -> Result<Vec<SongRequest>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "{REQUEST} WHERE r.station = ?1 AND r.device = ?2 AND r.created_at > ?3 ORDER BY r.id DESC LIMIT 20"
            ))?;
            let rows = s.query_map(params![station, device, now() - 86_400], request)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn set_request_status(&self, id: i64, status: RequestStatus) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE request SET status = ?2, decided_at = ?3 WHERE id = ?1",
                params![id, status.as_str(), now()],
            )?)
        })
    }

    /// Requests of the last hour by device and by address, and how many are waiting.
    pub fn request_counts(&self, station: i64, device: &str, ip: &str) -> Result<(u32, u32, u32)> {
        self.read(|c| {
            Ok(c.prepare_cached(
                "SELECT
                    (SELECT count(*) FROM request WHERE station = ?1 AND device = ?2 AND created_at > ?4),
                    (SELECT count(*) FROM request WHERE station = ?1 AND ip = ?3 AND created_at > ?4),
                    (SELECT count(*) FROM request WHERE station = ?1 AND status IN ('pending', 'approved'))",
            )?
            .query_row(params![station, device, ip, now() - 3600], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?)
        })
    }

    /// Whether a track is already waiting to be played.
    pub fn is_waiting(&self, station: i64, track: i64) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS (SELECT 1 FROM request WHERE station = ?1 AND track = ?2
                                AND status IN ('pending', 'approved'))
                     OR EXISTS (SELECT 1 FROM queue WHERE station = ?1 AND track = ?2)",
                [station, track],
                |r| r.get(0),
            )?)
        })
    }

    /// Records the start of a track, and takes it off the queue or list of requests.
    pub fn start_history(&self, h: &NewHistory) -> Result<HistoryEntry> {
        let id = self.write(|t| {
            t.execute(
                "INSERT INTO history (station, track, title, artist, album, source, playlist, jingle, relaxed,
                                      started_at, listeners)
                 SELECT ?1, id, title, artist, album, ?3, ?4, ?5, ?6, ?7, ?8 FROM track WHERE id = ?2",
                params![
                    h.station,
                    h.track,
                    Json(h.source),
                    h.playlist,
                    h.jingle,
                    Json(h.relaxed),
                    now(),
                    h.listeners
                ],
            )
            .map_err(StoreError::from)
            .and_then(found)?;
            let id = t.last_insert_rowid();
            t.execute(
                "UPDATE request SET status = 'played' WHERE station = ?1 AND status = 'playing'",
                [h.station],
            )?;
            match h.source {
                Source::Queue { item } => t.execute("DELETE FROM queue WHERE id = ?1", [item])?,
                Source::Request { request } => {
                    t.execute("UPDATE request SET status = 'playing' WHERE id = ?1", [request])?
                }
                _ => 0,
            };
            Ok(id)
        })?;
        self.read(|c| Ok(c.query_row("SELECT * FROM history WHERE id = ?1", [id], entry)?))
    }

    pub fn end_history(&self, id: i64, seconds: f64, ending: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE history SET seconds = ?2, ending = ?3 WHERE id = ?1",
                params![id, seconds, ending],
            )?;
            Ok(())
        })
    }

    /// Newest first. `before` is an id, for loading further pages.
    pub fn history(
        &self,
        station: i64,
        from: i64,
        to: i64,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<HistoryEntry>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT * FROM history WHERE station = ?1 AND started_at >= ?2 AND started_at < ?3 AND id < ?4
                 ORDER BY id DESC LIMIT ?5",
            )?;
            let rows = s.query_map(params![station, from, to, before.unwrap_or(i64::MAX), limit], entry)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// What has played since a point in time, oldest first, without jingles.
    pub fn recent_plays(&self, station: i64, since: i64) -> Result<Vec<RecentPlay>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT h.started_at, h.track, h.artist, h.title, h.album, t.genre
                 FROM history h JOIN track t ON t.id=h.track
                 WHERE h.station = ?1 AND h.started_at >= ?2 AND NOT h.jingle ORDER BY h.id",
            )?;
            let rows = s.query_map([station, since], |r| {
                Ok(RecentPlay {
                    tags: crate::library::separation_tags(r)?,
                    at: r.get(0)?,
                    track: r.get(1)?,
                    artists: artist_keys(r.get_ref(2)?.as_str()?),
                    title: title_key(r.get_ref(3)?.as_str()?),
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn add_audience(&self, station: i64, listeners: u32, seconds: u32) -> Result<()> {
        self.write(|t| {
            t.prepare_cached(
                "INSERT INTO audience VALUES (?1, ?2, ?3, ?4) ON CONFLICT (station, hour) DO UPDATE
                 SET peak = max(peak, ?3), listener_seconds = listener_seconds + ?4",
            )?
            .execute(params![
                station,
                now() / 3600 * 3600,
                listeners,
                listeners * seconds
            ])?;
            Ok(())
        })
    }

    pub fn audience(&self, station: i64, from: i64) -> Result<Vec<AudienceHour>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT hour, peak, listener_seconds FROM audience WHERE station = ?1 AND hour >= ?2 ORDER BY hour",
            )?;
            let rows = s.query_map([station, from], |r| {
                Ok(AudienceHour {
                    hour: r.get(0)?,
                    peak: r.get(1)?,
                    average: r.get::<_, i64>(2)? as f64 / 3600.0,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Deletes records older than the given number of days.
    pub fn prune(&self, days: i64) -> Result<()> {
        let limit = now() - days * 86_400;
        self.write(|t| {
            t.execute("DELETE FROM history WHERE started_at < ?1", [limit])?;
            t.execute("DELETE FROM audience WHERE hour < ?1", [limit])?;
            t.execute("DELETE FROM audit WHERE at < ?1", [limit])?;
            // Addresses of guests are not kept longer than the limits need them.
            t.execute(
                "UPDATE request SET ip = '', device = '' WHERE created_at < ?1",
                [now() - 86_400],
            )?;
            for table in ["wish_guest", "rating"] {
                t.execute(
                    &format!("UPDATE {table} SET ip = '' WHERE created_at < ?1 AND ip != ''"),
                    [now() - 86_400],
                )?;
            }
            t.execute(
                "DELETE FROM wish WHERE decided_at < ?1",
                [limit.min(now() - crate::listeners::SHOWN)],
            )?;
            t.execute(
                "DELETE FROM request WHERE created_at < ?1 AND status IN ('played', 'rejected')",
                [limit],
            )?;
            t.execute("DELETE FROM session WHERE expires_at < ?1", [now()])?;
            t.execute("DELETE FROM split WHERE finished_at < ?1", [limit])?;
            t.execute("DELETE FROM download WHERE finished_at < ?1", [limit])?;
            t.execute(
                "DELETE FROM download_batch AS b WHERE created_at < ?1
                 AND NOT EXISTS (SELECT 1 FROM download d WHERE d.batch = b.id)",
                [limit],
            )?;
            Ok(())
        })
    }
}
