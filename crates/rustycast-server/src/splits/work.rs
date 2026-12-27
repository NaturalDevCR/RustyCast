//! What the thread does: measure a recording, cut it, and put the songs into the library.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rustycast_downloads::ToolError;
use rustycast_downloads::convert::{Piece, chapters, cut, part_rate, probe};
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::process::Cancelled;
use rustycast_downloads::split::{self as finder, Found, Method, Problem};
use rustycast_media::{AnalysisError, TagEdit, Tags, measure};
use rustycast_store::{Split, SplitPart, SplitProblem, SplitState, StoreError};

use super::{
    Current, cache, clear_recording, end_download, file_name, material, numbers, put_parts,
    recording_dir, source, tell, tools,
};
use crate::app::{App, lock};
use crate::downloads::add_to_playlist;
use crate::error::ApiError;
use crate::library;

/// Space that is left alone, like for downloads.
const RESERVE: f64 = (500u64 << 20) as f64;

/// Why the work on a split ends early.
enum Stop {
    Problem(SplitProblem, String),
    /// The server ends, the tools are being removed, or nobody wants it any more.
    Cancelled,
}

impl From<StoreError> for Stop {
    fn from(e: StoreError) -> Self {
        internal(e)
    }
}

impl From<std::io::Error> for Stop {
    fn from(e: std::io::Error) -> Self {
        Failure::from(e).into()
    }
}

impl From<Failure> for Stop {
    fn from(e: Failure) -> Self {
        let problem = match e.kind {
            FailureKind::Cancelled => return Self::Cancelled,
            FailureKind::DiskFull => SplitProblem::DiskFull,
            FailureKind::Memory => SplitProblem::Memory,
            FailureKind::Internal => return internal(e.message),
            _ => SplitProblem::Damaged,
        };
        Self::Problem(problem, e.message)
    }
}

impl From<ApiError> for Stop {
    fn from(e: ApiError) -> Self {
        if e.code == "disk_full" {
            Failure::from(ToolError::DiskFull).into()
        } else {
            internal(e.message)
        }
    }
}

fn internal(e: impl std::fmt::Display) -> Stop {
    tracing::error!("a split: {e}");
    Stop::Problem(SplitProblem::Internal, "internal error, see the server log".to_owned())
}

/// Does everything there is to do, and ends.
pub(super) fn run(app: &Arc<App>) {
    /// Also after a panic.
    struct End<'a>(&'a App, bool);
    impl Drop for End<'_> {
        fn drop(&mut self) {
            if !self.1 {
                let mut working = lock(&self.0.splits.working);
                (working.running, working.current) = (false, None);
            }
        }
    }
    let mut end = End(app, false);
    loop {
        lock(&app.splits.working).news = false;
        let next = if app.is_stopping() { Ok(None) } else { app.store.next_split() };
        match next {
            Ok(Some(split)) => {
                if let Err(e) = one(app, split) {
                    // It would only fail again.
                    tracing::error!("splitting has to wait for the next start: {e}");
                    return;
                }
            }
            Ok(None) => {
                let mut working = lock(&app.splits.working);
                if app.is_stopping() || !working.news {
                    // Together, so that no work arrives in between.
                    working.running = false;
                    end.1 = true;
                    return;
                }
            }
            Err(e) => return tracing::error!("no work for splitting: {e}"),
        }
    }
}

/// Changes one that is still in this state. `false` if it is not.
fn update(
    app: &App,
    id: i64,
    state: SplitState,
    levels: Option<&[u8]>,
    change: impl Fn(&mut Split),
) -> Result<bool, StoreError> {
    let saved = {
        let _files = lock(&app.files);
        save(app, id, state, levels, change)?
    };
    tell(app, id);
    Ok(saved)
}

/// Like `update`, with the files locked already.
fn save(
    app: &App,
    id: i64,
    state: SplitState,
    levels: Option<&[u8]>,
    change: impl Fn(&mut Split),
) -> Result<bool, StoreError> {
    let mut split = app.store.split(id)?;
    if split.state != state {
        return Ok(false);
    }
    change(&mut split);
    app.store.save_split(&mut split, levels)
}

fn one(app: &Arc<App>, split: Split) -> Result<(), StoreError> {
    let (id, state) = (split.id, split.state);
    let cancel = Arc::new(AtomicBool::new(false));
    lock(&app.splits.working).current = Some(Current {
        split: id,
        done: 0.0,
        told: Instant::now(),
        cancel: cancel.clone(),
        saving: false,
    });
    tell(app, id);
    let result = match state {
        SplitState::Measuring => look(app, split, &cancel),
        _ => make(app, split, &cancel),
    };
    lock(&app.splits.working).current = None;
    match result {
        Ok(()) => {}
        Err(Stop::Problem(problem, message)) => {
            update(app, id, state, None, |s| {
                s.state = SplitState::Failed;
                s.error = Some(problem);
                s.message.clone_from(&message);
            })?;
        }
        // It begins again: now, without the tools that are being removed, or after the next start.
        Err(Stop::Cancelled) if state == SplitState::Cutting => {
            update(app, id, state, None, |s| s.state = SplitState::Queued)?;
        }
        Err(Stop::Cancelled) => {}
    }
    tell(app, id);
    Ok(())
}

/// Remembers how far it is.
fn progress(app: &App, done: f64) {
    let mut working = lock(&app.splits.working);
    let Some(current) = &mut working.current else { return };
    current.done = done.clamp(0.0, 1.0);
    if current.told.elapsed() >= Duration::from_secs(1) {
        current.told = Instant::now();
        let id = current.split;
        drop(working);
        tell(app, id);
    }
}

fn gone() -> Stop {
    Stop::Problem(SplitProblem::SourceGone, "the recording does not exist any more".to_owned())
}

fn no_tools() -> Stop {
    Stop::Problem(SplitProblem::FfmpegMissing, "there is no FFmpeg".to_owned())
}

/// Size and time of a file.
fn state_of(file: &Path) -> std::io::Result<(u64, i64)> {
    let meta = file.metadata()?;
    let time = meta.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok((meta.len(), i64::try_from(time.as_millis()).unwrap_or(0)))
}

/// Measures the recording and looks for the parts.
fn look(app: &App, mut split: Split, cancel: &AtomicBool) -> Result<(), Stop> {
    let id = split.id;
    let file = source(app, &split)?.ok_or_else(gone)?;
    let tools = tools(app)?.ok_or_else(no_tools)?;
    let cancelled = || cancel.load(Ordering::Acquire) || app.is_stopping() || tools.is_leaving();
    let (size, mtime) = state_of(&file)?;
    let sound = probe(&tools.tools, &file, &cancelled)?;
    if split.recording.chapters.is_empty() {
        split.recording.chapters = chapters(&tools.tools, &file, &cancelled)?;
    }
    let whole = split.recording.duration.or(sound.duration).unwrap_or(f64::INFINITY);
    let measured = measure(&file, cancelled, |seconds| progress(app, seconds / whole));
    let measured = measured.map_err(|e| match e {
        AnalysisError::Cancelled => Stop::Cancelled,
        e => Stop::Problem(SplitProblem::Damaged, e.to_string()),
    })?;
    let levels: Vec<u8> = measured.steps.iter().map(|l| finder::value(f64::from(*l))).collect();
    // Only something beside the sound has changed, like the tags. Then all cuts are still right.
    let same = split.error == Some(SplitProblem::SourceChanged)
        && app.store.split_levels(id)? == levels
        && !split.parts.is_empty();
    let recording = &mut split.recording;
    (recording.size, recording.mtime, recording.sound) = (size, mtime, Some(sound));
    recording.duration = Some(measured.duration);
    recording.loudness = measured.lufs.map(f64::from);
    if same {
        (split.state, split.error) = (SplitState::Queued, None);
    } else {
        search(app, &mut split, &levels)?;
    }
    update(app, id, SplitState::Measuring, Some(&levels), |s| {
        // Its folders can have been moved.
        let options = rustycast_store::SplitOptions {
            folder: s.options.folder.clone(),
            ..split.options.clone()
        };
        *s = Split { version: s.version, folder: s.folder.clone(), options, ..split.clone() };
    })?;
    Ok(())
}

fn search(app: &App, split: &mut Split, levels: &[u8]) -> Result<(), Stop> {
    let auto = split.method == Method::Auto;
    let changed = split.error.filter(|e| *e == SplitProblem::SourceChanged);
    let found = finder::detect(&material(&split.recording, levels), &split.method);
    let (found, problem) = match found {
        Ok((method, found)) => {
            let clear = !auto || finder::is_clear(&method, &found);
            split.method = method;
            (found, (!clear).then_some(SplitProblem::LongPart))
        }
        Err(e) => {
            let end = split.recording.duration.unwrap_or_default();
            split.message = e.to_string();
            let whole = Found { start: 0.0, end, name: None, wanted: true };
            let problem =
                if e == Problem::Many { SplitProblem::TooMany } else { SplitProblem::NothingFound };
            (vec![whole], Some(problem))
        }
    };
    let only_whole = found.len() == 1;
    put_parts(app, split, found)?;
    if only_whole && let Some(part) = split.parts.first_mut() {
        // Not the first of several.
        part.title.clone_from(&split.recording.title);
    }
    split.error = problem.or(changed);
    let go_on = !split.review && split.error.is_none();
    split.state = if go_on { SplitState::Queued } else { SplitState::Review };
    Ok(())
}

/// A folder that disappears again.
struct Folder(PathBuf);

impl Folder {
    fn new(path: PathBuf) -> std::io::Result<Self> {
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn room(path: &Path, needed: f64) -> Result<(), Stop> {
    match library::free_space(path) {
        Some(free) if (free as f64) < needed + RESERVE => {
            Err(Failure::from(ToolError::DiskFull).into())
        }
        _ => Ok(()),
    }
}

/// Cuts the songs and puts them into the library.
fn make(app: &App, split: Split, cancel: &AtomicBool) -> Result<(), Stop> {
    let id = split.id;
    let left = split.parts.iter().any(|p| p.selected && p.track.is_none());
    if left {
        let file = source(app, &split)?.ok_or_else(gone)?;
        if state_of(&file)? != (split.recording.size, split.recording.mtime) {
            if split.parts.iter().any(|p| p.track.is_some()) {
                let why = "the recording has changed after some songs were saved";
                return Err(Stop::Problem(SplitProblem::SourceChanged, why.to_owned()));
            }
            update(app, id, SplitState::Cutting, None, |s| {
                (s.state, s.review) = (SplitState::Measuring, true);
                s.error = Some(SplitProblem::SourceChanged);
            })?;
            return Ok(());
        }
        let folder = Folder::new(cache(app)?.join(id.to_string()))?;
        let files = cut_all(app, &split, &file, &folder.0, cancel)?;
        {
            // From here on, nobody stops it.
            let mut working = lock(&app.splits.working);
            if cancel.load(Ordering::Acquire) {
                return Err(Stop::Cancelled);
            }
            working.current.iter_mut().for_each(|c| c.saving = true);
        }
        let cover = cover(app, &split, &file);
        for (index, made) in files {
            if !import(app, id, index, &made, cover.as_deref())? {
                return Err(Stop::Cancelled);
            }
        }
        app.analyze.notify();
        app.library_changed();
    }
    finish(app, id)
}

/// Makes the files of all selected parts that are not in the library yet.
fn cut_all(
    app: &App,
    split: &Split,
    file: &Path,
    folder: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<(usize, PathBuf)>, Stop> {
    let tools = tools(app)?.ok_or_else(no_tools)?;
    let cancelled = || cancel.load(Ordering::Acquire) || app.is_stopping() || tools.is_leaving();
    let cancelled: Cancelled = &cancelled;
    let options = &split.options;
    let sound = match &split.recording.sound {
        Some(sound) => sound.clone(),
        None => probe(&tools.tools, file, cancelled)?,
    };
    let wanted: Vec<(usize, &SplitPart)> =
        split.parts.iter().enumerate().filter(|(_, p)| p.selected && p.track.is_none()).collect();
    let whole: f64 = wanted.iter().map(|(_, p)| p.end - p.start).sum();
    let size = whole * part_rate(&sound, options.format, options.quality);
    room(folder, size)?;
    room(&app.config.media_dir, size)?;
    let mut done = 0.0;
    let mut files = Vec::with_capacity(wanted.len());
    for (index, part) in wanted {
        let piece = Piece { start: part.start, length: part.end - part.start };
        let out = folder.join(index.to_string());
        let format = (options.format, options.quality);
        let extension = cut(&tools.tools, file, &sound, &out, format, piece, cancelled)
            .map_err(|e| Failure { message: format!("part {}: {}", index + 1, e.message), ..e })?;
        files.push((index, out.with_added_extension(extension)));
        done += piece.length;
        progress(app, done / whole);
    }
    Ok(files)
}

/// The cover of the original, or of the site it comes from.
fn cover(app: &App, split: &Split, file: &Path) -> Option<Vec<u8>> {
    let beside = std::fs::read(recording_dir(app, split.id).join("cover.jpg")).ok();
    beside.or_else(|| {
        let data = Tags::artwork(file).ok()??.data;
        library::prepare_cover(&data, false).ok()
    })
}

/// Puts a finished part into the library and remembers it. `false` if nobody wants it any more.
fn import(
    app: &App,
    id: i64,
    index: usize,
    made: &Path,
    cover: Option<&[u8]>,
) -> Result<bool, Stop> {
    let _files = lock(&app.files);
    // Somebody can have given its folder another name.
    let split = app.store.split(id)?;
    if split.state != SplitState::Cutting {
        return Ok(false);
    }
    let (part, options) = (&split.parts[index], &split.options);
    let number = numbers(&split)[index].unwrap_or(options.first);
    let some = |text: &str| Some(text.to_owned());
    let edit = TagEdit {
        title: some(&part.title),
        artist: some(&part.artist),
        album: some(&options.album),
        genre: some(&options.genre),
        year: options.year.map(|y| y.to_string()),
    };
    Tags::write_numbered(made, &edit, Some(number)).map_err(internal)?;
    if let Some(cover) = cover
        && let Err(e) = Tags::write_artwork(made, Some(cover.to_owned()))
    {
        tracing::warn!("a song without its cover: {e}");
    }
    let media = &app.config.media_dir;
    let target = library::free_name(media, &options.folder, &file_name(&split, part, number));
    library::move_file(made, &media.join(&target)).map_err(|e| Stop::from(ApiError::from(e)))?;
    let track = library::import(app, &target)?;
    for origin in &split.recording.origins {
        app.store.add_track_source(track, origin.source, &origin.id)?;
    }
    Ok(save(app, id, SplitState::Cutting, None, |s| s.parts[index].track = Some(track))?)
}

/// All songs are in the library. Can be repeated.
fn finish(app: &App, id: i64) -> Result<(), Stop> {
    let split = app.store.split(id)?;
    let songs: Vec<i64> = split
        .parts
        .iter()
        // Nobody was asked about those that were there already.
        .filter_map(|p| p.track.or(p.known.filter(|_| !split.review)))
        .collect();
    match split.track {
        Some(track) if split.options.replace => {
            app.store.replace_in_playlists(track, &songs)?;
            library::trash_tracks(app, &[track])?;
            app.library_changed();
        }
        _ => add_to_playlist(app, split.options.playlist, &songs),
    }
    if let Some(download) = split.download
        && let Some(first) = songs.first()
    {
        let skipped = split.parts.iter().all(|p| p.track.is_none());
        end_download(app, |store| store.finish_download(download, *first, skipped))?;
    }
    update(app, id, SplitState::Cutting, None, |s| s.state = SplitState::Done)?;
    clear_recording(app, id);
    Ok(())
}
