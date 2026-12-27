//! Long recordings that become several songs.

use rusqlite::{OptionalExtension, Row, Transaction, params};
use rustycast_downloads::convert::{Format, Sound};
use rustycast_downloads::link::Source;
use rustycast_downloads::split::{Chapter, Method};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::{Json, Result};
use crate::downloads::{name, named, stations, visible};
use crate::{Store, StoreError, now};

/// How the files of parts are named if nobody wants something else.
pub const PART_NAME: &str = "{n} - {artist} - {title}";
/// How long something waits for somebody, in seconds.
const PATIENCE: i64 = 30 * 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitState {
    /// Looking for the parts.
    Measuring,
    /// Somebody has to look at the parts.
    Review,
    Queued,
    Cutting,
    Done,
    Failed,
    Discarded,
}

impl SplitState {
    pub fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Discarded)
    }
}

/// Why a split failed, or why somebody has to look at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitProblem {
    /// No way of looking for them gave at least two parts.
    NothingFound,
    /// There are more than 300 parts.
    TooMany,
    /// A part is so long that a cut is probably missing.
    LongPart,
    /// The file has changed since it was measured.
    SourceChanged,
    /// The file does not exist any more.
    SourceGone,
    /// There is no FFmpeg.
    FfmpegMissing,
    Damaged,
    DiskFull,
    Memory,
    Internal,
}

/// Where a recording was downloaded from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub source: Source,
    pub id: String,
}

/// What is known about a recording.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    pub title: String,
    pub artist: String,
    pub chapters: Vec<Chapter>,
    pub description: String,
    /// Known once it was measured.
    pub duration: Option<f64>,
    /// In LUFS.
    pub loudness: Option<f64>,
    pub sound: Option<Sound>,
    /// How the file was when it was measured.
    pub size: u64,
    pub mtime: i64,
    /// The name of a downloaded file in the folder of the split.
    pub file: Option<String>,
    pub origins: Vec<Origin>,
}

/// What becomes a song.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SplitPart {
    /// In seconds. Each part begins where the one before ends.
    pub start: f64,
    pub end: f64,
    pub title: String,
    pub artist: String,
    pub selected: bool,
    /// A track of the library that seems to be the same.
    #[serde(default)]
    pub known: Option<i64>,
    /// The track that it has become.
    #[serde(default)]
    pub track: Option<i64>,
}

/// What the parts have in common.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitOptions {
    #[serde(default)]
    pub format: Format,
    /// In kbps: 128, 192, 256 or 320. Not used for the original format and for FLAC.
    #[serde(default = "usual_quality")]
    #[schema(default = 192)]
    pub quality: u32,
    /// Where the files go. Empty for the top level.
    #[serde(default)]
    pub folder: String,
    /// Also add the songs to this playlist.
    #[serde(default)]
    pub playlist: Option<i64>,
    /// How the files are named, like in downloads.
    #[serde(default = "usual_name")]
    #[schema(default = "{n} - {artist} - {title}")]
    pub name: String,
    /// The number of the first song.
    #[serde(default = "first")]
    #[schema(default = 1, maximum = 99999)]
    pub first: u32,
    /// The songs take the place of the file in all playlists, and the file goes to the trash.
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub year: Option<i32>,
}

fn usual_quality() -> u32 {
    192
}

fn usual_name() -> String {
    PART_NAME.to_owned()
}

fn first() -> u32 {
    1
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            format: Format::default(),
            quality: usual_quality(),
            folder: String::new(),
            playlist: None,
            name: usual_name(),
            first: first(),
            replace: false,
            album: String::new(),
            genre: String::new(),
            year: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub id: i64,
    pub version: i64,
    pub state: SplitState,
    pub error: Option<SplitProblem>,
    /// The same in the words of the program that failed.
    pub message: String,
    pub track: Option<i64>,
    pub download: Option<i64>,
    pub recording: Recording,
    pub method: Method,
    pub parts: Vec<SplitPart>,
    pub options: SplitOptions,
    /// Decides who sees it.
    pub folder: String,
    pub review: bool,
    pub created_by: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// Whether the loudness is known.
    pub measured: bool,
}

pub struct NewSplit<'a> {
    pub track: Option<i64>,
    pub download: Option<i64>,
    pub recording: &'a Recording,
    pub method: &'a Method,
    pub options: &'a SplitOptions,
    pub folder: &'a str,
    pub review: bool,
    pub created_by: &'a str,
}

const COLUMNS: &str = "t.id, t.version, t.state, t.error, t.message, t.track, t.download,
    t.recording, t.method, t.parts, t.options, t.folder, t.target, t.review, t.created_by,
    t.created_at, t.expires_at, t.finished_at, t.levels IS NOT NULL AS measured";

const OVER: &str = "('done', 'discarded')";

fn split(r: &Row) -> rusqlite::Result<Split> {
    let options = r.get::<_, Json<SplitOptions>>("options")?.0;
    Ok(Split {
        id: r.get("id")?,
        version: r.get("version")?,
        state: named(r, "state")?,
        error: match r.get::<_, Option<String>>("error")? {
            Some(_) => Some(named(r, "error")?),
            None => None,
        },
        message: r.get("message")?,
        track: r.get("track")?,
        download: r.get("download")?,
        recording: r.get::<_, Json<_>>("recording")?.0,
        method: r.get::<_, Json<_>>("method")?.0,
        parts: r.get::<_, Json<_>>("parts")?.0,
        // Folders can be moved.
        options: SplitOptions { folder: r.get("target")?, ..options },
        folder: r.get("folder")?,
        review: r.get("review")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        expires_at: r.get("expires_at")?,
        finished_at: r.get("finished_at")?,
        measured: r.get("measured")?,
    })
}

fn insert(t: &Transaction, new: &NewSplit) -> Result<i64> {
    t.execute(
        "INSERT INTO split (state, track, download, recording, method, options, folder,
            target, review, created_by, created_at)
         VALUES ('measuring', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            new.track,
            new.download,
            Json(new.recording),
            Json(new.method),
            Json(new.options),
            new.folder,
            new.options.folder,
            new.review,
            new.created_by,
            now()
        ],
    )?;
    Ok(t.last_insert_rowid())
}

impl Store {
    pub fn create_split(&self, new: &NewSplit) -> Result<i64> {
        self.write(|t| insert(t, new))
    }

    /// Splits what was downloaded. `place` puts its file where the split needs it: nobody sees
    /// the split before that has worked.
    pub fn split_download(
        &self,
        new: &NewSplit,
        place: impl Fn(i64) -> std::io::Result<()>,
    ) -> Result<i64> {
        self.write(|t| {
            let id = insert(t, new)?;
            t.execute(
                "UPDATE download SET state = 'splitting', error = NULL, message = '',
                    retry_at = NULL, candidates = '[]' WHERE id = ?1",
                [new.download],
            )?;
            place(id)?;
            Ok(id)
        })
    }

    pub fn split(&self, id: i64) -> Result<Split> {
        self.one_split("t.id = ?1", id)?.ok_or(StoreError::NotFound)
    }

    fn one_split(&self, condition: &str, value: i64) -> Result<Option<Split>> {
        self.read(|c| {
            let mut s =
                c.prepare_cached(&format!("SELECT {COLUMNS} FROM split t WHERE {condition}"))?;
            Ok(s.query_row([value], split).optional()?)
        })
    }

    /// Whether a track was cut out of a recording, as far as the history goes back.
    pub fn is_part(&self, track: i64) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS (SELECT 1 FROM split s, json_each(s.parts) p
                 WHERE json_extract(p.value, '$.track') = ?1)",
                [track],
                |r| r.get(0),
            )?)
        })
    }

    /// The one of a file of the library that is not over yet.
    pub fn split_of_track(&self, track: i64) -> Result<Option<Split>> {
        self.one_split(&format!("t.track = ?1 AND t.state NOT IN {OVER} LIMIT 1"), track)
    }

    /// The one of a download that is not over yet.
    pub fn split_of_download(&self, download: i64) -> Result<Option<Split>> {
        self.one_split(&format!("t.download = ?1 AND t.state NOT IN {OVER} LIMIT 1"), download)
    }

    /// Loudness of every 100 ms, one byte each. Empty if it was not measured yet.
    pub fn split_levels(&self, id: i64) -> Result<Vec<u8>> {
        self.read(|c| {
            let mut s = c.prepare_cached("SELECT levels FROM split WHERE id = ?1")?;
            let levels = s.query_row([id], |r| r.get::<_, Option<Vec<u8>>>(0)).optional()?;
            Ok(levels.ok_or(StoreError::NotFound)?.unwrap_or_default())
        })
    }

    /// Those that somebody limited to some stations may see: what is not over, the oldest first,
    /// and then the latest ones that are.
    pub fn splits(&self, limit: Option<&[i64]>, over: u32) -> Result<Vec<Split>> {
        let (visible, limit) = (visible(), stations(limit)?);
        self.read(|c| {
            let mut all = Vec::new();
            for (condition, order, count) in [
                (format!("t.state NOT IN {OVER}"), "t.id", -1),
                (format!("t.state IN {OVER}"), "t.finished_at DESC, t.id DESC", i64::from(over)),
            ] {
                let mut s = c.prepare_cached(&format!(
                    "SELECT {COLUMNS} FROM split t WHERE {condition} AND {visible}
                     ORDER BY {order} LIMIT ?2"
                ))?;
                for one in s.query_map(params![limit, count], split)? {
                    all.push(one?);
                }
            }
            Ok(all)
        })
    }

    /// How many wait for somebody.
    pub fn waiting_splits(&self, limit: Option<&[i64]>) -> Result<i64> {
        let (visible, limit) = (visible(), stations(limit)?);
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT count(*) FROM split t WHERE t.state IN ('review', 'failed') AND {visible}"
            ))?;
            Ok(s.query_row([limit], |r| r.get(0))?)
        })
    }

    /// Saves everything that can change, unless somebody else changed something since it was read.
    /// Then `false`, and nothing happens. What waits for somebody waits for 30 more days.
    pub fn save_split(&self, split: &mut Split, levels: Option<&[u8]>) -> Result<bool> {
        let state = split.state;
        let waits = matches!(state, SplitState::Review | SplitState::Failed);
        let expires_at = waits.then(|| now() + PATIENCE);
        let finished_at = state.is_over().then(|| split.finished_at.unwrap_or_else(now));
        let saved = self.write(|t| {
            Ok(t.execute(
                "UPDATE split SET version = version + 1, state = ?3, error = ?4, message = ?5,
                    recording = ?6, method = ?7, parts = ?8, options = ?9, target = ?10,
                    review = ?11, expires_at = ?12, finished_at = ?13,
                    levels = iif(?15, NULL, coalesce(?14, levels))
                 WHERE id = ?1 AND version = ?2",
                params![
                    split.id,
                    split.version,
                    name(&state),
                    split.error.map(|e| name(&e)),
                    split.message,
                    Json(&split.recording),
                    Json(&split.method),
                    Json(&split.parts),
                    Json(&split.options),
                    split.options.folder,
                    split.review,
                    expires_at,
                    finished_at,
                    levels,
                    // Nobody looks at it again.
                    state.is_over()
                ],
            )? > 0)
        })?;
        if saved {
            split.version += 1;
            (split.expires_at, split.finished_at) = (expires_at, finished_at);
            split.measured = !state.is_over() && (split.measured || levels.is_some());
        }
        Ok(saved)
    }

    /// The next one that has something to do. One that waits to be cut is being cut from now on.
    pub fn next_split(&self) -> Result<Option<Split>> {
        self.write(|t| {
            let next = t
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM split t WHERE t.state IN ('measuring', 'queued')
                         ORDER BY t.id LIMIT 1"
                    ),
                    [],
                    split,
                )
                .optional()?;
            let Some(mut next) = next else { return Ok(None) };
            if next.state == SplitState::Queued {
                t.execute(
                    "UPDATE split SET state = 'cutting', version = version + 1 WHERE id = ?1",
                    [next.id],
                )?;
                next.state = SplitState::Cutting;
                next.version += 1;
            }
            Ok(Some(next))
        })
    }

    /// Nothing is being cut after a start of the server.
    pub fn restart_splits(&self) -> Result<()> {
        self.write(|t| {
            t.execute("UPDATE split SET state = 'queued' WHERE state = 'cutting'", [])?;
            Ok(())
        })
    }

    /// Those that waited too long for somebody.
    pub fn expired_splits(&self) -> Result<Vec<i64>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT id FROM split WHERE state IN ('review', 'failed') AND expires_at < ?1",
            )?;
            Ok(s.query_map([now()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Those whose downloaded recording is still needed.
    pub fn open_splits(&self) -> Result<Vec<i64>> {
        self.read(|c| {
            let sql = format!("SELECT id FROM split WHERE state NOT IN {OVER} ORDER BY id");
            let mut s = c.prepare_cached(&sql)?;
            Ok(s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Puts tracks in the place of another one in every playlist that lists it, in this order and
    /// with its weight.
    pub fn replace_in_playlists(&self, track: i64, parts: &[i64]) -> Result<()> {
        self.write(|t| {
            let mut s = t.prepare(
                "SELECT playlist, position, weight FROM playlist_track WHERE track = ?1",
            )?;
            let places = s
                .query_map([track], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<(i64, i64, i64)>>>()?;
            for (playlist, position, weight) in places {
                replace(t, playlist, (track, position, weight), parts)?;
            }
            Ok(())
        })
    }
}

fn replace(
    t: &Transaction,
    playlist: i64,
    (track, position, weight): (i64, i64, i64),
    parts: &[i64],
) -> Result<()> {
    t.execute(
        "DELETE FROM playlist_track WHERE playlist = ?1
         AND (track = ?2 OR track IN (SELECT value FROM json_each(?3)))",
        params![playlist, track, serde_json::to_string(parts)?],
    )?;
    // Several can have the same position. Then the lower track comes first.
    t.execute(
        "UPDATE playlist_track SET position = position + ?4
         WHERE playlist = ?1 AND (position, track) > (?2, ?3)",
        params![playlist, position, track, parts.len() as i64],
    )?;
    let mut insert = t.prepare(
        "INSERT INTO playlist_track (playlist, track, position, weight) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (i, part) in parts.iter().enumerate() {
        insert.execute(params![playlist, part, position + i as i64, weight])?;
    }
    Ok(())
}
