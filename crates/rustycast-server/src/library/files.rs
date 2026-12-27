use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use rustycast_downloads::naming::{Names, Pattern, PatternError};
use rustycast_media::{Artwork, Support, TagEdit, Tags, support};
use rustycast_store::{Track, now};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::scan::refresh_tags;
use crate::app::{App, lock};
use crate::error::{ApiError, ApiResult};

/// Days that a deleted track can be restored.
pub const TRASH_DAYS: i64 = 30;

/// Checks a path given by a user and returns it in its canonical form. This is what keeps
/// everybody inside the media folder.
pub fn clean_path(path: &str) -> ApiResult<String> {
    let path = path.trim_matches('/');
    if path.is_empty() {
        return Ok(String::new());
    }
    for part in path.split('/') {
        let bad = part.is_empty()
            || part.starts_with('.')
            || part.len() > 240
            || part.trim() != part
            || part.chars().any(|c| {
                c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            });
        if bad {
            return Err(ApiError::invalid(format!("`{part}` cannot be used as a name")));
        }
    }
    if path.len() > 1000 || path.split('/').count() > 20 {
        return Err(ApiError::invalid("the path is too long"));
    }
    Ok(path.to_owned())
}

/// Turns the name of an uploaded file into one that is allowed everywhere.
pub fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_start_matches('.').trim();
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut stem = stem.trim_end();
    while stem.len() > 200 {
        stem = &stem[..stem.char_indices().next_back().map_or(0, |(i, _)| i)];
    }
    let stem = if stem.is_empty() { "audio" } else { stem };
    if extension.is_empty() { stem.to_owned() } else { format!("{stem}.{extension}") }
}

/// The name of a file made of what is known about a song. Dots in front would hide the file, and
/// nothing but them would cost the extension: `None` if there is nothing else.
pub fn made_name(stem: &str, extension: &str) -> Option<String> {
    let stem = stem.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
    (!stem.is_empty()).then(|| clean_name(&format!("{stem}.{extension}")))
}

/// Adds a number to a name until it is free.
pub(crate) fn numbered_name(folder: &str, name: &str, free: impl Fn(&str) -> bool) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let join = |name: String| if folder.is_empty() { name } else { format!("{folder}/{name}") };
    (1u32..)
        .map(|n| match n {
            1 => join(name.to_owned()),
            n => join(format!("{stem} ({n}).{extension}")),
        })
        .find(|p| free(p))
        .expect("there is always another number")
}

/// Finds a name that is still free by adding a number.
pub fn free_name(media: &Path, folder: &str, name: &str) -> String {
    numbered_name(folder, name, |p| std::fs::symlink_metadata(media.join(p)).is_err())
}

/// How the names of unfinished copies begin. A scan deletes those that a sudden end left.
pub(super) const PART: &str = ".rustycast-part-";

/// Like `rename`, but works between file systems and never replaces an existing file.
pub(crate) fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            let part = to.with_file_name(format!("{PART}{}", file_name(&to.to_string_lossy())));
            let copied = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to));
            if copied.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            copied?;
            std::fs::remove_file(from)
        }
        other => other,
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn create_folder(app: &App, folder: &str) -> ApiResult<()> {
    let folder = clean_path(folder)?;
    if folder.is_empty() {
        return Err(ApiError::invalid("the folder needs a name"));
    }
    Ok(std::fs::create_dir_all(app.config.media_dir.join(folder))?)
}

/// All folders on disk, including empty ones.
pub fn list_folders(app: &App) -> ApiResult<Vec<String>> {
    fn walk(folder: &Path, prefix: &str, out: &mut Vec<String>, depth: u32) {
        let Ok(entries) = std::fs::read_dir(folder) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|n| !n.starts_with('.')) else { continue };
            if depth < 32 && entry.path().is_dir() {
                let path =
                    if prefix.is_empty() { name.to_owned() } else { format!("{prefix}/{name}") };
                walk(&entry.path(), &path, out, depth + 1);
                out.push(path);
            }
        }
    }
    let mut folders = Vec::new();
    walk(&app.config.media_dir, "", &mut folders, 0);
    folders.sort_by_key(|f| f.to_lowercase());
    Ok(folders)
}

pub fn rename_folder(app: &App, from: &str, to: &str) -> ApiResult<()> {
    let (from, to) = (clean_path(from)?, clean_path(to)?);
    if from.is_empty() || to.is_empty() || to.starts_with(&format!("{from}/")) {
        return Err(ApiError::invalid("this folder cannot be moved there"));
    }
    let _files = lock(&app.files);
    let (old, new) = (app.config.media_dir.join(&from), app.config.media_dir.join(&to));
    if !old.is_dir() {
        return Err(ApiError::not_found());
    }
    // Some file systems ignore upper and lower case, so the new name may seem to exist.
    if new.exists() && from.to_lowercase() != to.to_lowercase() {
        return Err(ApiError::conflict("a folder with this name already exists"));
    }
    if let Some(parent) = new.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&old, &new)?;
    if let Err(e) = app.store.move_folder(&from, &to) {
        std::fs::rename(&new, &old)?;
        return Err(e.into());
    }
    Ok(())
}

/// Removes a folder and the empty ones inside. With `tracks`, those inside go to the trash first.
pub fn delete_folder(app: &App, folder: &str, tracks: bool) -> ApiResult<()> {
    let folder = clean_path(folder)?;
    if folder.is_empty() {
        return Err(ApiError::invalid("this folder cannot be deleted"));
    }
    let path = app.config.media_dir.join(&folder);
    if tracks {
        trash_tracks(app, &app.store.tracks_inside(&folder)?)?;
    }
    let _files = lock(&app.files);
    if path.is_dir() {
        remove_empty(&path)?;
    } else if !tracks {
        return Err(ApiError::not_found());
    }
    Ok(app.store.forget_folder(&folder)?)
}

/// Files that computers leave behind when somebody opens a folder.
const JUNK: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

fn remove_empty(folder: &Path) -> ApiResult<()> {
    fn empty(folder: &Path) -> io::Result<bool> {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let junk = entry.file_name().to_str().is_some_and(|n| JUNK.contains(&n));
            // Links are not followed.
            if !junk && !(entry.file_type()?.is_dir() && empty(&entry.path())?) {
                return Ok(false);
            }
        }
        Ok(true)
    }
    if !empty(folder)? {
        return Err(ApiError::conflict("the folder contains other files"));
    }
    Ok(std::fs::remove_dir_all(folder)?)
}

pub fn move_tracks(app: &App, ids: &[i64], folder: &str) -> ApiResult<()> {
    let folder = clean_path(folder)?;
    let media = &app.config.media_dir;
    for id in ids {
        let _files = lock(&app.files);
        let track = app.store.track(*id)?;
        let target = free_name(media, &folder, file_name(&track.path));
        if track.path.rsplit_once('/').map_or("", |p| p.0) == folder {
            continue;
        }
        put(app, &track, &target)?;
    }
    Ok(())
}

/// What a file is on the disk, whatever it is called, and how many names it has.
fn identity(path: &Path) -> Option<((u64, u64), u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).ok().map(|m| ((m.dev(), m.ino()), m.nlink()))
}

/// Whether two paths are names of one file, as on a disk that ignores upper and lower case or how
/// accents are written. A file with more links has names of their own, so only the same path counts.
fn same_file(a: &Path, b: &Path) -> bool {
    match (identity(a), identity(b)) {
        (Some(x), Some(y)) => a == b || one_file(x, y),
        _ => false,
    }
}

/// Whether what two different paths lead to is one file with a single name.
fn one_file((a, links): ((u64, u64), u64), (b, _): ((u64, u64), u64)) -> bool {
    // Some file systems number no files, and say 0 for each.
    a == b && a.1 != 0 && links == 1
}

/// Gives a track another path. Never replaces another file. Call it with the files locked.
fn put(app: &App, track: &Track, to: &str) -> ApiResult<()> {
    let media = &app.config.media_dir;
    let (old, new) = (media.join(&track.path), media.join(to));
    // Back in the same way: another folder may be on another disk.
    let step = if same_file(&old, &new) { |a, b| std::fs::rename(a, b) } else { move_file };
    step(&old, &new)?;
    if let Err(e) = app.store.move_track(track.id, to) {
        step(&new, &old)?;
        return Err(e.into());
    }
    Ok(())
}

pub fn rename_track(app: &App, id: i64, name: &str) -> ApiResult<()> {
    let _files = lock(&app.files);
    let track = app.store.track(id)?;
    let (folder, old) = track.path.rsplit_once('/').unwrap_or(("", &track.path));
    let name = clean_path(name)?;
    let extension = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    if name.contains('/') || extension(&name) != extension(old) {
        return Err(ApiError::invalid("the file name must keep its extension"));
    }
    let target = if folder.is_empty() { name } else { format!("{folder}/{name}") };
    put(app, &track, &target)
}

/// Checks a format of names that somebody wrote.
pub fn pattern(text: &str) -> ApiResult<Pattern> {
    Pattern::new(text.trim()).map_err(|e| match e {
        PatternError::TooLong => {
            ApiError::invalid("the format of names can have up to 200 characters")
        }
        PatternError::Slash => ApiError::invalid("the format of names cannot contain a slash"),
        PatternError::Unknown(piece) => {
            ApiError::invalid(format!("`{piece}` cannot be a part of names"))
        }
        PatternError::Same => {
            ApiError::invalid("the format of names needs the number or the title")
        }
    })
}

/// What a file is called afterwards.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct NewName {
    pub track: i64,
    /// Both relative to the media folder.
    pub from: String,
    pub to: String,
    /// Why it keeps its name.
    pub problem: Option<String>,
}

/// Names files after what is known about them, numbered from `first` in this order. With `dry_run`,
/// only tells what would happen.
pub fn rename_tracks(
    app: &App,
    ids: &[i64],
    pattern: &Pattern,
    first: usize,
    dry_run: bool,
) -> ApiResult<Vec<NewName>> {
    let media = &app.config.media_dir;
    let mut seen = HashSet::new();
    let ids: Vec<i64> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
    let last = first + ids.len().saturating_sub(1);
    let _files = lock(&app.files);
    // All are read before the first one is renamed, so that an unknown one stops nothing halfway.
    let tracks = ids.into_iter().map(|id| app.store.track(id)).collect::<Result<Vec<_>, _>>()?;
    // Also those of missing files, which no other track can get.
    let known = app.store.known_files()?;
    // Paths that are free by now, the files that had them, and the paths that are not free any more.
    // The latter in lower case, because some disks make no difference.
    let (mut left, mut taken) = (HashSet::new(), HashSet::new());
    let mut moved_away: HashMap<_, PathBuf> = HashMap::new();
    let mut names = Vec::with_capacity(tracks.len());
    for (i, track) in tracks.into_iter().enumerate() {
        let (id, from) = (track.id, track.path.clone());
        let old_file = media.join(&from);
        // It may have left the disk without this being known yet.
        let there = identity(&old_file).map(|(file, _)| file);
        let available = writable(&track).and_then(|()| there.map(|_| ()).ok_or_else(unavailable));
        if let Err(e) = available {
            names.push(NewName { track: id, to: from.clone(), from, problem: Some(e.message) });
            continue;
        }
        let (folder, old) = from.rsplit_once('/').unwrap_or(("", &from));
        let extension = old.rsplit_once('.').map_or("", |p| p.1);
        let known_names = Names {
            artist: &track.artist,
            title: &track.title,
            album: &track.album,
            year: track.year,
        };
        let named = pattern.name(&known_names, first + i, last);
        let Some(name) = made_name(&named, extension) else {
            let problem = Some("there is nothing to name the file after".to_owned());
            names.push(NewName { track: id, to: from.clone(), from, problem });
            continue;
        };
        let to = numbered_name(folder, &name, |p| {
            if p == from {
                return true;
            }
            if taken.contains(&p.to_lowercase()) || known.contains_key(p) && !left.contains(p) {
                return false;
            }
            let file = media.join(p);
            // In a preview, the files that would have moved away are still there.
            identity(&file).is_none_or(|(found, _)| {
                same_file(&old_file, &file)
                    || moved_away.get(&found).is_some_and(|gone| same_file(gone, &file))
            })
        });
        let moved = if dry_run || to == from { Ok(()) } else { put(app, &track, &to) };
        let problem = moved.err().map(|e| e.message);
        if problem.is_none() {
            taken.insert(to.to_lowercase());
            if let Some(file) = there.filter(|_| to != from) {
                moved_away.insert(file, old_file);
                left.insert(from.clone());
            }
        }
        let to = if problem.is_some() { from.clone() } else { to };
        names.push(NewName { track: id, from, to, problem });
    }
    Ok(names)
}

/// One that was renamed, as `rename_tracks` told it.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct Renamed {
    pub track: i64,
    pub from: String,
    pub to: String,
}

/// Gives files back the names they had before. One that cannot have it stops no others. Those in
/// `hidden` belong to somebody else and look as if they did not exist.
pub fn undo_names(app: &App, done: &[Renamed], hidden: &HashSet<i64>) -> Vec<NewName> {
    let _files = lock(&app.files);
    // The last first: some names were only free thanks to the one before.
    let mut names: Vec<NewName> = done
        .iter()
        .rev()
        .map(|one| {
            let undone = if one.from == one.to {
                Ok(())
            } else if hidden.contains(&one.track) {
                Err(ApiError::not_found())
            } else {
                undo_name(app, one)
            };
            let problem = undone.err().map(|e| e.message);
            let to = if problem.is_some() { &one.to } else { &one.from };
            NewName { track: one.track, from: one.to.clone(), to: to.clone(), problem }
        })
        .collect();
    names.reverse();
    names
}

fn undo_name(app: &App, one: &Renamed) -> ApiResult<()> {
    let track = app.store.track(one.track)?;
    if track.path != one.to {
        return Err(ApiError::conflict("the file has changed since then"));
    }
    writable(&track)?;
    identity(&app.config.media_dir.join(&track.path)).ok_or_else(unavailable)?;
    // Not `clean_path`: a file that was copied here by hand may be called what nobody could type.
    // The folder has to be written like the current one, so nothing leads out of it.
    let (folder, old) = track.path.rsplit_once('/').map_or(("", &*track.path), |(f, n)| (f, n));
    let name = one.from.rsplit('/').next().unwrap_or_default();
    let beside = if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
    let extension = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    if one.from != beside
        || name.starts_with('.')
        || name.chars().any(char::is_control)
        || extension(name) != extension(old)
    {
        return Err(ApiError::invalid(format!("`{}` cannot be used as a name", one.from)));
    }
    // A missing file keeps its name.
    if app.store.track_by_path(&one.from)?.is_some() {
        return Err(std::io::Error::from(io::ErrorKind::AlreadyExists).into());
    }
    put(app, &track, &one.from)
}

/// Where a deleted track waits. The database keeps the original place in front of it.
fn trash_file(app: &App, id: i64, path: &str) -> PathBuf {
    let extension = path.rsplit_once('.').map_or("", |p| p.1);
    app.config.trash_dir().join(format!("{id}.{extension}"))
}

/// The original path is kept behind this prefix, which no real path can have.
fn trash_path(id: i64, path: &str) -> String {
    format!(".trash/{id}/{path}")
}

fn original_path(path: &str) -> &str {
    path.splitn(3, '/').nth(2).unwrap_or(path)
}

pub fn trash_tracks(app: &App, ids: &[i64]) -> ApiResult<()> {
    for id in ids {
        let _files = lock(&app.files);
        let track = app.store.track(*id)?;
        if track.trashed_at.is_some() {
            continue;
        }
        let file = app.config.media_dir.join(&track.path);
        if file.exists() {
            let target = trash_file(app, *id, &track.path);
            let _ = std::fs::remove_file(&target);
            move_file(&file, &target)?;
        }
        app.store.trash_track(*id, &trash_path(*id, &track.path))?;
    }
    Ok(())
}

pub fn restore_tracks(app: &App, ids: &[i64]) -> ApiResult<()> {
    let media = &app.config.media_dir;
    for id in ids {
        let _files = lock(&app.files);
        let track = app.store.track(*id)?;
        if track.trashed_at.is_none() {
            continue;
        }
        let path = original_path(&track.path);
        let file = trash_file(app, *id, path);
        if !file.exists() {
            return Err(ApiError::conflict(format!("the file of `{path}` no longer exists")));
        }
        let folder = path.rsplit_once('/').map_or("", |p| p.0);
        let target = free_name(media, folder, file_name(path));
        let restored = media.join(&target);
        move_file(&file, &restored)?;
        if let Err(e) = app.store.restore_track(*id, &target) {
            // A missing track may have this path. It would get the file with the next scan.
            move_file(&restored, &file)?;
            return Err(e.into());
        }
    }
    Ok(())
}

/// Deletes tracks from the trash for good.
pub fn purge_tracks(app: &App, tracks: &[(i64, String)]) -> ApiResult<()> {
    for (id, path) in tracks {
        match std::fs::remove_file(trash_file(app, *id, original_path(path))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => app.store.forget_track(*id)?,
        }
    }
    Ok(())
}

pub fn empty_old_trash(app: &App) -> ApiResult<()> {
    purge_tracks(app, &app.store.trashed_before(now() - TRASH_DAYS * 86_400)?)
}

fn writable(track: &Track) -> ApiResult<()> {
    if track.missing || track.trashed_at.is_some() {
        return Err(unavailable());
    }
    Ok(())
}

fn unavailable() -> ApiError {
    ApiError::conflict("the file is not available")
}

pub fn edit_tags(app: &App, id: i64, edit: &TagEdit) -> ApiResult<()> {
    let _files = lock(&app.files);
    let track = app.store.track(id)?;
    writable(&track)?;
    let file = app.config.media_dir.join(&track.path);
    let mut edit = edit.clone();
    // With a title in the file, the artist is no longer guessed. One that only the library knows
    // has to go into the file too.
    if edit.artist.is_none()
        && edit.title.as_ref().is_some_and(|t| !t.trim().is_empty())
        && !track.artist.is_empty()
        && Tags::read(&file).is_ok_and(|tags| tags.artist.is_none())
    {
        edit.artist = Some(track.artist.clone());
    }
    Tags::write(&file, &edit)
        .map_err(|e| ApiError::invalid(format!("the tags could not be written: {e}")))?;
    Ok(refresh_tags(app, track, &edit)?)
}

pub fn set_artwork(app: &App, id: i64, image: Option<Vec<u8>>) -> ApiResult<()> {
    let image = image.map(|data| prepare_cover(&data, false)).transpose()?;
    let _files = lock(&app.files);
    let track = app.store.track(id)?;
    writable(&track)?;
    Tags::write_artwork(&app.config.media_dir.join(&track.path), image)
        .map_err(|e| ApiError::invalid(format!("the cover could not be written: {e}")))?;
    let _ = std::fs::remove_file(thumbnail_file(app, id));
    Ok(refresh_tags(app, track, &TagEdit::default())?)
}

fn decode_image(data: &[u8]) -> ApiResult<image::DynamicImage> {
    let bad = |e: image::ImageError| ApiError::invalid(format!("this image cannot be used: {e}"));
    let mut reader = image::ImageReader::new(io::Cursor::new(data)).with_guessed_format()?;
    // A small file can claim to be a gigantic picture.
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(12_000), Some(12_000));
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    reader.decode().map_err(bad)
}

fn to_jpeg(image: &image::DynamicImage, size: u32) -> ApiResult<Vec<u8>> {
    let small = if image.width() > size || image.height() > size {
        image.resize(size, size, image::imageops::FilterType::CatmullRom)
    } else {
        image.clone()
    };
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
    small.to_rgb8().write_with_encoder(encoder).map_err(ApiError::internal)?;
    Ok(out)
}

/// Pictures are always converted, so nothing but pixels gets into the files. `square`: only the
/// middle of a wide one.
pub(crate) fn prepare_cover(data: &[u8], square: bool) -> ApiResult<Vec<u8>> {
    let mut image = decode_image(data)?;
    let (width, height) = (image.width(), image.height());
    if square && width > height {
        image = image.crop_imm((width - height) / 2, 0, height, height);
    }
    to_jpeg(&image, 1200)
}

/// The background of a public page.
pub fn background(data: &[u8]) -> ApiResult<Vec<u8>> {
    to_jpeg(&decode_image(data)?, 2560)
}

/// The logo of a public page, which may be transparent.
pub fn logo(data: &[u8]) -> ApiResult<Vec<u8>> {
    let image = decode_image(data)?;
    let image = if image.width().max(image.height()) > 800 {
        image.resize(800, 800, image::imageops::FilterType::CatmullRom)
    } else {
        image
    };
    let mut out = io::Cursor::new(Vec::new());
    image.to_rgba8().write_to(&mut out, image::ImageFormat::Png).map_err(ApiError::internal)?;
    Ok(out.into_inner())
}

fn thumbnail_file(app: &App, id: i64) -> PathBuf {
    app.config.cache_dir().join("covers").join(format!("{id}.jpg"))
}

/// The cover as a JPEG of at most 600 pixels.
pub fn artwork(app: &App, id: i64) -> ApiResult<Vec<u8>> {
    let track = app.store.track(id)?;
    if !track.has_artwork {
        return Err(ApiError::not_found());
    }
    let file = app.config.media_dir.join(&track.path);
    let cache = thumbnail_file(app, id);
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(cached), Some(source)) = (modified(&cache), modified(&file))
        && cached >= source
    {
        return Ok(std::fs::read(&cache)?);
    }
    let Artwork { data, .. } =
        Tags::artwork(&file).map_err(|_| ApiError::not_found())?.ok_or_else(ApiError::not_found)?;
    let jpeg = to_jpeg(&decode_image(&data)?, 600)?;
    if let Some(folder) = cache.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Only a cache, so a full disk is no reason to fail.
    let _ = std::fs::write(&cache, &jpeg);
    Ok(jpeg)
}

pub fn is_audio(name: &str) -> bool {
    support(Path::new(name)) != Support::NotAudio
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_cannot_leave_the_media_folder() {
        assert_eq!(clean_path("/Jazz/Miles Davis/").unwrap(), "Jazz/Miles Davis");
        assert_eq!(clean_path("").unwrap(), "");
        for bad in
            ["..", "a/../b", "./a", "a//b", ".hidden", "a/.trash", "a\\b", "a\0", "C:", " a", "a\n"]
        {
            assert!(clean_path(bad).is_err(), "{bad:?}");
        }
        assert!(clean_path(&"x/".repeat(30)).is_err());
    }

    #[test]
    fn uploaded_names_become_harmless() {
        assert_eq!(clean_name("../../etc/passwd.mp3"), "_.._etc_passwd.mp3");
        assert_eq!(clean_name("AC/DC: Thunderstruck?.mp3"), "AC_DC_ Thunderstruck_.mp3");
        assert_eq!(clean_name(".mp3"), "mp3");
        let long = clean_name(&format!("{}.flac", "ñ".repeat(300)));
        assert!(long.len() <= 210 && long.ends_with(".flac"));
        for name in ["../../etc/passwd.mp3", "a:b.mp3", "...x.mp3", " .mp3 "] {
            assert!(clean_path(&clean_name(name)).is_ok(), "{name}");
        }
    }

    #[test]
    fn moving_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("a.mp3"), "a").unwrap();
        std::fs::write(p("b.mp3"), "b").unwrap();
        assert!(move_file(&p("a.mp3"), &p("b.mp3")).is_err());
        assert_eq!(free_name(dir.path(), "", "a.mp3"), "a (2).mp3");
        move_file(&p("a.mp3"), &p("new/a.mp3")).unwrap();
        assert_eq!(std::fs::read(p("new/a.mp3")).unwrap(), b"a");
        assert_eq!(free_name(dir.path(), "new", "a.mp3"), "new/a (2).mp3");
    }

    #[test]
    fn another_link_to_a_file_is_another_name() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("a.mp3"), "a").unwrap();
        std::fs::hard_link(p("a.mp3"), p("b.mp3")).unwrap();
        assert!(same_file(&p("a.mp3"), &p("a.mp3")));
        assert!(!same_file(&p("a.mp3"), &p("b.mp3")));
        // Only where the disk makes no difference between these.
        // With a second link the two cannot be told apart from another spelling, so it is refused.
        assert!(!same_file(&p("a.mp3"), &p("B.mp3")));
        std::fs::remove_file(p("b.mp3")).unwrap();
        assert_eq!(same_file(&p("a.mp3"), &p("A.mp3")), p("A.mp3").exists());
    }

    #[test]
    fn files_without_a_number_are_not_the_same() {
        assert!(one_file(((1, 7), 1), ((1, 7), 1)));
        assert!(!one_file(((1, 7), 1), ((2, 7), 1)));
        assert!(!one_file(((1, 0), 1), ((1, 0), 1)));
    }
}
