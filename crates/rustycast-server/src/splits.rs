//! Cuts long recordings into songs: looks for the parts, waits until somebody has approved them,
//! and puts them into the library.
//!
//! A thread runs only while there is something to do, for one recording at a time. Everything that
//! changes a split reads it again with [`App::files`] locked, because folders can be moved.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rustycast_downloads::convert::{Ffmpeg, part_extension};
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::Source;
use rustycast_downloads::naming::{Names, Pattern};
use rustycast_downloads::song::Song;
use rustycast_downloads::split::{self as finder, Chapter, Found, MOST, Method, SHORTEST};
use rustycast_store::{
    DownloadSplit, NewSplit, Origin, Recording, Split, SplitOptions, SplitPart, SplitProblem,
    SplitState, Store, StoreError,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::{App, Event, lock};
use crate::downloads::{self, Reserved, check_playlist, check_quality};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::library::{clean_path, made_name, numbered_name, pattern};

mod work;

/// Finished ones in the list.
const LISTED: u32 = 50;

/// What is being done right now.
#[derive(Default)]
struct Working {
    running: bool,
    /// Something new has arrived since the thread looked for work.
    news: bool,
    current: Option<Current>,
}

struct Current {
    split: i64,
    /// From 0 to 1.
    done: f64,
    told: Instant,
    cancel: Arc<AtomicBool>,
    /// The songs are being put into the library, which nobody can stop any more.
    saving: bool,
}

#[derive(Default)]
pub struct Splitter {
    /// Never locked while something else is.
    working: Mutex<Working>,
}

impl Splitter {
    fn done(&self, split: i64) -> Option<f64> {
        lock(&self.working).current.as_ref().filter(|c| c.split == split).map(|c| c.done)
    }

    /// Waits until the thread has ended, for the end of the server.
    pub async fn finish(&self, limit: Duration) {
        let start = Instant::now();
        while lock(&self.working).running && start.elapsed() < limit {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// A part as it is shown.
#[derive(Debug, Serialize, ToSchema)]
pub struct PartView {
    #[serde(flatten)]
    #[schema(inline)]
    pub part: SplitPart,
    /// The number of the song, if it is selected.
    pub number: Option<u32>,
    /// What its file will be called, if it is selected.
    pub file: Option<String>,
}

/// A recording that becomes several songs, without its parts.
#[derive(Debug, Serialize, ToSchema)]
pub struct SplitSummary {
    pub id: i64,
    pub state: SplitState,
    /// Why it failed, or why somebody has to look at it.
    pub error: Option<SplitProblem>,
    /// The same in the words of the program that failed.
    pub message: String,
    pub title: String,
    pub artist: String,
    /// In seconds, once it is known.
    pub duration: Option<f64>,
    /// How many songs are selected.
    pub songs: usize,
    /// The file in the library that it comes from.
    pub track: Option<i64>,
    /// The download that it comes from.
    pub download: Option<i64>,
    /// How far the current step is, from 0 to 1.
    pub progress: Option<f64>,
    pub created_by: String,
    pub created_at: i64,
    /// When it is discarded if nobody does anything.
    pub expires_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SplitView {
    #[serde(flatten)]
    #[schema(inline)]
    pub summary: SplitSummary,
    /// Has to be sent with every change.
    pub version: i64,
    /// Whether the parts can be changed right now.
    pub editable: bool,
    /// How the parts were found.
    pub method: Method,
    pub parts: Vec<PartView>,
    pub options: SplitOptions,
    /// The chapters that the recording has.
    pub chapters: usize,
    /// What the site says about the recording. It can contain a list of times.
    pub description: String,
    /// The folder of the original.
    pub folder: String,
    /// In LUFS.
    pub loudness: Option<f64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SplitList {
    /// What is not finished first.
    pub splits: Vec<SplitSummary>,
    /// How many wait for somebody.
    pub waiting: i64,
}

/// What to do with a file of the library.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewTrackSplit {
    /// How to look for the songs. Can be changed later.
    #[serde(default)]
    pub method: Method,
}

/// A part as somebody wants it. It ends where the next one begins.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PartChange {
    /// In seconds.
    pub start: f64,
    pub title: String,
    pub artist: String,
    pub selected: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitChange {
    /// That of the last answer. If somebody else has changed something since, nothing happens.
    pub version: i64,
    /// All parts from the beginning to the end.
    #[serde(default)]
    pub parts: Option<Vec<PartChange>>,
    #[serde(default)]
    pub options: Option<SplitOptions>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitDetect {
    pub version: i64,
    pub method: Method,
}

fn summary(app: &App, split: &Split) -> SplitSummary {
    SplitSummary {
        id: split.id,
        state: split.state,
        error: split.error,
        message: split.message.clone(),
        title: split.recording.title.clone(),
        artist: split.recording.artist.clone(),
        duration: split.recording.duration,
        songs: split.parts.iter().filter(|p| p.selected).count(),
        track: split.track,
        download: split.download,
        progress: app.splits.done(split.id),
        created_by: split.created_by.clone(),
        created_at: split.created_at,
        expires_at: split.expires_at,
        finished_at: split.finished_at,
    }
}

fn is_editable(split: &Split) -> bool {
    matches!(split.state, SplitState::Review | SplitState::Failed)
        && split.measured
        && split.parts.iter().all(|p| p.track.is_none())
}

fn view(app: &App, split: &Split) -> SplitView {
    let mut taken: Vec<String> = Vec::new();
    let media = &app.config.media_dir;
    let options = &split.options;
    let parts = split.parts.iter().zip(numbers(split)).map(|(part, number)| {
        let file = number.filter(|_| !split.state.is_over()).map(|number| {
            let path = numbered_name(&options.folder, &file_name(split, part, number), |p| {
                let there = std::fs::symlink_metadata(media.join(p)).is_ok();
                !(taken.contains(&p.to_lowercase()) || there && part.track.is_none())
            });
            taken.push(path.to_lowercase());
            path.rsplit('/').next().unwrap_or_default().to_owned()
        });
        PartView { part: part.clone(), number, file }
    });
    SplitView {
        parts: parts.collect(),
        summary: summary(app, split),
        version: split.version,
        editable: is_editable(split),
        method: split.method.clone(),
        options: options.clone(),
        chapters: split.recording.chapters.len(),
        description: split.recording.description.clone(),
        folder: split.folder.clone(),
        loudness: split.recording.loudness,
    }
}

/// The numbers of the selected parts.
fn numbers(split: &Split) -> Vec<Option<u32>> {
    let mut next = split.options.first;
    let number = |p: &SplitPart| {
        p.selected.then(|| {
            next += 1;
            next - 1
        })
    };
    split.parts.iter().map(number).collect()
}

/// What the file of a part is called, unless the name is taken.
fn file_name(split: &Split, part: &SplitPart, number: u32) -> String {
    let options = &split.options;
    let extension = split
        .recording
        .sound
        .as_ref()
        .map_or("mp3", |sound| part_extension(sound, options.format, options.quality));
    let names = Names {
        artist: &part.artist,
        title: &part.title,
        album: &options.album,
        year: options.year,
    };
    let count = split.parts.iter().filter(|p| p.selected).count();
    let last = options.first as usize + count.saturating_sub(1);
    let stem = Pattern::or_usual(&options.name).name(&names, number as usize, last);
    made_name(&stem, extension).unwrap_or_else(|| format!("audio.{extension}"))
}

fn tell(app: &App, split: i64) {
    app.emit(Event::Splits { split });
}

/// Where the programs run and the parts are until they are complete.
fn cache(app: &App) -> std::io::Result<PathBuf> {
    // Programs run in other folders.
    let folder = std::path::absolute(app.config.cache_dir().join("splits"))?;
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// FFmpeg of the module, or else of the system.
fn tools(app: &App) -> std::io::Result<Option<Reserved<'_, Ffmpeg>>> {
    Ok(app.downloads.sound(cache(app)?))
}

/// Where the downloaded file of a split waits.
fn recording_dir(app: &App, split: i64) -> PathBuf {
    app.config.recordings_dir().join(split.to_string())
}

fn clear_recording(app: &App, split: i64) {
    match std::fs::remove_dir_all(recording_dir(app, split)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(split, "a recording was not deleted: {e}");
        }
        _ => {}
    }
}

/// The file with the whole recording, if it is still there.
fn source(app: &App, split: &Split) -> Result<Option<PathBuf>, StoreError> {
    let path = match (split.track, &split.recording.file) {
        (Some(id), _) => match app.store.track(id) {
            Ok(track) if track.trashed_at.is_none() => app.config.media_dir.join(track.path),
            Ok(_) | Err(StoreError::NotFound) => return Ok(None),
            Err(e) => return Err(e),
        },
        (None, Some(name)) => recording_dir(app, split.id).join(name),
        (None, None) => return Ok(None),
    };
    // Programs run in other folders.
    Ok(std::path::absolute(path).ok().filter(|p| p.is_file()))
}

/// For each part, a track of the library that is the same, among those that everybody sees who sees
/// the split.
fn mark_known(app: &App, folder: &str, parts: &mut [SplitPart]) -> Result<(), StoreError> {
    let songs: Vec<Song> = parts
        .iter()
        .map(|p| Song {
            source: Source::Other,
            id: String::new(),
            url: String::new(),
            title: p.title.clone(),
            artist: p.artist.clone(),
            album: String::new(),
            genre: String::new(),
            year: None,
            duration: Some(p.end - p.start),
            artwork: None,
            exact: false,
            parts: 0,
        })
        .collect();
    let limit = app.store.folder_rules()?.stations(folder).unwrap_or_default();
    let known = app.store.known_songs(&songs, Some(&limit))?;
    parts.iter_mut().zip(known).for_each(|(part, known)| part.known = known);
    Ok(())
}

/// What was found, with names. What the library already has is not selected.
fn put_parts(app: &App, split: &mut Split, found: Vec<Found>) -> Result<(), StoreError> {
    let recording = &split.recording;
    split.parts = found
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let (artist, title) =
                finder::named(f.name.as_deref(), i + 1, &recording.artist, &recording.title);
            let (start, end, selected) = (f.start, f.end, f.wanted);
            SplitPart { start, end, title, artist, selected, known: None, track: None }
        })
        .collect();
    mark_known(app, &split.folder, &mut split.parts)?;
    for part in &mut split.parts {
        part.selected &= part.known.is_none();
    }
    Ok(())
}

fn material<'a>(recording: &'a Recording, levels: &'a [u8]) -> finder::Recording<'a> {
    finder::Recording {
        duration: recording.duration.unwrap_or_default(),
        chapters: &recording.chapters,
        description: &recording.description,
        levels,
        loudness: recording.loudness,
    }
}

fn changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "split_changed",
        "somebody else has changed this split, look at it again",
    )
}

fn not_now() -> ApiError {
    ApiError::conflict("this split cannot be changed right now")
}

/// Reads one if somebody may see it.
fn visible(app: &App, auth: &Auth, id: i64) -> ApiResult<Split> {
    let split = app.store.split(id)?;
    auth.may_put(app, &split.folder)?;
    Ok(split)
}

/// Changes one that somebody has seen in this version.
fn edit(
    app: &App,
    auth: &Auth,
    id: i64,
    version: Option<i64>,
    change: impl FnOnce(&mut Split) -> ApiResult<()>,
) -> ApiResult<Split> {
    let split = {
        let _files = lock(&app.files);
        let mut split = visible(app, auth, id)?;
        if version.is_some_and(|v| v != split.version) {
            return Err(changed());
        }
        change(&mut split)?;
        if !app.store.save_split(&mut split, None)? {
            return Err(changed());
        }
        split
    };
    tell(app, id);
    Ok(split)
}

pub fn list(app: &App, auth: &Auth) -> ApiResult<SplitList> {
    let splits = app.store.splits(auth.limit(), LISTED)?;
    Ok(SplitList {
        splits: splits.iter().map(|s| summary(app, s)).collect(),
        waiting: app.store.waiting_splits(auth.limit())?,
    })
}

pub fn get(app: &App, auth: &Auth, id: i64) -> ApiResult<SplitView> {
    Ok(view(app, &visible(app, auth, id)?))
}

/// The loudness of every 100 ms, one byte each.
pub fn levels(app: &App, auth: &Auth, id: i64) -> ApiResult<Vec<u8>> {
    visible(app, auth, id)?;
    Ok(app.store.split_levels(id)?)
}

/// The file to listen to.
pub fn audio(app: &App, auth: &Auth, id: i64) -> ApiResult<PathBuf> {
    source(app, &visible(app, auth, id)?)?.ok_or_else(ApiError::not_found)
}

/// Starts with a file of the library. If somebody did already, gives that one and `false`.
pub fn create(
    app: &Arc<App>,
    auth: &Auth,
    track: i64,
    new: NewTrackSplit,
) -> ApiResult<(SplitView, bool)> {
    auth.owns(app, &[track])?;
    check_method(&new.method)?;
    let id = {
        let _files = lock(&app.files);
        let t = app.store.track(track)?;
        if t.missing || t.trashed_at.is_some() {
            return Err(ApiError::conflict("the file is not available"));
        }
        if let Some(split) = app.store.split_of_track(track)? {
            return Ok((view(app, &split), false));
        }
        if t.duration.is_some_and(|d| d < 2.0 * SHORTEST) {
            return Err(ApiError::invalid("this file is too short to be split"));
        }
        if tools(app)?.is_none() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "ffmpeg_missing",
                "splitting needs FFmpeg: install the download module, or FFmpeg on the server",
            ));
        }
        let folder = t.path.rsplit_once('/').map_or("", |p| p.0);
        let album = if t.album.is_empty() { &t.title } else { &t.album };
        let options = SplitOptions {
            folder: folder.to_owned(),
            album: album.clone(),
            genre: t.genre.clone(),
            year: t.year,
            ..Default::default()
        };
        let recording = Recording {
            title: t.title.clone(),
            artist: t.artist.clone(),
            duration: t.duration,
            ..Default::default()
        };
        app.store.create_split(&NewSplit {
            track: Some(track),
            download: None,
            recording: &recording,
            method: &new.method,
            options: &options,
            folder,
            review: true,
            created_by: &auth.name,
        })?
    };
    tell(app, id);
    wake(app);
    Ok((view(app, &app.store.split(id)?), true))
}

pub(crate) fn check_method(method: &Method) -> ApiResult<()> {
    if method.is_valid() {
        Ok(())
    } else {
        Err(ApiError::invalid("a number is outside of its limits"))
    }
}

fn clean(text: &str) -> String {
    let text: String =
        text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
    text.trim().to_owned()
}

/// The parts as somebody wants them, from the beginning to the end.
fn checked_parts(parts: Vec<PartChange>, duration: f64) -> ApiResult<Vec<SplitPart>> {
    if parts.is_empty() || parts.len() > MOST {
        return Err(ApiError::invalid("there can be up to 300 parts"));
    }
    let starts: Vec<f64> = parts.iter().map(|p| p.start).collect();
    let ends = starts.iter().skip(1).copied().chain([duration]);
    let good = starts[0] == 0.0
        && starts.iter().zip(ends.clone()).all(|(start, end)| {
            // A cut that was moved as far as possible can be a tiny bit off.
            start.is_finite() && end - start >= SHORTEST - 0.001
        });
    if !good {
        return Err(ApiError::invalid("every part needs at least 5 seconds"));
    }
    let part = |(p, end): (PartChange, f64)| SplitPart {
        start: p.start,
        end,
        title: clean(&p.title),
        artist: clean(&p.artist),
        selected: p.selected,
        known: None,
        track: None,
    };
    Ok(parts.into_iter().zip(ends).map(part).collect())
}

/// Options that can be kept, though they need not be possible yet.
fn checked_options(options: SplitOptions, split: &Split) -> ApiResult<SplitOptions> {
    check_quality(options.quality)?;
    pattern(&options.name)?;
    if options.first > 99_999 {
        return Err(ApiError::invalid("the first number can be up to 99999"));
    }
    if options.replace && split.track.is_none() {
        return Err(ApiError::invalid("only a file of the library can be replaced"));
    }
    if options.year.is_some_and(|y| !(0..=9999).contains(&y)) {
        return Err(ApiError::invalid("this is not a year"));
    }
    Ok(SplitOptions {
        folder: clean_path(&options.folder)?,
        name: options.name.trim().to_owned(),
        album: clean(&options.album),
        genre: clean(&options.genre),
        ..options
    })
}

/// Changes the parts or what they have in common.
pub fn change(app: &App, auth: &Auth, id: i64, change: SplitChange) -> ApiResult<SplitView> {
    let split = edit(app, auth, id, Some(change.version), |split| {
        if !is_editable(split) {
            return Err(not_now());
        }
        if let Some(options) = change.options {
            split.options = checked_options(options, split)?;
        }
        if let Some(parts) = change.parts {
            let duration = split.recording.duration.unwrap_or_default();
            split.parts = checked_parts(parts, duration)?;
            mark_known(app, &split.folder, &mut split.parts)?;
        }
        Ok(())
    })?;
    Ok(view(app, &split))
}

/// Looks for the parts again. What somebody changed about them is lost.
pub fn detect(app: &App, auth: &Auth, id: i64, wanted: SplitDetect) -> ApiResult<SplitView> {
    check_method(&wanted.method)?;
    let split = edit(app, auth, id, Some(wanted.version), |split| {
        if !is_editable(split) {
            return Err(not_now());
        }
        let levels = app.store.split_levels(id)?;
        let found = finder::detect(&material(&split.recording, &levels), &wanted.method);
        let (method, found) = found.map_err(|e| ApiError::invalid(e.to_string()))?;
        split.method = method;
        put_parts(app, split, found)?;
        if split.state == SplitState::Review {
            split.error = None;
            split.message.clear();
        }
        Ok(())
    })?;
    Ok(view(app, &split))
}

/// Whether the songs can be made like this, by whoever wants it. Prepares their folder.
fn check(app: &App, auth: &Auth, split: &mut Split) -> ApiResult<()> {
    let selected = split.parts.iter().filter(|p| p.selected).count();
    if selected == 0 {
        return Err(ApiError::invalid("choose at least one song"));
    }
    if split.parts.len() < 2 {
        return Err(ApiError::invalid("there is only one part, so there is nothing to split"));
    }
    if split.parts.iter().any(|p| p.selected && p.title.is_empty()) {
        return Err(ApiError::invalid("a song needs a title"));
    }
    if split.options.replace {
        let track = split.track.ok_or_else(ApiError::not_found)?;
        auth.owns(app, &[track])?;
        // Every station that uses the file has to be able to use the songs.
        split.options.folder.clone_from(&split.folder);
        split.options.playlist = None;
    }
    let folder = &split.options.folder;
    auth.may_put(app, folder)?;
    if let Some(playlist) = split.options.playlist {
        check_playlist(app, auth, playlist, folder)?;
    }
    auth.target(app, folder)
}

/// Cuts the songs as they are now.
pub fn apply(app: &Arc<App>, auth: &Auth, id: i64, version: i64) -> ApiResult<SplitView> {
    let split = edit(app, auth, id, Some(version), |split| {
        if !is_editable(split) {
            return Err(not_now());
        }
        check(app, auth, split)?;
        queue(split);
        Ok(())
    })?;
    auth.audit(app, "split.apply", &split.recording.title);
    wake(app);
    Ok(view(app, &split))
}

fn queue(split: &mut Split) {
    split.state = if split.measured { SplitState::Queued } else { SplitState::Measuring };
    split.error = None;
    split.message.clear();
}

/// Tries again what failed.
pub fn retry(app: &Arc<App>, auth: &Auth, id: i64) -> ApiResult<SplitView> {
    let split = edit(app, auth, id, None, |split| {
        if split.state != SplitState::Failed {
            return Err(not_now());
        }
        if split.measured {
            check(app, auth, split)?;
        }
        queue(split);
        Ok(())
    })?;
    wake(app);
    Ok(view(app, &split))
}

/// A long recording that somebody has downloaded.
pub(crate) struct Arrived<'a> {
    pub download: i64,
    pub batch: i64,
    /// With the names that somebody wrote by hand.
    pub song: &'a Song,
    /// Everything that it is known as.
    pub sources: Vec<(Source, String)>,
    pub chapters: Vec<Chapter>,
    pub description: String,
    pub file: &'a Path,
    pub cover: Option<Vec<u8>>,
    pub split: &'a DownloadSplit,
}

/// Takes over a download. [`wake`] goes on with it.
pub(crate) fn begin(app: &App, arrived: Arrived) -> ApiResult<()> {
    let Arrived { download, song, split, file, .. } = arrived;
    let recordings = app.config.recordings_dir();
    // Not a number, so that nothing takes it for the folder of a split.
    let waiting = recordings.join(format!("new-{download}"));
    let _ = std::fs::remove_dir_all(&waiting);
    std::fs::create_dir_all(&waiting)?;
    let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("audio");
    let name = format!("recording.{extension}");
    crate::library::move_file(file, &waiting.join(&name))?;
    if let Some(cover) = arrived.cover {
        std::fs::write(waiting.join("cover.jpg"), cover)?;
    }
    let recording = Recording {
        title: song.title.clone(),
        artist: song.artist.clone(),
        chapters: arrived.chapters,
        description: arrived.description,
        duration: song.duration,
        file: Some(name),
        origins: arrived.sources.into_iter().map(|(source, id)| Origin { source, id }).collect(),
        ..Default::default()
    };
    let id = {
        let _files = lock(&app.files);
        // Somebody can have given the folder another name since the download began.
        let batch = app.store.download_batch(arrived.batch)?;
        let options = SplitOptions {
            format: batch.options.format,
            quality: batch.options.quality,
            folder: batch.folder.clone(),
            playlist: batch.options.playlist,
            name: split.name.as_ref().unwrap_or(&batch.options.name).clone(),
            album: if song.album.is_empty() { &song.title } else { &song.album }.clone(),
            genre: song.genre.clone(),
            year: song.year,
            ..Default::default()
        };
        let new = NewSplit {
            track: None,
            download: Some(download),
            recording: &recording,
            method: &split.method,
            options: &options,
            folder: &batch.folder,
            review: split.review,
            created_by: &batch.created_by,
        };
        app.store.split_download(&new, |id| {
            // Numbers are never used twice, but a backup can have brought back an older one.
            let folder = recordings.join(id.to_string());
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::rename(&waiting, folder)
        })?
    };
    tell(app, id);
    Ok(())
}

/// Gives up the split of a download that somebody cancels.
pub(crate) fn give_up_download(app: &App, download: i64) -> ApiResult<()> {
    match app.store.split_of_download(download)? {
        Some(split) => give_up(app, split.id),
        // It has ended just now.
        None => Ok(()),
    }
}

/// Gives one up. A file of the library stays as it is.
pub fn discard(app: &Arc<App>, auth: &Auth, id: i64) -> ApiResult<()> {
    let split = visible(app, auth, id)?;
    give_up(app, id)?;
    auth.audit(app, "split.discard", &split.recording.title);
    Ok(())
}

/// Ends the download behind a split, unless its history was deleted.
fn end_download(
    app: &App,
    end: impl FnOnce(&Store) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    match end(&app.store) {
        Err(StoreError::NotFound) => return Ok(()),
        result => result?,
    }
    downloads::tell_list(app);
    Ok(())
}

fn give_up(app: &App, id: i64) -> ApiResult<()> {
    {
        let working = lock(&app.splits.working);
        if let Some(current) = working.current.as_ref().filter(|c| c.split == id) {
            if current.saving {
                return Err(ApiError::conflict("the songs are being saved already"));
            }
            current.cancel.store(true, Ordering::Release);
        }
    }
    let _files = lock(&app.files);
    let download = loop {
        let mut split = app.store.split(id)?;
        if split.state.is_over() {
            return Err(not_now());
        }
        split.state = SplitState::Discarded;
        if app.store.save_split(&mut split, None)? {
            break split.download;
        }
    };
    if let Some(download) = download {
        let cancelled = Failure::new(FailureKind::Cancelled, "cancelled");
        end_download(app, |store| store.fail_download(download, &cancelled))?;
    }
    clear_recording(app, id);
    tell(app, id);
    Ok(())
}

/// Starts the thread if there is none.
pub fn wake(app: &Arc<App>) {
    if app.is_stopping() {
        return;
    }
    let mut working = lock(&app.splits.working);
    working.news = true;
    if working.running {
        return;
    }
    let thread = std::thread::Builder::new().name("rc-split".into());
    let app = app.clone();
    match thread.spawn(move || work::run(&app)) {
        Ok(_) => working.running = true,
        Err(e) => tracing::error!("no thread for splitting: {e}"),
    }
}

/// Goes on after a start of the server.
pub fn recover(app: &Arc<App>) {
    if let Err(e) = put_in_order(app) {
        tracing::warn!("interrupted splits: {}", e.message);
    }
    wake(app);
}

fn put_in_order(app: &App) -> ApiResult<()> {
    match std::fs::remove_dir_all(app.config.cache_dir().join("splits")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    app.store.restart_splits()?;
    let open = app.store.open_splits()?;
    let Ok(entries) = std::fs::read_dir(app.config.recordings_dir()) else { return Ok(()) };
    for entry in entries.flatten() {
        let id = entry.file_name().to_str().and_then(|n| n.parse().ok());
        match id {
            Some(id) if open.contains(&id) => {}
            Some(id) => clear_recording(app, id),
            // A crash came before its split.
            None if entry.file_name().as_encoded_bytes().starts_with(b"new-") => {
                let _ = std::fs::remove_dir_all(entry.path());
            }
            None => {}
        }
    }
    Ok(())
}

/// Gives up what nobody wanted for a long time.
pub fn daily(app: &Arc<App>) {
    let expired = app.store.expired_splits().unwrap_or_else(|e| {
        tracing::warn!("old splits: {e}");
        Vec::new()
    });
    for id in expired {
        if let Err(e) = give_up(app, id) {
            tracing::warn!(split = id, "an old split was not discarded: {}", e.message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_cover_the_whole_recording() {
        let part = |start| PartChange {
            start,
            title: " A\tb ".into(),
            artist: String::new(),
            selected: true,
        };
        let parts = checked_parts(vec![part(0.0), part(60.0)], 100.0).unwrap();
        let ends: Vec<_> = parts.iter().map(|p| (p.start, p.end, &p.title[..])).collect();
        assert_eq!(ends, [(0.0, 60.0, "A b"), (60.0, 100.0, "A b")]);
        for bad in [
            &[][..],
            &[1.0, 60.0],
            &[0.0, 4.0],
            &[0.0, 60.0, 50.0],
            &[0.0, 96.0],
            &[0.0, f64::NAN],
            &[0.0, 120.0],
        ] {
            let parts = bad.iter().map(|s| part(*s)).collect();
            assert!(checked_parts(parts, 100.0).is_err(), "{bad:?}");
        }
    }
}
