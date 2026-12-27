use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use rustycast_media::{
    AnalysisError, FingerprintIndex, Rhythm, Tags, analyze, content_hash, detect_rhythm, similarity,
};
use rustycast_store::{AnalysisResult, CuePoints, StoreError};

use super::scan::media_available;
use crate::app::{App, lock};

/// Tracks that some thread is working on, and the index that all of them share.
#[derive(Default)]
struct Shared {
    busy: Mutex<Vec<i64>>,
    index: Mutex<Option<FingerprintIndex>>,
}

/// Starts the threads that analyze new files in the background.
pub fn analyze_tracks(app: &Arc<App>) -> std::io::Result<()> {
    let shared = Arc::new(Shared::default());
    for i in 0..app.config.analysis_threads {
        let (app, shared) = (Arc::downgrade(app), shared.clone());
        std::thread::Builder::new()
            .name(format!("rc-analysis-{i}"))
            .spawn(move || work(&app, &shared))?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    /// Everything about a new or changed file.
    Analyze,
    /// Only what older versions did not look for.
    Rhythm,
}

/// New files first. The rest of the library can wait.
fn next_job(app: &App, busy: &[i64]) -> Result<Option<(Job, i64, String)>, StoreError> {
    if let Some((id, path)) = app.store.next_unanalyzed(busy)? {
        return Ok(Some((Job::Analyze, id, path)));
    }
    Ok(app.store.next_without_rhythm(busy)?.map(|(id, path)| (Job::Rhythm, id, path)))
}

fn work(app: &Weak<App>, shared: &Shared) {
    // Audio always comes first. On Linux this affects only the calling thread.
    #[cfg(target_os = "linux")]
    let _ = rustix::process::nice(15);
    let mut seen = 0;
    let mut finished = 0u32;
    loop {
        let Some(app) = app.upgrade().filter(|a| !a.is_stopping()) else { return };
        let next = {
            let mut busy = lock(&shared.busy);
            let next = next_job(&app, &busy).unwrap_or_else(|e| {
                tracing::error!("analysis: {e}");
                None
            });
            busy.extend(next.as_ref().map(|n| n.1));
            next
        };
        let Some((job, id, path)) = next else {
            if finished > 0 {
                finished = 0;
                app.library_changed();
            }
            app.analyze.wait(&mut seen, Duration::from_secs(60));
            continue;
        };
        let result = match job {
            Job::Analyze => analyze_one(&app, shared, id, &path).map(|()| Outcome::Done),
            Job::Rhythm => find_rhythm(&app, id, &path),
        };
        lock(&shared.busy).retain(|b| *b != id);
        if let Ok(Outcome::MediaAway) = result {
            if finished > 0 {
                finished = 0;
                app.library_changed();
            }
            // The song stays as it is until the disk is back.
            app.analyze.wait(&mut seen, Duration::from_secs(60));
            continue;
        }
        if let Err(e) = result {
            tracing::error!(path, "analysis: {e}");
            match job {
                // Without this, the same track would be tried forever.
                Job::Analyze => {
                    let _ = app.store.mark_failed(id, &e.to_string());
                }
                // The song is fine, only the database is not. Try again later.
                Job::Rhythm => app.analyze.wait(&mut seen, Duration::from_secs(60)),
            }
        }
        finished += 1;
        if finished >= 25 {
            finished = 0;
            app.library_changed();
        }
    }
}

fn analyze_one(app: &App, shared: &Shared, id: i64, path: &str) -> Result<(), StoreError> {
    let file = app.config.media_dir.join(path);
    if !file.exists() {
        // The next scan finds out what happened to it.
        app.scan.notify();
        return app.store.mark_missing(&[id]);
    }
    let run = std::panic::AssertUnwindSafe(|| analyze(&file, || app.is_stopping()));
    let a = match std::panic::catch_unwind(run) {
        Ok(Ok(a)) => a,
        Ok(Err(AnalysisError::Cancelled)) => return Ok(()),
        Ok(Err(e)) => return app.store.mark_failed(id, &e.to_string()),
        Err(_) => return app.store.mark_failed(id, "the decoder crashed on this file"),
    };
    if a.duration < 0.1 {
        return app.store.mark_failed(id, "the file contains no audio");
    }
    let tags = Tags::read(&file).unwrap_or_default();
    let result = AnalysisResult {
        duration: a.duration,
        lufs: a.lufs,
        true_peak: a.true_peak_db,
        cue: CuePoints { cue_in: Some(a.cue_in), cue_out: Some(a.cue_out), mix_at: Some(a.mix_at) },
        waveform: a.waveform,
        content_hash: content_hash(&file)?.to_vec(),
        fingerprint: a.fingerprint,
        rhythm: a.rhythm,
        tag_bpm: tags.bpm,
        tag_key: tags.key,
    };
    match app.store.save_analysis(id, &result) {
        // Deleted in the meantime.
        Err(StoreError::NotFound) => return Ok(()),
        other => other?,
    }

    let mut index = lock(&shared.index);
    if index.is_none() {
        let mut new = FingerprintIndex::default();
        app.store.each_fingerprint(|track, print| new.add(track, &print))?;
        *index = Some(new);
    }
    let index = index.as_mut().expect("just loaded");
    let mut similar = Vec::new();
    for other in index.candidates(&result.fingerprint).into_iter().filter(|o| *o != id) {
        let Ok(print) = app.store.fingerprint(other) else { continue };
        let score = similarity(&result.fingerprint, &print);
        if score >= FingerprintIndex::SAME {
            similar.push((other, score));
        }
    }
    index.add(id, &result.fingerprint);
    app.store.save_duplicates(id, &similar)?;
    Ok(())
}

/// What became of a rhythm job.
enum Outcome {
    Done,
    /// The media folder is not there, so nothing was changed.
    MediaAway,
}

/// A file that is not there is only missing if the rest of the media folder is, and if it is
/// still supposed to be there.
fn file_gone(app: &App, id: i64, file: &Path) -> Result<Outcome, StoreError> {
    if !media_available(&app.config.media_dir) {
        return Ok(Outcome::MediaAway);
    }
    // The panel may have renamed, moved or trashed the song since the job started. The lock keeps
    // that from happening between this look and the mark.
    let _files = lock(&app.files);
    let track = match app.store.track(id) {
        Err(StoreError::NotFound) => return Ok(Outcome::Done),
        other => other?,
    };
    if track.trashed_at.is_some() || app.config.media_dir.join(&track.path) != file || file.exists()
    {
        return Ok(Outcome::Done);
    }
    // The next scan finds out what happened to it.
    app.scan.notify();
    app.store.mark_missing(&[id])?;
    Ok(Outcome::Done)
}

fn find_rhythm(app: &App, id: i64, path: &str) -> Result<Outcome, StoreError> {
    let file = app.config.media_dir.join(path);
    if !file.exists() {
        return file_gone(app, id, &file);
    }
    let run = std::panic::AssertUnwindSafe(|| detect_rhythm(&file, || app.is_stopping()));
    let rhythm = match std::panic::catch_unwind(run) {
        Ok(Ok(rhythm)) => rhythm,
        Ok(Err(AnalysisError::Cancelled)) => return Ok(Outcome::Done),
        // It could be played before, so this does not take it off the air.
        Ok(Err(e)) => {
            tracing::warn!(path, "tempo and key: {e}");
            Rhythm::default()
        }
        Err(_) => {
            tracing::warn!(path, "tempo and key: the decoder crashed on this file");
            Rhythm::default()
        }
    };
    save_rhythm(app, id, &file, &rhythm)
}

fn save_rhythm(app: &App, id: i64, file: &Path, rhythm: &Rhythm) -> Result<Outcome, StoreError> {
    let tags = Tags::read(file).unwrap_or_default();
    // A disk that goes away in the middle of a song can look like a shorter song without tags.
    if !file.exists() {
        return file_gone(app, id, file);
    }
    match app.store.save_rhythm(id, tags.bpm, tags.key, rhythm) {
        // Deleted in the meantime.
        Err(StoreError::NotFound) => Ok(Outcome::Done),
        other => other.map(|()| Outcome::Done),
    }
}

#[cfg(test)]
mod tests {
    use rustycast_store::FileInfo;

    use super::*;
    use crate::config::Config;

    /// A song with a tempo in its tags, whose file is gone by the time the result is saved.
    fn save_without_the_file(others_are_there: bool) -> (Option<f64>, bool) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::load(dir.path(), |_| None).unwrap();
        config.mdns = false;
        let app = App::new(config).unwrap();
        let media = &app.config.media_dir;
        std::fs::create_dir_all(media).unwrap();
        if others_are_there {
            std::fs::write(media.join("other.wav"), b"x").unwrap();
        }
        let song = FileInfo { path: "a.wav".into(), bpm: Some(128.0), ..Default::default() };
        let id = app.store.save_file(&song).unwrap();
        // What a read that stopped halfway would have found
        let partial = Rhythm { bpm: Some(90.0), ..Default::default() };
        save_rhythm(&app, id, &media.join("a.wav"), &partial).unwrap();
        let track = app.store.track(id).unwrap();
        (track.tempo.value, track.missing)
    }

    /// An app with two analyzed songs, the first of which still waits for its tempo.
    fn library() -> (tempfile::TempDir, Arc<App>, i64) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::load(dir.path(), |_| None).unwrap();
        config.mdns = false;
        let app = App::new(config).unwrap();
        let media = &app.config.media_dir;
        std::fs::create_dir_all(media).unwrap();
        for name in ["other.wav", "a.wav"] {
            std::fs::write(media.join(name), b"x").unwrap();
        }
        let song = FileInfo { path: "a.wav".into(), ..Default::default() };
        let id = app.store.save_file(&song).unwrap();
        (dir, app, id)
    }

    /// What the job does after the panel took the file away from where it was.
    fn save_after(take_away: impl FnOnce(&App, i64)) -> (bool, bool) {
        let (_dir, app, id) = library();
        let old = app.config.media_dir.join("a.wav");
        take_away(&app, id);
        assert!(!old.exists());
        let outcome = save_rhythm(&app, id, &old, &Rhythm::default()).unwrap();
        (matches!(outcome, Outcome::Done), app.store.track(id).unwrap().missing)
    }

    #[test]
    fn a_song_that_was_moved_meanwhile_is_not_missing() {
        let moved = save_after(|app, id| crate::library::rename_track(app, id, "b.wav").unwrap());
        assert_eq!(moved, (true, false));
    }

    #[test]
    fn a_song_that_was_trashed_meanwhile_is_not_missing() {
        let trashed = save_after(|app, id| crate::library::trash_tracks(app, &[id]).unwrap());
        assert_eq!(trashed, (true, false));
    }

    #[test]
    fn a_song_that_is_really_gone_is_missing_and_the_scan_learns_of_it() {
        let (_dir, app, id) = library();
        let file = app.config.media_dir.join("a.wav");
        std::fs::remove_file(&file).unwrap();
        save_rhythm(&app, id, &file, &Rhythm::default()).unwrap();
        assert!(app.store.track(id).unwrap().missing);
        let mut seen = 0;
        app.scan.wait(&mut seen, Duration::ZERO);
        assert_eq!(seen, 1);
    }

    #[test]
    fn new_songs_come_before_those_without_tempo() {
        let (_dir, app, old) = library();
        // As an older version would have left it. The new song has the lower number, so that the
        // order of the numbers alone does not give the answer.
        let c = rusqlite::Connection::open(app.config.database()).unwrap();
        let second = FileInfo { path: "other.wav".into(), ..Default::default() };
        let new = old;
        let old = app.store.save_file(&second).unwrap();
        c.execute("UPDATE track SET analysis = 'done' WHERE id = ?1", [old]).unwrap();
        let next = |busy: &[i64]| next_job(&app, busy).unwrap().map(|(job, id, _)| (job, id));
        assert!(next(&[]) == Some((Job::Analyze, new)));
        assert!(next(&[new]) == Some((Job::Rhythm, old)));
        assert!(next(&[new, old]).is_none());
    }

    #[test]
    fn a_disk_that_went_away_changes_nothing() {
        assert_eq!(save_without_the_file(false), (Some(128.0), false));
    }

    #[test]
    fn a_file_that_went_away_is_missing_and_keeps_its_tempo() {
        assert_eq!(save_without_the_file(true), (Some(128.0), true));
    }
}
