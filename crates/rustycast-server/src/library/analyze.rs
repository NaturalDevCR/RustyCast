use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use rustycast_media::{
    Analysis, AnalysisError, FingerprintIndex, Rhythm, Tags, analyze, content_hash, detect_rhythm,
    similarity,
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
            Job::Analyze => analyze_one(&app, shared, id, &path),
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

fn analyze_one(app: &App, shared: &Shared, id: i64, path: &str) -> Result<Outcome, StoreError> {
    let file = app.config.media_dir.join(path);
    if !file.exists() {
        return file_gone(app, id, &file);
    }
    let run = std::panic::AssertUnwindSafe(|| analyze(&file, || app.is_stopping()));
    let a = match std::panic::catch_unwind(run) {
        Ok(Ok(a)) => a,
        Ok(Err(AnalysisError::Cancelled)) => return Ok(Outcome::Done),
        Ok(Err(e)) => return give_up(app, id, &file, &e.to_string()),
        Err(_) => return give_up(app, id, &file, "the decoder crashed on this file"),
    };
    if a.duration < 0.1 {
        return give_up(app, id, &file, "the file contains no audio");
    }
    save_analysis(app, shared, id, &file, a)
}

/// A song only failed if its file is still there. Otherwise that was the reason for the error.
fn give_up(app: &App, id: i64, file: &Path, error: &str) -> Result<Outcome, StoreError> {
    {
        let _files = lock(&app.files);
        if file.exists() {
            if belongs_at(app, id, file)? {
                app.store.mark_failed(id, error)?;
            }
            return Ok(Outcome::Done);
        }
    }
    file_gone(app, id, file)
}

fn save_analysis(
    app: &App,
    shared: &Shared,
    id: i64,
    file: &Path,
    a: Analysis,
) -> Result<Outcome, StoreError> {
    let tags = Tags::read(file).unwrap_or_default();
    let content_hash = match content_hash(file) {
        Ok(hash) => hash.to_vec(),
        Err(e) => return give_up(app, id, file, &e.to_string()),
    };
    let result = AnalysisResult {
        duration: a.duration,
        lufs: a.lufs,
        true_peak: a.true_peak_db,
        cue: CuePoints { cue_in: Some(a.cue_in), cue_out: Some(a.cue_out), mix_at: Some(a.mix_at) },
        waveform: a.waveform,
        content_hash,
        fingerprint: a.fingerprint,
        rhythm: a.rhythm,
        tag_bpm: tags.bpm,
        tag_key: tags.key,
    };
    match app.store.save_analysis(id, &result) {
        // Deleted in the meantime.
        Err(StoreError::NotFound) => return Ok(Outcome::Done),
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
    Ok(Outcome::Done)
}

/// What became of a job.
enum Outcome {
    Done,
    /// The media folder is not there, so nothing was changed.
    MediaAway,
}

/// False if the panel renamed, moved, trashed or deleted the song since the job started. Only
/// certain while `app.files` is locked.
fn belongs_at(app: &App, id: i64, file: &Path) -> Result<bool, StoreError> {
    match app.store.track(id) {
        Ok(t) => Ok(t.trashed_at.is_none() && app.config.media_dir.join(&t.path) == file),
        Err(StoreError::NotFound) => Ok(false),
        Err(e) => Err(e),
    }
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
    if !belongs_at(app, id, file)? || file.exists() {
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
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    use rustycast_store::{AnalysisState, FileInfo};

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

    fn state(app: &App, id: i64) -> (AnalysisState, bool) {
        let track = app.store.track(id).unwrap();
        (track.analysis, track.missing)
    }

    /// What the decoder found in a song before its file was taken away.
    fn decoded() -> Analysis {
        Analysis {
            duration: 10.0,
            lufs: None,
            true_peak_db: -1.0,
            cue_in: 0.0,
            cue_out: 10.0,
            mix_at: 9.0,
            waveform: Vec::new(),
            fingerprint: Vec::new(),
            rhythm: Rhythm::default(),
        }
    }

    /// What the analysis does after the file was taken away, once for every moment at which it can
    /// find out: before it starts, in the decoder, and when the result is saved.
    fn analyze_after(take_away: impl Fn(&App, i64)) -> [(bool, AnalysisState, bool); 3] {
        let shared = Shared::default();
        ["start", "decoder", "result"].map(|moment| {
            let (_dir, app, id) = library();
            take_away(&app, id);
            let file = app.config.media_dir.join("a.wav");
            let outcome = match moment {
                "start" => analyze_one(&app, &shared, id, "a.wav"),
                "decoder" => give_up(&app, id, &file, "No such file or directory"),
                _ => save_analysis(&app, &shared, id, &file, decoded()),
            };
            let outcome = outcome.unwrap();
            let (analysis, missing) = state(&app, id);
            (matches!(outcome, Outcome::MediaAway), analysis, missing)
        })
    }

    #[test]
    fn a_new_song_waits_for_the_disk() {
        let unmounted = analyze_after(|app, _| {
            let media = &app.config.media_dir;
            std::fs::rename(media, media.with_extension("away")).unwrap();
            std::fs::create_dir(media).unwrap();
        });
        assert_eq!(unmounted, [(true, AnalysisState::Pending, false); 3]);
    }

    #[test]
    fn a_new_song_that_was_moved_meanwhile_stays_pending() {
        let moved = analyze_after(|app, id| {
            crate::library::rename_track(app, id, "b.wav").unwrap();
        });
        assert_eq!(moved, [(false, AnalysisState::Pending, false); 3]);
    }

    #[test]
    fn a_new_song_that_was_trashed_meanwhile_stays_pending() {
        let trashed = analyze_after(|app, id| {
            crate::library::trash_tracks(app, &[id]).unwrap();
        });
        assert_eq!(trashed, [(false, AnalysisState::Pending, false); 3]);
    }

    #[test]
    fn a_new_song_that_is_really_gone_is_missing() {
        let gone = analyze_after(|app, _| {
            std::fs::remove_file(app.config.media_dir.join("a.wav")).unwrap();
        });
        assert_eq!(gone, [(false, AnalysisState::Pending, true); 3]);
    }

    #[test]
    fn a_damaged_song_that_is_still_there_has_failed() {
        let (_dir, app, id) = library();
        analyze_one(&app, &Shared::default(), id, "a.wav").unwrap();
        assert_eq!(state(&app, id), (AnalysisState::Failed, false));
    }

    #[test]
    fn a_song_does_not_fail_because_of_the_file_that_took_its_name() {
        let (_dir, app, id) = library();
        crate::library::rename_track(&app, id, "b.wav").unwrap();
        std::fs::write(app.config.media_dir.join("a.wav"), b"x").unwrap();
        analyze_one(&app, &Shared::default(), id, "a.wav").unwrap();
        assert_eq!(state(&app, id), (AnalysisState::Pending, false));
    }

    /// Waits until the thread is done with a song, and then stops the thread.
    fn finish(app: &App, id: i64) -> (AnalysisState, bool) {
        let start = Instant::now();
        while state(app, id) == (AnalysisState::Pending, false) {
            assert!(start.elapsed() < Duration::from_secs(30), "never analyzed");
            std::thread::sleep(Duration::from_millis(20));
        }
        app.stopping.store(true, Ordering::Release);
        app.analyze.notify();
        state(app, id)
    }

    #[test]
    fn the_thread_sleeps_while_the_disk_is_away() {
        let (_dir, app, id) = library();
        let media = &app.config.media_dir;
        let away = media.with_extension("away");
        std::fs::rename(media, &away).unwrap();
        analyze_tracks(&app).unwrap();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(state(&app, id), (AnalysisState::Pending, false));
        // A thread that kept trying would find the damaged song at once.
        std::fs::rename(&away, media).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(state(&app, id), (AnalysisState::Pending, false));
        app.analyze.notify();
        assert_eq!(finish(&app, id), (AnalysisState::Failed, false));
    }

    /// One second of a square wave.
    fn wav() -> Vec<u8> {
        let mut wav = b"RIFF\xa4\x3e\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        for n in [8000u32, 16_000] {
            wav.extend(n.to_le_bytes());
        }
        wav.extend(b"\x02\0\x10\0data\x80\x3e\0\0");
        wav.extend((0..8000).flat_map(|i| if i / 20 % 2 == 0 { [0, 32] } else { [0, 224] }));
        wav
    }

    #[test]
    fn a_song_that_is_being_moved_is_analyzed_in_its_new_place() {
        let (_dir, app, id) = library();
        let media = &app.config.media_dir;
        // The panel holds this lock while it changes first the disk and then the database.
        let files = lock(&app.files);
        std::fs::remove_file(media.join("a.wav")).unwrap();
        std::fs::write(media.join("b.wav"), wav()).unwrap();
        analyze_tracks(&app).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        app.store.move_track(id, "b.wav").unwrap();
        drop(files);
        assert_eq!(finish(&app, id), (AnalysisState::Done, false));
    }
}
