//! Finds out what a link or a search leads to, and puts what somebody chooses into the queue.
//!
//! What was found stays here for a while, so that whoever wants songs only has to say which of them.
//! No address comes from outside twice.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use rustycast_downloads::convert::QUALITIES;
use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::{self, Kind, LinkError, Source, Target, check_site};
use rustycast_downloads::process::Cancelled;
use rustycast_downloads::song::{LONGEST, Listing, Song};
use rustycast_downloads::{deezer, spotify, web, ytdlp, ytmusic};
use rustycast_store::{Batch, DownloadOptions, GivenNames, NewBatch, NewSong, Role};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::queue;
use super::song::with_account;
use super::try_lock;
use crate::app::{App, lock, random_token};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::library::{clean_name, clean_path};

/// How long somebody waits for an answer.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long what was found can be used, and how much of it is kept.
const EXPIRES: Duration = Duration::from_secs(3600);
const KEPT: usize = 20;
/// How many results of a search are shown from each place.
const SONGS: usize = 10;
const VIDEOS: usize = 5;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct PreviewSong {
    #[serde(flatten)]
    pub song: Song,
    /// The track of the library that seems to be the same.
    pub track: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Preview {
    /// To download some of these songs. Can be used for an hour.
    pub id: String,
    /// Of the album or playlist, or what somebody was looking for.
    pub title: String,
    pub source: Source,
    /// `null` for a search.
    pub kind: Option<Kind>,
    pub songs: Vec<PreviewSong>,
    /// Live streams, and what is longer than 4 hours. They cannot be downloaded.
    pub left_out: usize,
    /// How many there are, if not all of them could be read.
    pub total: Option<usize>,
    /// Only the first ones could be read. Some that are missing in between do not count.
    pub incomplete: bool,
}

struct Found {
    preview: Preview,
    link: String,
    /// Who may use it.
    owner: String,
    at: Instant,
}

#[derive(Default)]
pub(super) struct Previews {
    found: Mutex<Vec<Found>>,
    /// Held while something is looked for: each search needs memory.
    busy: Mutex<()>,
    /// How many people look for something, or wait until it is their turn.
    people: AtomicUsize,
}

impl Previews {
    /// Whoever reads something that nobody waits for lets them go first.
    pub fn people_wait(&self) -> bool {
        self.people.load(Ordering::Acquire) > 0
    }
}

/// Somebody who waits for an answer.
struct Person<'a>(&'a AtomicUsize);

impl<'a> Person<'a> {
    fn new(people: &'a AtomicUsize) -> Self {
        people.fetch_add(1, Ordering::AcqRel);
        Self(people)
    }
}

impl Drop for Person<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn unusable(e: LinkError) -> ApiError {
    let code = match e {
        LinkError::Empty => "link_empty",
        LinkError::Invalid => "link_invalid",
        LinkError::Unsupported => "link_unsupported",
        LinkError::Lost => "link_lost",
        LinkError::Private => "link_private",
    };
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, e.to_string())
}

fn refused(e: Failure) -> ApiError {
    use FailureKind as K;
    let (status, code) = match e.kind {
        K::Network => (StatusCode::BAD_GATEWAY, "download_network"),
        K::Blocked => (StatusCode::BAD_GATEWAY, "download_blocked"),
        K::NeedsLogin => (StatusCode::UNPROCESSABLE_ENTITY, "download_needs_login"),
        K::Unavailable => (StatusCode::UNPROCESSABLE_ENTITY, "download_unavailable"),
        K::Extractor => (StatusCode::BAD_GATEWAY, "download_extractor"),
        K::Outdated => (StatusCode::BAD_GATEWAY, "download_outdated"),
        K::NoMatch => (StatusCode::UNPROCESSABLE_ENTITY, "download_no_match"),
        K::Damaged => (StatusCode::BAD_GATEWAY, "download_damaged"),
        K::TooLong => (StatusCode::UNPROCESSABLE_ENTITY, "download_too_long"),
        K::DiskFull => (StatusCode::INSUFFICIENT_STORAGE, "download_disk_full"),
        K::Memory => (StatusCode::SERVICE_UNAVAILABLE, "download_memory"),
        K::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "download_internal"),
        K::Cancelled => (StatusCode::GATEWAY_TIMEOUT, "download_timeout"),
    };
    ApiError::new(status, code, e.message)
}

/// The owner of a preview: accounts and API keys can have the same name.
fn owner(auth: &Auth) -> String {
    match auth.user {
        Some(id) => format!("user {id}"),
        None => format!("key {}", auth.name),
    }
}

/// Songs in YouTube Music first, and then videos. One of the two is enough.
fn search(
    app: &App,
    words: &str,
    cancelled: Cancelled,
    videos: impl FnOnce() -> Result<Listing, Failure>,
) -> Result<Listing, Failure> {
    let songs = ytmusic::search(&app.config.sites, words, cancelled);
    let mut found = Vec::new();
    let music = match songs {
        Ok(songs) => {
            found.extend(songs.into_iter().take(SONGS));
            Ok(())
        }
        Err(e) => {
            tracing::warn!("YouTube Music: {e}");
            Err(e)
        }
    };
    match videos() {
        Ok(videos) => {
            let known: HashSet<String> = found.iter().map(|s: &Song| s.id.clone()).collect();
            found.extend(videos.songs.into_iter().filter(|v| !known.contains(&v.id)));
        }
        Err(e) if music.is_err() => return Err(e),
        Err(e) => tracing::warn!("YouTube: {e}"),
    }
    Ok(Listing { title: words.to_owned(), songs: found, left_out: 0, total: None, cut: false })
}

/// Fails if somebody may not use other sites than the known ones.
pub(super) fn may_use_other_sites(app: &App, auth: &Auth) -> ApiResult<()> {
    if auth.role != Role::Admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "other_sites_admin",
            "only administrators can use other sites",
        ));
    }
    if !app.downloads.settings().other_sites {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "other_sites_off",
            "other sites are turned off in the settings of the module",
        ));
    }
    Ok(())
}

/// What a link leads to, or what was found for some words.
pub(super) struct Read {
    pub link: String,
    pub source: Source,
    pub kind: Option<Kind>,
    pub listing: Result<Listing, Failure>,
}

/// Only one at a time. Fails if the tools cannot be used, or if it takes too long until it is this
/// one's turn.
pub(super) fn read_target(app: &App, target: &Target, cancelled: Cancelled) -> ApiResult<Read> {
    let module = &app.downloads;
    let _one = loop {
        if let Some(turn) = try_lock(&module.previews.busy) {
            break turn;
        }
        if cancelled() {
            return Err(refused(Failure::new(FailureKind::Cancelled, "it took too long")));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let reserved = module.reserve()?;
    let read = |source, url: &str| {
        with_account(app, source, &reserved.tools, cancelled, &mut |session| {
            ytdlp::read(session, source, url)
        })
    };
    Ok(match target {
        Target::Link(link) => {
            let sites = &app.config.sites;
            let listing = match link.source {
                Source::Spotify => spotify::read(sites, link, cancelled),
                Source::Deezer => deezer::read(sites, link, cancelled),
                source => read(source, &link.url()),
            };
            Read { link: link.url(), source: link.source, kind: Some(link.kind), listing }
        }
        Target::Site(url) | Target::Short(url) => {
            let listing = read(Source::Other, url);
            Read { link: url.clone(), source: Source::Other, kind: Some(Kind::Track), listing }
        }
        Target::Search(words) => {
            let videos = || {
                with_account(app, Source::Youtube, &reserved.tools, cancelled, &mut |session| {
                    ytdlp::search(session, words, VIDEOS)
                })
            };
            let listing = search(app, words, cancelled, videos);
            Read { link: words.clone(), source: Source::Youtube, kind: None, listing }
        }
    })
}

/// Reads a link, or looks for words. Takes a while.
pub fn preview(app: &App, auth: &Auth, text: &str) -> ApiResult<Preview> {
    let module = &app.downloads;
    module.ready()?;
    let mut target = link::read(text).map_err(unusable)?;
    if let Target::Site(url) = &target {
        may_use_other_sites(app, auth)?;
        check_site(url).map_err(unusable)?;
    }
    let start = Instant::now();
    let cancelled = || start.elapsed() > PATIENCE || app.is_stopping() || module.is_leaving();
    if let Target::Short(short) = target {
        target = Target::Link(web::resolve(short, &cancelled).map_err(refused)?);
    }
    let person = Person::new(&module.previews.people);
    let Read { link, source, kind, listing } = read_target(app, &target, &cancelled)?;
    drop(person);
    let listing = listing.map_err(|e| match e.kind {
        FailureKind::Cancelled => refused(Failure::new(e.kind, "it took too long")),
        _ => refused(e),
    })?;
    if listing.songs.is_empty() {
        let (kind, why) = if listing.left_out > 0 {
            (FailureKind::TooLong, "it is a live stream or longer than 4 hours")
        } else if matches!(target, Target::Search(_)) {
            (FailureKind::NoMatch, "nothing was found")
        } else {
            (FailureKind::Unavailable, "there are no songs")
        };
        return Err(refused(Failure::new(kind, why)));
    }
    // An address of another site does not tell what it is.
    let kind = match kind {
        Some(Kind::Track) if listing.songs.len() > 1 || !listing.title.is_empty() => {
            Some(Kind::Playlist)
        }
        kind => kind,
    };
    let known = app.store.known_songs(&listing.songs, auth.limit())?;
    let read = listing.songs.len() + listing.left_out;
    let songs = listing.songs.into_iter().zip(known);
    let preview = Preview {
        id: random_token(),
        title: listing.title,
        source,
        kind,
        songs: songs.map(|(song, track)| PreviewSong { song, track }).collect(),
        left_out: listing.left_out,
        total: listing.total.filter(|total| *total > read),
        incomplete: listing.cut,
    };
    let mut found = lock(&module.previews.found);
    found.retain(|f| f.at.elapsed() < EXPIRES);
    if found.len() >= KEPT {
        found.remove(0);
    }
    let (owner, at) = (owner(auth), Instant::now());
    found.push(Found { preview: preview.clone(), link, owner, at });
    Ok(preview)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewDownload {
    /// Of a preview.
    pub preview: String,
    /// Which of its songs, counted from 0.
    pub songs: Vec<usize>,
    /// Better names than those of the preview. The files and their tags get them.
    #[serde(default)]
    pub names: Vec<Correction>,
    /// Without them, the last ones of the account are used. API keys always have to send them.
    pub options: Option<DownloadOptions>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Correction {
    /// Which song of the preview, counted from 0.
    pub song: usize,
    pub title: String,
    /// Without it, that of the preview stays. An empty one means none.
    pub artist: Option<String>,
}

/// `songs`: of the preview, for what a correction leaves as it is.
fn given(names: Vec<Correction>, songs: &[PreviewSong]) -> ApiResult<HashMap<usize, GivenNames>> {
    let clean = |text: &str| {
        let text: String =
            text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
        text.trim().to_owned()
    };
    let checked = names.into_iter().map(|c| {
        let known = songs.get(c.song).map_or("", |s| &s.song.artist);
        let artist = clean(c.artist.as_deref().unwrap_or(known));
        let names = GivenNames { title: clean(&c.title), artist };
        if names.title.is_empty() {
            return Err(ApiError::invalid("a song needs a title"));
        }
        Ok((c.song, names))
    });
    checked.collect()
}

/// The options as they are used and the folder for the files, if whoever wants them may. Changes
/// nothing: whoever goes on with them calls [`Auth::target`] for the folder.
/// `title`: of an album or playlist.
pub(super) fn check_options(
    app: &App,
    auth: &Auth,
    mut options: DownloadOptions,
    title: Option<&str>,
) -> ApiResult<(DownloadOptions, String)> {
    check_quality(options.quality)?;
    options.name = options.name.trim().to_owned();
    crate::library::pattern(&options.name)?;
    if let Some(split) = &mut options.split {
        crate::splits::check_method(&split.method)?;
        if let Some(name) = &mut split.name {
            *name = name.trim().to_owned();
            crate::library::pattern(name)?;
        }
        if !(10..=LONGEST as u32).contains(&split.longer_than) {
            return Err(ApiError::invalid("only recordings of 10 seconds to 4 hours can be split"));
        }
    }
    options.folder = clean_path(&options.folder)?;
    let folder = match title {
        Some(title) if options.subfolder => own_folder(&options.folder, title),
        _ => options.folder.clone(),
    };
    auth.may_put(app, &folder)?;
    if let Some(id) = options.playlist {
        check_playlist(app, auth, id, &folder)?;
    }
    Ok((options, folder))
}

pub(crate) fn check_quality(quality: u32) -> ApiResult<()> {
    if QUALITIES.contains(&quality) {
        Ok(())
    } else {
        Err(ApiError::invalid("the quality must be 128, 192, 256 or 320"))
    }
}

/// Whether somebody may add songs of a folder to a playlist.
pub(crate) fn check_playlist(app: &App, auth: &Auth, id: i64, folder: &str) -> ApiResult<()> {
    let playlist = app.store.playlist(id)?;
    auth.station(Role::Manager, playlist.station)?;
    if playlist.source.is_some() {
        return Err(ApiError::conflict("this playlist plays the tracks of another one"));
    }
    if !app.store.folder_rules()?.allow(folder, &[playlist.station]) {
        return Err(ApiError::invalid("this station cannot use this folder"));
    }
    Ok(())
}

/// The folder for an album or playlist inside another one.
pub(super) fn own_folder(folder: &str, title: &str) -> String {
    let name = clean_name(title);
    let name = name.trim_matches([' ', '.']);
    let name = if clean_path(name).is_ok_and(|n| !n.is_empty()) { name } else { "Playlist" };
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

/// Something that somebody found, and its link.
pub(super) fn take(app: &App, auth: &Auth, id: &str) -> ApiResult<(Preview, String)> {
    let found = lock(&app.downloads.previews.found);
    let owner = owner(auth);
    let found =
        found.iter().find(|f| f.preview.id == id && f.owner == owner && f.at.elapsed() < EXPIRES);
    let found = found.ok_or_else(|| {
        ApiError::new(
            StatusCode::GONE,
            "preview_expired",
            "this preview has expired, look for the link again",
        )
    })?;
    Ok((found.preview.clone(), found.link.clone()))
}

/// Puts songs of a preview into the queue.
pub fn create(app: &Arc<App>, auth: &Auth, new: NewDownload) -> ApiResult<Batch> {
    let module = &app.downloads;
    module.ready()?;
    let options = match (new.options, auth.user) {
        (Some(options), _) => options,
        (None, Some(user)) => app.store.download_preference(user)?.unwrap_or_default(),
        (None, None) => return Err(ApiError::invalid("API keys have to send all options")),
    };
    let (preview, link) = take(app, auth, &new.preview)?;
    let mut names = given(new.names, &preview.songs)?;
    let mut seen = HashSet::new();
    let songs: Option<Vec<NewSong>> = new
        .songs
        .iter()
        .filter(|i| seen.insert(**i))
        .map(|i| {
            let s = preview.songs.get(*i)?;
            // Whoever chooses one that is there wants it again.
            let again = s.track.is_some();
            Some(NewSong { song: s.song.clone(), again, names: names.remove(i) })
        })
        .collect();
    let songs = songs.filter(|songs| !songs.is_empty());
    let songs = songs.ok_or_else(|| ApiError::invalid("choose at least one song"))?;
    let Preview { source, kind, title, .. } = preview;
    let title = if title.is_empty() {
        let first = &songs[0];
        first.names.as_ref().map_or(&first.song.title, |n| &n.title).clone()
    } else {
        title
    };
    let list = matches!(kind, Some(Kind::Album | Kind::Playlist));
    let (options, folder) = check_options(app, auth, options, list.then_some(title.as_str()))?;
    auth.target(app, &folder)?;
    let batch = NewBatch {
        title: &title,
        link: &link,
        source,
        options: &options,
        folder: &folder,
        created_by: &auth.name,
        watch: None,
    };
    let id = app.store.add_downloads(&batch, &songs)?;
    if let Some(user) = auth.user {
        // The playlist belongs to these songs, not to the next ones.
        let options = DownloadOptions { playlist: None, ..options };
        app.store.set_download_preference(user, &options)?;
    }
    queue::changed(app);
    Ok(app.store.download_batch(id)?)
}

#[cfg(test)]
mod tests {
    use super::{Correction, given, own_folder};

    #[test]
    fn names_written_by_hand_are_tidied() {
        let title = |title: &str| {
            let correction = Correction { song: 0, title: title.into(), artist: None };
            given(vec![correction], &[]).unwrap().remove(&0).unwrap().title
        };
        assert_eq!(title("One\tTwo\u{0}Three"), "One Two Three");
        assert_eq!(title(&"é".repeat(501)), "é".repeat(500));
    }

    #[test]
    fn lists_get_a_folder_with_a_possible_name() {
        for (folder, title, expected) in [
            ("", "Best of 2020", "Best of 2020"),
            ("Pop", "AC/DC: Live?", "Pop/AC_DC_ Live_"),
            ("Pop", "../..", "Pop/_"),
            ("Pop", "Vol. 1...", "Pop/Vol. 1"),
            ("Pop", "...", "Pop/audio"),
        ] {
            assert_eq!(own_folder(folder, title), expected, "{title}");
        }
    }
}
