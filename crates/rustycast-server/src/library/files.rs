use std::io;
use std::path::{Path, PathBuf};

use rustycast_media::{Artwork, Support, TagEdit, Tags, support};
use rustycast_store::{Track, now};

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

/// Finds a name that is still free by adding a number.
pub fn free_name(media: &Path, folder: &str, name: &str) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let join = |name: String| if folder.is_empty() { name } else { format!("{folder}/{name}") };
    (1u32..)
        .map(|n| match n {
            1 => join(name.to_owned()),
            n => join(format!("{stem} ({n}).{extension}")),
        })
        .find(|p| std::fs::symlink_metadata(media.join(p)).is_err())
        .expect("there is always another number")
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
        move_file(&media.join(&track.path), &media.join(&target))?;
        app.store.move_track(*id, &target)?;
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
    let media = &app.config.media_dir;
    if target.to_lowercase() == track.path.to_lowercase() {
        std::fs::rename(media.join(&track.path), media.join(&target))?;
    } else {
        move_file(&media.join(&track.path), &media.join(&target))?;
    }
    Ok(app.store.move_track(id, &target)?)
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
        move_file(&file, &media.join(&target))?;
        app.store.restore_track(*id, &target)?;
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
        return Err(ApiError::conflict("the file is not available"));
    }
    Ok(())
}

pub fn edit_tags(app: &App, id: i64, edit: &TagEdit) -> ApiResult<()> {
    let _files = lock(&app.files);
    let track = app.store.track(id)?;
    writable(&track)?;
    Tags::write(&app.config.media_dir.join(&track.path), edit)
        .map_err(|e| ApiError::invalid(format!("the tags could not be written: {e}")))?;
    Ok(refresh_tags(app, id, &track.path)?)
}

pub fn set_artwork(app: &App, id: i64, image: Option<Vec<u8>>) -> ApiResult<()> {
    let image = image.map(|data| prepare_cover(&data, false)).transpose()?;
    let _files = lock(&app.files);
    let track = app.store.track(id)?;
    writable(&track)?;
    Tags::write_artwork(&app.config.media_dir.join(&track.path), image)
        .map_err(|e| ApiError::invalid(format!("the cover could not be written: {e}")))?;
    let _ = std::fs::remove_file(thumbnail_file(app, id));
    Ok(refresh_tags(app, id, &track.path)?)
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
}
