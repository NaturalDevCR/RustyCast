//! One download: from its place in the queue to a track in the library.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rustycast_downloads::ToolError;
use rustycast_downloads::convert::{Format, convert, probe};
use rustycast_downloads::cookies::{CookieCopy, Site};
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::{Source, check_site};
use rustycast_downloads::naming::{Names, Pattern};
use rustycast_downloads::process::Cancelled;
use rustycast_downloads::song::Song;
use rustycast_downloads::tools::Toolbox;
use rustycast_downloads::web::picture;
use rustycast_downloads::ytdlp::{self, Session};
use rustycast_store::{Batch, Download, DownloadState, StoreError};

use super::find::{Found, complete, find};
use super::import::{add_to_playlist, failed, import, square};
use super::queue::{ATTEMPTS, breathe, progress, tell};
use crate::app::App;
use crate::library::free_space;
use crate::splits::{self, Arrived};

/// Space that is left alone, like for uploads.
const RESERVE: u64 = 500 << 20;

pub(super) enum Outcome {
    Done(i64),
    /// It is long, and becomes several songs somewhere else.
    Splitting,
    /// It is this track of the library.
    Skipped {
        track: i64,
        /// Sites were asked before that was clear.
        asked: bool,
    },
    /// It could be one of these.
    Several(Vec<Song>),
    /// Only a part of the places answered, and nothing there is certain.
    Unsure(Failure),
    /// The tools cannot be used right now, which is no fault of the song.
    Later,
}

pub(super) fn internal(e: impl std::fmt::Display) -> Failure {
    tracing::error!("a download: {e}");
    Failure::new(FailureKind::Internal, "internal error, see the server log")
}

pub(super) fn not_stored(e: StoreError) -> Failure {
    internal(e)
}

/// Where downloads are until they are complete.
pub(super) fn cache(app: &App) -> PathBuf {
    app.config.cache_dir().join("downloads")
}

/// Deletes what is left of all downloads.
pub(super) fn tidy(app: &App) -> std::io::Result<()> {
    remove(&cache(app))
}

fn remove(folder: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A folder that disappears again.
struct Folder(PathBuf);

impl Folder {
    fn new(path: PathBuf) -> std::io::Result<Self> {
        // Programs run in other folders.
        let folder = Self(std::path::absolute(path)?);
        // What a crash left.
        remove(&folder.0)?;
        std::fs::create_dir_all(&folder.0)?;
        Ok(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = remove(&self.0);
    }
}

/// Runs yt-dlp first without an account, and with the cookies of the site if that is refused. Only
/// a refusal of this server, and not of one song, makes the account the first choice for a while.
pub(super) fn with_account<T>(
    app: &App,
    source: Source,
    tools: &Toolbox,
    cancelled: Cancelled,
    run: &mut dyn FnMut(&Session) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let module = &app.downloads;
    let site = match source {
        Source::Youtube => Some(Site::Youtube),
        Source::Soundcloud => Some(Site::Soundcloud),
        Source::Spotify | Source::Deezer | Source::Other => None,
    };
    let copy = || {
        let copy = module.cookies.copy_for(site?, &tools.home);
        copy.unwrap_or_else(|e| {
            tracing::warn!("cannot read the cookies: {e}");
            None
        })
    };
    let with = |run: &mut dyn FnMut(&Session) -> Result<T, Failure>, copy: CookieCopy| {
        let result = run(&Session { tools, cookies: Some(&copy), cancelled });
        if result.is_ok()
            && let Err(e) = copy.keep()
        {
            tracing::warn!("renewed cookies were not saved: {e}");
        }
        result
    };
    if module.queue.needs_account(source)
        && let Some(copy) = copy()
    {
        return with(run, copy);
    }
    let refused = match run(&Session { tools, cookies: None, cancelled }) {
        Err(e) => e,
        done => return done,
    };
    use FailureKind::{Blocked, NeedsLogin, Unavailable};
    if !matches!(refused.kind, Blocked | NeedsLogin | Unavailable) {
        return Err(refused);
    }
    let Some(copy) = copy() else { return Err(refused) };
    let result = with(run, copy);
    if result.is_ok() && refused.kind == Blocked {
        module.queue.account_was_needed(source);
    }
    result
}

/// What is known in the end: names from a catalogue count more than those of a video.
fn merged(wanted: Song, got: Song) -> Song {
    let or = |a: String, b: &str| if a.is_empty() { b.to_owned() } else { a };
    if wanted.exact {
        // A video of the same song knows nothing better.
        let (album, genre, year) = if got.exact {
            (got.album.as_str(), got.genre.as_str(), got.year)
        } else {
            ("", got.genre.as_str(), None)
        };
        Song {
            album: or(wanted.album, album),
            genre: or(wanted.genre, genre),
            year: wanted.year.or(year),
            artwork: wanted.artwork.or(got.artwork),
            duration: wanted.duration.or(got.duration),
            ..wanted
        }
    } else {
        Song {
            title: or(got.title, &wanted.title),
            artist: or(got.artist, &wanted.artist),
            album: or(got.album, &wanted.album),
            genre: or(got.genre, &wanted.genre),
            year: got.year.or(wanted.year),
            artwork: got.artwork.or(wanted.artwork),
            duration: got.duration.or(wanted.duration),
            exact: got.exact,
            ..wanted
        }
    }
}

/// The track of the library that is this song already, among those that the folder of the batch lets
/// everybody see who sees the batch.
fn known(app: &App, song: &Song, batch: &Batch) -> Result<Option<i64>, StoreError> {
    let limit = app.store.folder_rules()?.stations(&batch.folder).unwrap_or_default();
    let known = app.store.known_songs(std::slice::from_ref(song), Some(&limit))?;
    Ok(known.into_iter().next().flatten())
}

/// Adds what is there already to the playlist: all songs of a recording that was split.
fn add_known(app: &App, batch: &Batch, song: &Song, track: i64) -> Result<(), StoreError> {
    let Some(playlist) = batch.options.playlist else { return Ok(()) };
    let mut tracks = vec![track];
    // A song can be there twice as well, but not in pieces.
    let in_pieces = match (song.duration, app.store.track(track)?.duration) {
        (Some(whole), Some(part)) => part < whole - 5.0,
        // It has not been analyzed yet.
        _ => app.store.is_part(track)?,
    };
    if in_pieces {
        let limit = app.store.folder_rules()?.stations(&batch.folder).unwrap_or_default();
        let parts = app.store.tracks_from(song.source, &song.id, Some(&limit))?;
        if parts.contains(&track) {
            tracks = parts;
        }
    }
    add_to_playlist(app, Some(playlist), &tracks);
    Ok(())
}

fn room(path: &Path) -> Result<(), Failure> {
    match free_space(path) {
        Some(free) if free < RESERVE => Err(ToolError::DiskFull.into()),
        _ => Ok(()),
    }
}

/// The cover, if there is one. Without it, the song is good all the same.
fn cover(app: &App, song: &Song, cancelled: Cancelled) -> Option<Vec<u8>> {
    let url = song.artwork.as_deref()?;
    let other = song.source == Source::Other;
    let data = picture(&app.config.sites, url, other, cancelled);
    match data.map_err(|e| e.message).and_then(|d| square(&d).map_err(|e| e.message)) {
        Ok(cover) => Some(cover),
        Err(e) => {
            tracing::info!("a song without its cover: {e}");
            None
        }
    }
}

pub(super) fn download(
    app: &App,
    mut download: Download,
    cancel: &AtomicBool,
) -> Result<Outcome, Failure> {
    let module = &app.downloads;
    let cancelled = || cancel.load(Ordering::Acquire) || app.is_stopping() || module.is_leaving();
    let batch = app.store.download_batch(download.batch).map_err(not_stored)?;
    let options = &batch.options;
    let id = download.id;
    let state = |state| {
        app.store.set_download_state(id, state).map_err(not_stored)?;
        tell(app, true);
        Ok::<_, Failure>(())
    };
    if !download.again
        && let Some(track) = known(app, &download.song, &batch).map_err(not_stored)?
    {
        add_known(app, &batch, &download.song, track).map_err(not_stored)?;
        return Ok(Outcome::Skipped { track, asked: false });
    }
    let mut target = download.choice.as_ref().unwrap_or(&download.song).clone();
    if target.source == Source::Other {
        if !module.settings().other_sites {
            return Err(Failure::new(FailureKind::Unavailable, "other sites are turned off"));
        }
        // The page of a list says where its songs are.
        check_site(&target.url)?;
    }
    // From here to the end, so that no version disappears while it is used.
    let reserved = match module.reserve() {
        Ok(reserved) => reserved,
        Err(_) if cancelled() => return Err(Failure::new(FailureKind::Cancelled, "cancelled")),
        Err(e) => {
            tracing::warn!("downloads have to wait: {}", e.message);
            return Ok(Outcome::Later);
        }
    };
    let tools = &reserved.tools;
    let folder = Folder::new(cache(app).join(id.to_string()))?;
    room(&folder.0)?;
    room(&app.config.media_dir)?;

    if download.song.source.is_catalogue() {
        download.song = complete(app, download.song, &cancelled)?;
        let searched = target.source.is_catalogue();
        if searched {
            let last = download.attempts >= ATTEMPTS;
            target = match find(app, tools, &download.song, last, &cancelled)? {
                Found::Song(song) => *song,
                Found::Several(songs) => return Ok(Outcome::Several(songs)),
                Found::Unsure(e) => return Ok(Outcome::Unsure(e)),
            };
            download.choice = Some(target.clone());
        }
        if !download.again
            && let Some(track) = known(app, &target, &batch).map_err(not_stored)?
        {
            // Only its name there is a little different.
            let source = download.song.source;
            app.store.add_track_source(track, source, &download.song.id).map_err(not_stored)?;
            add_known(app, &batch, &target, track).map_err(not_stored)?;
            return Ok(Outcome::Skipped { track, asked: true });
        }
        if searched {
            breathe(app, &cancelled)?;
        }
    }

    state(DownloadState::Downloading)?;
    let aac = options.format == Format::M4a;
    let got = with_account(app, target.source, tools, &cancelled, &mut |session| {
        // Whatever an attempt left would be taken for the song.
        let place = Folder::new(folder.0.join("new"))?;
        let on_progress = &mut |done| progress(app, id, done);
        let got = ytdlp::download(session, target.source, &target.url, &place.0, aac, on_progress)?;
        let name = got.file.file_name().ok_or_else(|| internal("a file without a name"))?;
        let file = folder.0.join(name);
        std::fs::rename(&got.file, &file)?;
        Ok(ytdlp::Downloaded { file, ..got })
    })?;

    state(DownloadState::Converting)?;
    let ytdlp::Downloaded { file, song: got, chapters, description } = got;
    let expected = got.duration;
    let split = match &options.split {
        Some(split) => {
            let known = |d: f64| d > f64::from(split.longer_than);
            let length = match expected {
                None => probe(&tools.sound(), &file, &cancelled)?.duration,
                length => length,
            };
            length.is_some_and(known).then_some(split)
        }
        None => None,
    };
    // Converted only once: when it is cut.
    let (format, quality) =
        if split.is_some() { (Format::Original, 320) } else { (options.format, options.quality) };
    let extension =
        convert(&tools.sound(), &file, &folder.0, format, quality, expected, &cancelled)?;
    // The names that somebody found while searching are as good as those of a catalogue.
    let found = match &download.choice {
        Some(choice) => merged(choice.clone(), got),
        None => got,
    };
    let song = merged(download.song, found);
    let cover = cover(app, &song, &cancelled);
    if cancelled() {
        return Err(Failure::new(FailureKind::Cancelled, "cancelled"));
    }
    app.store.set_download_song(id, &song, download.choice.as_ref()).map_err(not_stored)?;
    let song = match download.names {
        Some(names) => Song { title: names.title, artist: names.artist, ..song },
        None => song,
    };
    let sources = || [Some(&song), download.choice.as_ref()].into_iter().flatten();
    if let Some(split) = split {
        splits::begin(
            app,
            Arrived {
                download: id,
                batch: batch.id,
                song: &song,
                sources: sources().map(|s| (s.source, s.id.clone())).collect(),
                chapters,
                description,
                file: &folder.0.join(format!("song.{extension}")),
                cover,
                split,
            },
        )
        .map_err(failed)?;
        return Ok(Outcome::Splitting);
    }
    let known =
        Names { artist: &song.artist, title: &song.title, album: &song.album, year: song.year };
    let count = |n: i64| usize::try_from(n).unwrap_or(0);
    let name = Pattern::or_usual(&options.name).name(
        &known,
        count(download.position) + 1,
        count(batch.total),
    );
    let track = import(app, batch.id, &song, &folder.0, extension, cover, &name)?;
    for song in sources() {
        app.store.add_track_source(track, song.source, &song.id).map_err(not_stored)?;
    }
    add_to_playlist(app, options.playlist, &[track]);
    Ok(Outcome::Done(track))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_catalogue_knows_better_than_a_video() {
        let song = |title: &str, album: &str, year, exact| Song {
            source: Source::Youtube,
            id: title.into(),
            url: String::new(),
            title: title.into(),
            artist: "A".into(),
            album: album.into(),
            genre: String::new(),
            year,
            duration: None,
            artwork: Some(title.into()),
            exact,
            parts: 0,
        };
        let catalogue = song("Song", "", None, true);
        let video = song("Song (Video)", "Uploads", Some(2020), false);
        let topic = song("Song - Single", "Album", Some(1999), true);
        let m = merged(catalogue.clone(), video.clone());
        assert_eq!((&m.title[..], &m.album[..], m.year), ("Song", "", None));
        let m = merged(catalogue.clone(), topic.clone());
        assert_eq!((&m.title[..], &m.album[..], m.year), ("Song", "Album", Some(1999)));
        assert_eq!(m.artwork.as_deref(), Some("Song"));
        // In a list of SoundCloud, the names are guessed from the address.
        let m = merged(song("song 1", "Set", None, false), video);
        assert_eq!((&m.id[..], &m.title[..], &m.album[..]), ("song 1", "Song (Video)", "Uploads"));
        assert_eq!(merged(catalogue, song("", "", None, false)).title, "Song");
    }
}
