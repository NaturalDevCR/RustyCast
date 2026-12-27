use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notify::{EventKind, RecursiveMode, Watcher};
use rustycast_media::{Support, TagEdit, Tags, content_hash, support};
use rustycast_store::{FileInfo, KnownFile, StoreError, Track, now};

use super::files::PART;
use crate::app::{AlertKind, App, lock};

/// Not every file system reports changes, network shares in particular.
const INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Files that were modified just now may still be growing.
const SETTLE_SECS: i64 = 4;

/// False if the folder is gone or empty, as is the case when a disk is not mounted.
pub fn media_available(media: &Path) -> bool {
    std::fs::read_dir(media).is_ok_and(|entries| {
        entries.flatten().any(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
    })
}

struct Found {
    size: i64,
    mtime: i64,
}

fn found(path: &Path) -> std::io::Result<Found> {
    let meta = std::fs::metadata(path)?;
    let mtime = meta.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    Ok(Found { size: meta.len() as i64, mtime })
}

/// Older than a day, so that nobody is still writing it.
fn is_old(entry: &std::fs::DirEntry) -> bool {
    let modified = entry.metadata().and_then(|m| m.modified());
    modified.is_ok_and(|at| at.elapsed().is_ok_and(|age| age.as_secs() > 86_400))
}

fn walk(
    folder: &Path,
    prefix: &str,
    out: &mut HashMap<String, Found>,
    depth: u32,
) -> std::io::Result<()> {
    if depth > 32 {
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            tracing::warn!(
                "ignoring a file whose name is not valid UTF-8: {}",
                entry.path().display()
            );
            continue;
        };
        if name.starts_with('.') {
            if name.starts_with(PART) && is_old(&entry) {
                let _ = std::fs::remove_file(entry.path());
            }
            continue;
        }
        let relative = if prefix.is_empty() { name.to_owned() } else { format!("{prefix}/{name}") };
        let path = entry.path();
        // Follows symbolic links, which are a common way to add another disk.
        if path.is_dir() {
            walk(&path, &relative, out, depth + 1)?;
        } else if support(&path) != Support::NotAudio
            && let Ok(file) = found(&path)
        {
            out.insert(relative, file);
        }
    }
    Ok(())
}

/// What is known already about a file without tags. The rest is guessed from its name.
#[derive(Default)]
struct Known {
    title: Option<String>,
    artist: Option<String>,
}

/// Reads what the database should know about a file.
fn describe(media: &Path, relative: &str, known: Known) -> std::io::Result<FileInfo> {
    let path = media.join(relative);
    let file = found(&path)?;
    let tags = Tags::read(&path).unwrap_or_default();
    let (title, artist) = match tags.title {
        Some(title) => (title, tags.artist),
        None => {
            // The file may have another name than when these were guessed.
            let (artist, title) = Tags::guess_from_name(&path);
            (known.title.unwrap_or(title), tags.artist.or(known.artist).or(artist))
        }
    };
    Ok(FileInfo {
        path: relative.to_owned(),
        size: file.size,
        mtime: file.mtime,
        title,
        artist: artist.unwrap_or_default(),
        album: tags.album.unwrap_or_default(),
        genre: tags.genre.unwrap_or_default(),
        year: tags.year,
        has_artwork: tags.has_artwork,
        bpm: tags.bpm,
        key: tags.key,
    })
}

/// Adds or updates a single file at once, for example after an upload.
pub fn import(app: &App, relative: &str) -> Result<i64, StoreError> {
    let known = app.store.track_by_path(relative)?;
    let known = known.map(|t| Known { title: Some(t.title), artist: Some(t.artist) });
    let info = describe(&app.config.media_dir, relative, known.unwrap_or_default())?;
    app.store.save_file(&info)
}

/// Updates tags after they were written into the file. What `edit` emptied is guessed again.
pub fn refresh_tags(app: &App, track: Track, edit: &TagEdit) -> Result<(), StoreError> {
    let known = Known {
        // The artist belongs to the title: if there was none, it is guessed along with it.
        artist: Some(track.artist)
            .filter(|a| edit.artist.is_none() && (edit.title.is_none() || !a.is_empty())),
        title: edit.title.is_none().then_some(track.title),
    };
    let info = describe(&app.config.media_dir, &track.path, known)?;
    let hash = content_hash(&app.config.media_dir.join(&track.path))?;
    app.store.save_tags(track.id, &info, &hash)
}

/// Compares the disk with the database. Returns true if it should be repeated soon.
pub fn scan(app: &App) -> Result<bool, StoreError> {
    let media = &app.config.media_dir;
    let known = app.store.known_files()?;
    if !media_available(media) {
        // Nothing is ever forgotten because of a missing disk.
        if known.values().any(|k| !k.missing) {
            app.alert("media", AlertKind::MediaUnavailable, None, media.display().to_string());
        }
        return Ok(false);
    }
    let mut files = HashMap::new();
    walk(media, "", &mut files, 0)?;
    app.clear_alert("media");

    let mut again = false;
    let mut fresh: Vec<&String> = files
        .iter()
        .filter(|(path, f)| known.get(*path).is_none_or(|k| k.size != f.size || k.mtime != f.mtime))
        .filter(|(_, f)| {
            let settled = !(0..SETTLE_SECS).contains(&(now() - f.mtime));
            again |= !settled;
            settled
        })
        .map(|(path, _)| path)
        .collect();
    fresh.sort();
    let back: Vec<i64> = known
        .iter()
        .filter(|(path, k)| {
            k.missing && files.get(*path).is_some_and(|f| f.size == k.size && f.mtime == k.mtime)
        })
        .map(|(_, k)| k.id)
        .collect();
    let mut gone: HashMap<&String, &KnownFile> =
        known.iter().filter(|(path, _)| !files.contains_key(*path)).collect();
    let changes = !fresh.is_empty() || !back.is_empty() || gone.values().any(|k| !k.missing);
    app.store.mark_present(&back)?;

    for (i, path) in fresh.into_iter().enumerate() {
        if app.is_stopping() {
            return Ok(false);
        }
        let _files = lock(&app.files);
        // Something may have happened since the folders were read.
        let current = app.store.track_by_path(path)?;
        if !media.join(path).exists() || current.is_some() != known.contains_key(path) {
            again = true;
            continue;
        }
        let moved = if known.contains_key(path) {
            None
        } else {
            moved_from(media, path, &files[path], &gone)
        };
        match moved {
            Some(old) => {
                app.store.move_track(gone[&old].id, path)?;
                gone.remove(&old);
            }
            None => {
                import(app, path)?;
            }
        }
        if i % 200 == 199 {
            app.analyze.notify();
            app.library_changed();
        }
    }
    {
        // Renaming changes the disk first and the database after it.
        let _files = lock(&app.files);
        let vanished: Vec<(i64, &str)> = gone
            .iter()
            .filter(|(path, k)| !k.missing && !media.join(path).exists())
            .map(|(path, k)| (k.id, path.as_str()))
            .collect();
        app.store.mark_missing(&vanished)?;
    }
    if changes {
        app.analyze.notify();
        app.library_changed();
    }
    Ok(again)
}

/// Recognizes a file that was renamed or moved outside of the panel, so that playlists keep it.
fn moved_from(
    media: &Path,
    path: &str,
    file: &Found,
    gone: &HashMap<&String, &KnownFile>,
) -> Option<String> {
    let mut suspects =
        gone.iter().filter(|(_, k)| k.size == file.size && k.content_hash.is_some()).peekable();
    suspects.peek()?;
    let hash = content_hash(&media.join(path)).ok()?;
    suspects
        .find(|(_, k)| k.content_hash.as_deref() == Some(&hash))
        .map(|(path, _)| path.to_string())
}

/// Keeps the database in step with the disk. Runs until the server stops.
pub fn watch(app: Weak<App>, media: PathBuf) {
    let signal = app.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let relevant = event.is_ok_and(|e| !matches!(e.kind, EventKind::Access(_)));
        if relevant && let Some(app) = signal.upgrade() {
            app.scan.notify();
        }
    })
    .map_err(|e| tracing::warn!("changes on disk are only found every ten minutes: {e}"))
    .ok();
    if let Some(w) = &mut watcher
        && let Err(e) = w.watch(&media, RecursiveMode::Recursive)
    {
        tracing::warn!("changes on disk are only found every ten minutes: {e}");
    }
    let mut seen = 0;
    loop {
        let Some(app) = app.upgrade().filter(|a| !a.is_stopping()) else { return };
        let started = SystemTime::now();
        let again = scan(&app).unwrap_or_else(|e| {
            tracing::error!("reading the media folder: {e}");
            false
        });
        tracing::debug!("media folder read in {:?}", started.elapsed().unwrap_or_default());
        app.scan.wait(&mut seen, if again { Duration::from_secs(3) } else { INTERVAL });
        // Copying an album causes hundreds of events. Wait until it is quiet.
        for _ in 0..30 {
            let before = seen;
            app.scan.wait(&mut seen, Duration::from_secs(1));
            if seen == before {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_scan_during_a_renaming_misses_no_track() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Config::load(dir.path(), |_| None).unwrap()).unwrap();
        let (old, new) =
            (app.config.media_dir.join("old.wav"), app.config.media_dir.join("new.wav"));
        std::fs::write(&old, "x").unwrap();
        // Long enough ago to count as complete.
        let time = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(time).unwrap();
        scan(&app).unwrap();
        let id = app.store.track_by_path("old.wav").unwrap().unwrap().id;

        std::thread::scope(|scope| {
            let files = lock(&app.files);
            std::fs::rename(&old, &new).unwrap();
            // Goes away as soon as the scan has read the database and the folders.
            app.alert("media", AlertKind::MediaUnavailable, None, "");
            let scan = scope.spawn(|| scan(&app).unwrap());
            while !app.alerts().is_empty() {
                assert!(!scan.is_finished(), "the alert stayed");
                std::thread::sleep(Duration::from_millis(5));
            }
            app.store.move_track(id, "new.wav").unwrap();
            drop(files);
            assert!(scan.join().unwrap(), "it should look again");
        });
        assert!(!app.store.track(id).unwrap().missing);

        std::fs::remove_file(&new).unwrap();
        std::fs::write(dir.path().join("media/other.txt"), "x").unwrap();
        scan(&app).unwrap();
        assert!(app.store.track(id).unwrap().missing, "really gone");
    }
}
