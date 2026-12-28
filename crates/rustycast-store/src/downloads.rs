//! What is downloaded, what was, and where tracks come from.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, Row, Transaction, params};
use rustycast_downloads::convert::Format;
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::Source;
use rustycast_downloads::matching::{Name, artists};
use rustycast_downloads::naming::USUAL;
use rustycast_downloads::song::Song;
use rustycast_downloads::split::Method;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use utoipa::ToSchema;

use crate::db::{Json, Result, found};
use crate::folders::usable;
use crate::{Store, now};

/// How songs are downloaded, and where to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DownloadOptions {
    #[serde(default)]
    pub format: Format,
    /// In kbps: 128, 192, 256 or 320. Not used for the original format and for FLAC.
    #[serde(default = "usual_quality")]
    #[schema(default = 192)]
    pub quality: u32,
    /// Empty for the top level.
    #[serde(default)]
    pub folder: String,
    /// Put an album or playlist into a folder of its own, with its name.
    #[serde(default)]
    pub subfolder: bool,
    /// Also add the songs to this playlist.
    #[serde(default)]
    pub playlist: Option<i64>,
    /// How the files are named, without the extension: `{n}`, `{artist}`, `{title}`, `{album}`,
    /// `{year}` and other text. The number is the place among the songs chosen together.
    #[serde(default = "usual_name")]
    #[schema(default = "{artist} - {title}")]
    pub name: String,
    /// Make several songs of long recordings.
    #[serde(default)]
    pub split: Option<DownloadSplit>,
}

/// How long recordings become songs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DownloadSplit {
    #[serde(default)]
    pub method: Method,
    /// What is not longer than this stays in one piece, in seconds.
    #[serde(default = "long")]
    #[schema(default = 900, maximum = 14400)]
    pub longer_than: u32,
    /// Wait until somebody has looked at the parts. Otherwise that is only necessary if they are
    /// not clear.
    #[serde(default = "yes")]
    #[schema(default = true)]
    pub review: bool,
    /// How the files of the songs are named, if not like other downloads. The number is their
    /// place in the recording.
    #[serde(default)]
    pub name: Option<String>,
}

fn long() -> u32 {
    900
}

fn yes() -> bool {
    true
}

fn usual_name() -> String {
    USUAL.to_owned()
}

fn usual_quality() -> u32 {
    192
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            format: Format::default(),
            quality: usual_quality(),
            folder: String::new(),
            subfolder: false,
            playlist: None,
            name: usual_name(),
            split: None,
        }
    }
}

/// Names that somebody wrote by hand. They count more than those of the site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GivenNames {
    pub title: String,
    pub artist: String,
}

/// A song for the queue.
#[derive(Clone, Debug)]
pub struct NewSong {
    pub song: Song,
    /// Wanted although it is in the library.
    pub again: bool,
    pub names: Option<GivenNames>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Queued,
    /// Looking for the song on YouTube.
    Matching,
    /// Somebody has to say which one it is.
    NeedsChoice,
    Downloading,
    Converting,
    /// It has arrived, and is being made into several songs.
    Splitting,
    Done,
    /// The song was in the library already.
    Skipped,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DownloadView {
    /// What waits or is being done, in order.
    #[default]
    Queue,
    /// What somebody has to choose.
    Choice,
    /// What is over, the latest first.
    History,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Batch {
    pub id: i64,
    /// Of the album or playlist, or what somebody was looking for.
    pub title: String,
    pub link: String,
    pub source: Source,
    pub options: DownloadOptions,
    /// Where the files go, with the folder of its own if there is one.
    pub folder: String,
    pub created_by: String,
    pub created_at: i64,
    /// The watched playlist these songs are from.
    pub watch: Option<i64>,
    /// How many downloads it has, how many of them are over, and how many failed.
    pub total: i64,
    pub finished: i64,
    pub failed: i64,
    pub splitting: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Download {
    pub id: i64,
    pub batch: i64,
    /// Its place in the batch, from 0.
    #[serde(skip)]
    pub position: i64,
    pub state: DownloadState,
    pub song: Song,
    /// What it is called in the library, if somebody knows better than the site.
    pub names: Option<GivenNames>,
    /// What is downloaded for the song, if that is something else.
    pub choice: Option<Song>,
    /// What the song could be.
    pub candidates: Vec<Song>,
    /// Its track, or the first one if there are several.
    pub track: Option<i64>,
    /// Where it is made into several songs.
    pub split: Option<i64>,
    /// Whether that has a picture.
    pub has_artwork: bool,
    /// Why it failed, or why it waits for another attempt.
    pub error: Option<FailureKind>,
    /// The same in the words of the program that failed.
    pub message: String,
    pub attempts: i64,
    /// Not before this moment.
    pub retry_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// Wanted although it is in the library.
    #[serde(skip)]
    pub again: bool,
}

pub struct NewBatch<'a> {
    pub title: &'a str,
    pub link: &'a str,
    pub source: Source,
    pub options: &'a DownloadOptions,
    pub folder: &'a str,
    pub created_by: &'a str,
    /// The watched playlist they are from.
    pub watch: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct DownloadPage {
    pub downloads: Vec<Download>,
    /// How many there are without a limit. Those of collapsed batches do not count.
    pub total: i64,
    /// Those of these downloads. For what is not over: all of them, in the order of the queue.
    pub batches: Vec<Batch>,
    /// How many wait or are being done.
    pub queued: i64,
    /// How many somebody has to choose.
    pub choices: i64,
}

/// Where something goes in the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    First,
    Last,
    /// Before the one with this id.
    Before(i64),
    After(i64),
}

/// What to do next.
#[derive(Clone, Debug)]
pub enum Next {
    Download(Box<Download>),
    /// Everything waits until this moment. `None`: until something else happens.
    Wait(Option<i64>),
    Nothing,
}

pub(crate) fn name(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => String::new(),
    }
}

pub(crate) fn named<T: DeserializeOwned>(r: &Row, column: &str) -> rusqlite::Result<T> {
    let text: String = r.get(column)?;
    serde_json::from_value(serde_json::Value::String(text)).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

const DOWNLOADS: &str = "SELECT d.*, coalesce(
        (SELECT k.has_artwork FROM track k WHERE k.id = d.track), 0) AS has_artwork,
        (SELECT max(s.id) FROM split s WHERE s.download = d.id) AS split
     FROM download d";

const WAITING: &str = "('queued', 'matching', 'downloading', 'converting', 'splitting')";
const OVER: &str = "('done', 'skipped', 'failed', 'cancelled')";

impl DownloadView {
    fn condition(self) -> String {
        match self {
            Self::Queue => format!("d.state IN {WAITING}"),
            Self::Choice => "d.state = 'needs_choice'".into(),
            Self::History => format!("d.state IN {OVER}"),
        }
    }
}

fn download(r: &Row) -> rusqlite::Result<Download> {
    Ok(Download {
        id: r.get("id")?,
        batch: r.get("batch")?,
        position: r.get("position")?,
        state: named(r, "state")?,
        song: r.get::<_, Json<_>>("song")?.0,
        names: r.get::<_, Option<Json<_>>>("names")?.map(|j| j.0),
        choice: r.get::<_, Option<Json<_>>>("choice")?.map(|j| j.0),
        candidates: r.get::<_, Json<_>>("candidates")?.0,
        track: r.get("track")?,
        split: r.get("split")?,
        has_artwork: r.get("has_artwork")?,
        error: match r.get::<_, Option<String>>("error")? {
            Some(_) => Some(named(r, "error")?),
            None => None,
        },
        message: r.get("message")?,
        attempts: r.get("attempts")?,
        retry_at: r.get("retry_at")?,
        finished_at: r.get("finished_at")?,
        again: r.get("again")?,
    })
}

fn batch(r: &Row) -> rusqlite::Result<Batch> {
    Ok(Batch {
        id: r.get("id")?,
        title: r.get("title")?,
        link: r.get("link")?,
        source: named(r, "source")?,
        options: r.get::<_, Json<_>>("options")?.0,
        folder: r.get("folder")?,
        created_by: r.get("created_by")?,
        created_at: r.get("created_at")?,
        watch: r.get("watch")?,
        total: r.get("total")?,
        finished: r.get("finished")?,
        failed: r.get("failed")?,
        splitting: r.get("splitting")?,
    })
}

fn batches() -> String {
    format!(
        "SELECT t.*, count(d.id) AS total,
            coalesce(sum(d.state IN {OVER}), 0) AS finished,
            coalesce(sum(d.state = 'failed'), 0) AS failed,
            coalesce(sum(d.state = 'splitting'), 0) AS splitting
         FROM download_batch t LEFT JOIN download d ON d.batch = t.id"
    )
}

/// SQL that is true if stations may see batch or watch `t`. `?1` holds them in JSON, or nothing for all.
pub(crate) fn visible() -> String {
    format!("(?1 IS NULL OR {})", usable("IN (SELECT value FROM json_each(?1))"))
}

pub(crate) fn stations(limit: Option<&[i64]>) -> Result<Option<String>> {
    Ok(limit.map(serde_json::to_string).transpose()?)
}

pub(crate) fn insert_batch<'a>(
    t: &Transaction,
    new: &NewBatch,
    songs: impl Iterator<Item = (&'a Song, bool, Option<&'a GivenNames>)>,
) -> Result<i64> {
    t.execute(
        "INSERT INTO download_batch
            (title, link, source, options, folder, created_by, created_at, watch, rank)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
            (SELECT coalesce(max(rank), 0) + 1 FROM download_batch))",
        params![
            new.title,
            new.link,
            name(&new.source),
            Json(new.options),
            new.folder,
            new.created_by,
            now(),
            new.watch
        ],
    )?;
    let id = t.last_insert_rowid();
    let mut insert = t.prepare(
        "INSERT INTO download (batch, position, rank, source, source_id, song, again, names)
         VALUES (?1, ?2, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for (position, (song, again, names)) in songs.enumerate() {
        insert.execute(params![
            id,
            position as i64,
            name(&song.source),
            song.id,
            Json(song),
            again,
            names.map(Json)
        ])?;
    }
    Ok(id)
}

type Pairs = rusqlite::Result<Vec<(i64, i64)>>;

fn pair(r: &Row) -> rusqlite::Result<(i64, i64)> {
    Ok((r.get(0)?, r.get(1)?))
}

/// Gives the ranks that a list of ids already has to the same ids in another order.
fn set_ranks(
    t: &Transaction,
    table: &str,
    list: Vec<(i64, i64)>,
    id: i64,
    to: Place,
) -> Result<()> {
    let (mut ids, ranks): (Vec<i64>, Vec<i64>) = list.into_iter().unzip();
    let find =
        |ids: &[i64], id| ids.iter().position(|i| *i == id).ok_or(crate::StoreError::NotFound);
    ids.remove(find(&ids, id)?);
    let at = match to {
        Place::First => 0,
        Place::Last => ids.len(),
        Place::Before(other) => find(&ids, other)?,
        Place::After(other) => find(&ids, other)? + 1,
    };
    ids.insert(at, id);
    let mut set =
        t.prepare(&format!("UPDATE {table} SET rank = ?2 WHERE id = ?1 AND rank != ?2"))?;
    for (id, rank) in ids.iter().zip(ranks) {
        set.execute([*id, rank])?;
    }
    Ok(())
}

impl Store {
    pub fn add_downloads(&self, new: &NewBatch, songs: &[NewSong]) -> Result<i64> {
        self.write(|t| {
            insert_batch(t, new, songs.iter().map(|s| (&s.song, s.again, s.names.as_ref())))
        })
    }

    /// Those that somebody limited to some stations may see. Of `collapsed` batches that are not
    /// over, only the batch itself is given.
    pub fn downloads(
        &self,
        view: DownloadView,
        limit: Option<&[i64]>,
        collapsed: &[i64],
        (count, offset): (u32, u32),
    ) -> Result<DownloadPage> {
        let history = view == DownloadView::History;
        let collapsed = if history { &[][..] } else { collapsed };
        let collapsed = serde_json::to_string(collapsed)?;
        let (visible, limit) = (visible(), stations(limit)?);
        self.read(|c| {
            let number = |view: DownloadView| {
                let mut s = c.prepare_cached(&format!(
                    "SELECT count(*) FROM download d JOIN download_batch t ON t.id = d.batch
                     WHERE {} AND {visible}",
                    view.condition()
                ))?;
                s.query_row([&limit], |r| r.get::<_, i64>(0))
            };
            let (queued, choices) = (number(DownloadView::Queue)?, number(DownloadView::Choice)?);
            let order = if history { "d.finished_at DESC, d.id DESC" } else { "t.rank, d.rank" };
            let from = format!(
                "FROM download d JOIN download_batch t ON t.id = d.batch
                 WHERE {} AND {visible}",
                view.condition()
            );
            let shown = "d.batch NOT IN (SELECT value FROM json_each(?2))";
            let total = c
                .prepare_cached(&format!("SELECT count(*) {from} AND {shown}"))?
                .query_row([&limit, &Some(collapsed.clone())], |r| r.get(0))?;
            let mut s = c.prepare_cached(&format!(
                "{DOWNLOADS} JOIN download_batch t ON t.id = d.batch
                 WHERE {} AND {visible} AND {shown} ORDER BY {order} LIMIT ?3 OFFSET ?4",
                view.condition()
            ))?;
            let downloads = s
                .query_map(params![limit, collapsed, count, offset], download)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut ids: Vec<i64> = if history {
                downloads.iter().map(|d| d.batch).collect()
            } else {
                c.prepare_cached(&format!("SELECT DISTINCT d.batch {from}"))?
                    .query_map([&limit], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            ids.sort_unstable();
            ids.dedup();
            let mut s = c.prepare_cached(&format!(
                "{} WHERE t.id IN (SELECT value FROM json_each(?1)) GROUP BY t.id
                 ORDER BY t.rank",
                batches()
            ))?;
            let batches = s
                .query_map([serde_json::to_string(&ids)?], batch)?
                .collect::<rusqlite::Result<_>>()?;
            Ok(DownloadPage { downloads, total, batches, queued, choices })
        })
    }

    pub fn download(&self, id: i64) -> Result<Download> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!("{DOWNLOADS} WHERE d.id = ?1"))?;
            s.query_row([id], download).optional()?.ok_or(crate::StoreError::NotFound)
        })
    }

    pub fn download_batch(&self, id: i64) -> Result<Batch> {
        self.read(|c| {
            let sql = format!("{} WHERE t.id = ?1 GROUP BY t.id", batches());
            let mut s = c.prepare_cached(&sql)?;
            s.query_row([id], batch).optional()?.ok_or(crate::StoreError::NotFound)
        })
    }

    /// Takes the next download out of the queue, in the state `matching`. Those of some sources stay
    /// where they are for now. Those that were never tried go first, so that one that fails again and
    /// again keeps nobody waiting.
    pub fn next_download(&self, held: &[Source]) -> Result<Next> {
        let held = serde_json::to_string(held)?;
        self.write(|t| {
            let next = t
                .query_row(
                    &format!(
                        "{DOWNLOADS} JOIN download_batch t ON t.id = d.batch
                     WHERE d.state = 'queued'
                     AND (d.retry_at IS NULL OR d.retry_at <= ?1)
                     AND d.source NOT IN (SELECT value FROM json_each(?2))
                     ORDER BY coalesce(d.retry_at, 0), t.rank, d.rank LIMIT 1"
                    ),
                    params![now(), held],
                    download,
                )
                .optional()?;
            if let Some(mut next) = next {
                t.execute("UPDATE download SET state = 'matching' WHERE id = ?1", [next.id])?;
                next.state = DownloadState::Matching;
                return Ok(Next::Download(Box::new(next)));
            }
            let (waiting, retry_at) = t.query_row(
                "SELECT count(*), min(retry_at) FILTER (
                    WHERE source NOT IN (SELECT value FROM json_each(?1)))
                 FROM download WHERE state = 'queued'",
                [held],
                |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)),
            )?;
            Ok(if waiting > 0 { Next::Wait(retry_at) } else { Next::Nothing })
        })
    }

    /// Moves a batch in the queue, among those that somebody limited to some stations sees. The
    /// others keep their places.
    pub fn move_batch(&self, id: i64, to: Place, limit: Option<&[i64]>) -> Result<()> {
        let limit = stations(limit)?;
        self.write(|t| {
            let list = format!(
                "SELECT t.id, t.rank FROM download_batch t WHERE {} AND EXISTS (
                    SELECT 1 FROM download d WHERE d.batch = t.id AND {})
                 ORDER BY t.rank",
                visible(),
                DownloadView::Queue.condition()
            );
            let list = t.prepare(&list)?.query_map([limit], pair)?.collect::<Pairs>()?;
            set_ranks(t, "download_batch", list, id, to)
        })
    }

    /// Moves a download that has not begun among those of its batch.
    pub fn move_download(&self, id: i64, to: Place) -> Result<()> {
        self.write(|t| {
            let list = "SELECT id, rank FROM download WHERE state = 'queued'
                        AND batch = (SELECT batch FROM download WHERE id = ?1) ORDER BY rank";
            let list = t.prepare(list)?.query_map([id], pair)?.collect::<Pairs>()?;
            set_ranks(t, "download", list, id, to)
        })
    }

    /// What is done with a download now.
    pub fn set_download_state(&self, id: i64, state: DownloadState) -> Result<()> {
        self.write(|t| {
            let sql = "UPDATE download SET state = ?2 WHERE id = ?1";
            found(t.execute(sql, params![id, name(&state)])?)
        })
    }

    /// What is known about the song now, and what is downloaded for it.
    pub fn set_download_song(&self, id: i64, song: &Song, choice: Option<&Song>) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE download SET song = ?2, choice = ?3 WHERE id = ?1",
                params![id, Json(song), choice.map(Json)],
            )?)
        })
    }

    /// Ends a download well. `skipped`: the track was there before.
    pub fn finish_download(&self, id: i64, track: i64, skipped: bool) -> Result<()> {
        let state = if skipped { DownloadState::Skipped } else { DownloadState::Done };
        self.write(|t| {
            found(t.execute(
                "UPDATE download SET state = ?2, track = ?3, error = NULL, message = '',
                    retry_at = NULL, candidates = '[]', finished_at = ?4
                 WHERE id = ?1",
                params![id, name(&state), track, now()],
            )?)
        })
    }

    pub fn fail_download(&self, id: i64, failure: &Failure) -> Result<()> {
        let cancelled = failure.kind == FailureKind::Cancelled;
        let state = if cancelled { DownloadState::Cancelled } else { DownloadState::Failed };
        self.write(|t| {
            found(t.execute(
                "UPDATE download SET state = ?2, error = ?3, message = ?4, retry_at = NULL,
                    finished_at = ?5 WHERE id = ?1",
                params![
                    id,
                    name(&state),
                    (!cancelled).then(|| name(&failure.kind)),
                    if cancelled { "" } else { &failure.message },
                    now()
                ],
            )?)
        })
    }

    /// Puts a download back into the queue, not before a moment. With a reason, that counts as an
    /// attempt if `attempt` says so.
    pub fn requeue_download(
        &self,
        id: i64,
        why: Option<&Failure>,
        attempt: bool,
        retry_at: Option<i64>,
    ) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE download SET state = 'queued', error = ?2, message = ?3,
                    attempts = attempts + ?4, retry_at = ?5 WHERE id = ?1",
                params![
                    id,
                    why.map(|w| name(&w.kind)),
                    why.map_or("", |w| w.message.as_str()),
                    attempt,
                    retry_at
                ],
            )?)
        })
    }

    /// Lets people choose what a song is. `failure` says why nothing was certain.
    pub fn ask_download(&self, id: i64, candidates: &[Song], failure: &Failure) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE download SET state = 'needs_choice', candidates = ?2, error = ?3,
                    message = ?4, retry_at = NULL WHERE id = ?1",
                params![id, Json(candidates), name(&failure.kind), failure.message],
            )?)
        })
    }

    /// Downloads this for a song that needed a choice, or that had another one.
    pub fn choose_download(&self, id: i64, choice: &Song) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE download SET state = 'queued', choice = ?2, error = NULL, message = '',
                    attempts = 0, retry_at = NULL, finished_at = NULL
                 WHERE id = ?1 AND state IN ('needs_choice', 'failed')",
                params![id, Json(choice)],
            )?)
        })
    }

    /// Cancels what waits: in the queue, for a choice, or both. What is being done stays, and is
    /// returned if it belongs to that.
    pub fn cancel_downloads(&self, which: Which, view: Option<DownloadView>) -> Result<Vec<i64>> {
        let (condition, id) = which.condition();
        let states = match view {
            Some(DownloadView::Queue) => "'queued'",
            Some(DownloadView::Choice) => "'needs_choice'",
            Some(DownloadView::History) => return Ok(Vec::new()),
            None => "'queued', 'needs_choice'",
        };
        self.write(|t| {
            if matches!(which, Which::All) {
                // For the removal of the module.
                crate::watches::forget_waiting(t)?;
            }
            t.execute(
                &format!(
                    "UPDATE download SET state = 'cancelled', error = NULL, message = '',
                        retry_at = NULL, finished_at = ?2
                     WHERE {condition} AND state IN ({states})"
                ),
                params![id, now()],
            )?;
            if view == Some(DownloadView::Choice) {
                return Ok(Vec::new());
            }
            let mut s = t.prepare(&format!(
                "SELECT id FROM download WHERE {condition}
                 AND state IN ('matching', 'downloading', 'converting')"
            ))?;
            Ok(s.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Puts what failed back into the queue, and a single download also if it was cancelled. Tells
    /// how many.
    pub fn retry_downloads(&self, which: Which) -> Result<usize> {
        let (condition, id) = which.condition();
        let states =
            if matches!(which, Which::One(_)) { "'failed', 'cancelled'" } else { "'failed'" };
        self.write(|t| {
            Ok(t.execute(
                &format!(
                    "UPDATE download SET state = 'queued', error = NULL, message = '',
                        attempts = 0, retry_at = NULL, finished_at = NULL
                     WHERE {condition} AND state IN ({states})"
                ),
                [id],
            )?)
        })
    }

    /// Nothing has to wait for its next attempt any more. The order stays.
    pub fn hurry_downloads(&self) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE download SET retry_at = min(retry_at, ?1) WHERE state = 'queued'",
                [now()],
            )?;
            Ok(())
        })
    }

    /// Nothing is being done after a start of the server.
    pub fn restart_downloads(&self) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE download SET state = 'queued'
                 WHERE state IN ('matching', 'downloading', 'converting')",
                [],
            )?;
            Ok(())
        })
    }

    /// Those that are being made into several songs.
    pub fn splitting_downloads(&self, which: Which) -> Result<Vec<i64>> {
        let (condition, id) = which.condition();
        self.read(|c| {
            let sql = format!("SELECT id FROM download WHERE {condition} AND state = 'splitting'");
            let mut s = c.prepare_cached(&sql)?;
            Ok(s.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// The tracks that come from the same place, in the order in which they arrived: several if it
    /// was a recording that was split.
    pub fn tracks_from(&self, source: Source, id: &str, limit: Option<&[i64]>) -> Result<Vec<i64>> {
        let (visible, limit) = (visible(), stations(limit)?);
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT t.id FROM track_source o JOIN track t ON t.id = o.track
                 WHERE o.source = ?2 AND o.source_id = ?3
                 AND t.missing_since IS NULL AND t.trashed_at IS NULL AND {visible} ORDER BY t.id"
            ))?;
            let found = s.query_map(params![limit, name(&source), id], |r| r.get(0))?;
            Ok(found.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Remembers where a track comes from.
    pub fn add_track_source(&self, track: i64, source: Source, id: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "INSERT OR IGNORE INTO track_source (source, source_id, track) VALUES (?1, ?2, ?3)",
                params![name(&source), id, track],
            )?;
            Ok(())
        })
    }

    /// For each song, a track that is the same: from the same source, or with the same artist and
    /// title and nearly the same duration. Only among those that some stations may use.
    pub fn known_songs(&self, songs: &[Song], limit: Option<&[i64]>) -> Result<Vec<Option<i64>>> {
        let mut wanted = Vec::new();
        // By each of their artists: some places name them all, and others only the first.
        let mut of_artist: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, song) in songs.iter().enumerate() {
            if let Some(duration) = song.duration
                && !song.artist.is_empty()
                && !song.title.is_empty()
            {
                let name = Name::new(&song.artist, &song.title);
                for artist in name.artists() {
                    of_artist.entry(artist.clone()).or_default().push(wanted.len());
                }
                wanted.push((i, duration, name));
            }
        }
        let (visible, limit) = (visible(), stations(limit)?);
        self.read(|c| {
            let mut known = vec![None; songs.len()];
            let mut s = c.prepare_cached(&format!(
                "SELECT t.id FROM track_source o JOIN track t ON t.id = o.track
                 WHERE o.source = ?2 AND o.source_id = ?3
                 AND t.missing_since IS NULL AND t.trashed_at IS NULL AND {visible} LIMIT 1"
            ))?;
            for (song, known) in songs.iter().zip(&mut known) {
                *known = s
                    .query_row(params![limit, name(&song.source), song.id], |r| r.get(0))
                    .optional()?;
            }
            if wanted.is_empty() {
                return Ok(known);
            }
            let mut s = c.prepare_cached(&format!(
                "SELECT t.id, t.artist, t.title, t.duration FROM track t
                 WHERE t.missing_since IS NULL AND t.trashed_at IS NULL AND t.artist != ''
                 AND t.duration IS NOT NULL AND {visible}"
            ))?;
            let mut rows = s.query([limit])?;
            while let Some(r) = rows.next()? {
                let artist: String = r.get(1)?;
                let artists = artists(&artist);
                let songs: Vec<usize> =
                    artists.iter().filter_map(|a| of_artist.get(a)).flatten().copied().collect();
                if songs.is_empty() {
                    continue;
                }
                let (title, duration): (String, f64) = (r.get(2)?, r.get(3)?);
                let name = Name::of(artists, &title);
                for (i, wanted, of_it) in songs.into_iter().map(|at| &wanted[at]) {
                    let close = (wanted - duration).abs() <= 5.0;
                    if close && known[*i].is_none() && name.is(of_it) {
                        known[*i] = Some(r.get(0)?);
                    }
                }
            }
            Ok(known)
        })
    }

    /// The last options of an account.
    pub fn download_preference(&self, user: i64) -> Result<Option<DownloadOptions>> {
        self.read(|c| {
            let mut s =
                c.prepare_cached("SELECT options FROM download_preference WHERE user = ?1")?;
            Ok(s.query_row([user], |r| r.get::<_, Json<_>>(0)).optional()?.map(|j| j.0))
        })
    }

    pub fn set_download_preference(&self, user: i64, options: &DownloadOptions) -> Result<()> {
        self.write(|t| {
            t.execute(
                "INSERT OR REPLACE INTO download_preference VALUES (?1, ?2)",
                params![user, Json(options)],
            )?;
            Ok(())
        })
    }
}

/// One download or several.
#[derive(Clone, Copy, Debug)]
pub enum Which {
    One(i64),
    Batch(i64),
    All,
}

impl Which {
    fn condition(self) -> (&'static str, i64) {
        match self {
            Self::One(id) => ("id = ?1", id),
            Self::Batch(id) => ("batch = ?1", id),
            Self::All => ("?1 = 0", 0),
        }
    }
}
