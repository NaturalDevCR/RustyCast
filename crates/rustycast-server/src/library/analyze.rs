use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use rustycast_media::{AnalysisError, FingerprintIndex, analyze, content_hash, similarity};
use rustycast_store::{AnalysisResult, CuePoints, StoreError};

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
            let next = app.store.next_unanalyzed(&busy).unwrap_or_else(|e| {
                tracing::error!("analysis: {e}");
                None
            });
            busy.extend(next.as_ref().map(|n| n.0));
            next
        };
        let Some((id, path)) = next else {
            if finished > 0 {
                finished = 0;
                app.library_changed();
            }
            app.analyze.wait(&mut seen, Duration::from_secs(60));
            continue;
        };
        if let Err(e) = analyze_one(&app, shared, id, &path) {
            tracing::error!(path, "analysis: {e}");
            // Without this, the same track would be tried forever.
            let _ = give_up(&app, id, &path, Some(&e.to_string()));
        }
        lock(&shared.busy).retain(|b| *b != id);
        finished += 1;
        if finished >= 25 {
            finished = 0;
            app.library_changed();
        }
    }
}

/// Takes a track that could not be analyzed out of circulation. One that was renamed meanwhile stays
/// as it is and has its turn again under the new name.
fn give_up(app: &App, id: i64, path: &str, reason: Option<&str>) -> Result<(), StoreError> {
    // Renaming changes the disk first and the database after it.
    let _files = lock(&app.files);
    if !app.config.media_dir.join(path).exists() {
        // The next scan finds out what happened to it.
        app.scan.notify();
        return app.store.mark_missing(&[(id, path)]);
    }
    // Without a reason it was only gone for a moment.
    reason.map_or(Ok(()), |reason| app.store.mark_failed(id, path, reason))
}

fn analyze_one(app: &App, shared: &Shared, id: i64, path: &str) -> Result<(), StoreError> {
    let file = app.config.media_dir.join(path);
    if !file.exists() {
        return give_up(app, id, path, None);
    }
    let run = std::panic::AssertUnwindSafe(|| analyze(&file, || app.is_stopping()));
    let a = match std::panic::catch_unwind(run) {
        Ok(Ok(a)) => a,
        Ok(Err(AnalysisError::Cancelled)) => return Ok(()),
        Ok(Err(e)) => return give_up(app, id, path, Some(&e.to_string())),
        Err(_) => return give_up(app, id, path, Some("the decoder crashed on this file")),
    };
    if a.duration < 0.1 {
        return give_up(app, id, path, Some("the file contains no audio"));
    }
    let result = AnalysisResult {
        duration: a.duration,
        lufs: a.lufs,
        true_peak: a.true_peak_db,
        cue: CuePoints { cue_in: Some(a.cue_in), cue_out: Some(a.cue_out), mix_at: Some(a.mix_at) },
        waveform: a.waveform,
        content_hash: content_hash(&file)?.to_vec(),
        fingerprint: a.fingerprint,
    };
    match app.store.save_analysis(id, path, &result) {
        // Deleted or renamed in the meantime. A renamed one has its turn again.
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    use rustycast_store::{AnalysisState, FileInfo, Track};

    use super::*;
    use crate::config::Config;

    fn app(dir: &tempfile::TempDir) -> Arc<App> {
        App::new(Config::load(dir.path(), |_| None).unwrap()).unwrap()
    }

    fn add(app: &App, path: &str) -> i64 {
        app.store.save_file(&FileInfo { path: path.into(), ..Default::default() }).unwrap()
    }

    fn state(app: &App, id: i64) -> (AnalysisState, bool) {
        let Track { analysis, missing, .. } = app.store.track(id).unwrap();
        (analysis, missing)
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
    fn a_track_renamed_since_its_path_was_read_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let (app, shared) = (app(&dir), Shared::default());
        let media = &app.config.media_dir;
        let id = add(&app, "new.wav");
        std::fs::write(media.join("new.wav"), wav()).unwrap();
        analyze_one(&app, &shared, id, "old.wav").unwrap();
        assert_eq!(state(&app, id), (AnalysisState::Pending, false), "nothing is there");
        std::fs::write(media.join("old.wav"), "no audio").unwrap();
        analyze_one(&app, &shared, id, "old.wav").unwrap();
        assert_eq!(state(&app, id), (AnalysisState::Pending, false), "another file is there");

        // Without a renaming, both still count.
        let broken = add(&app, "old.wav");
        analyze_one(&app, &shared, broken, "old.wav").unwrap();
        assert_eq!(state(&app, broken), (AnalysisState::Failed, false));
        let gone = add(&app, "gone.wav");
        analyze_one(&app, &shared, gone, "gone.wav").unwrap();
        assert_eq!(state(&app, gone), (AnalysisState::Pending, true));
    }

    #[test]
    fn a_renamed_track_gets_nothing_from_the_file_that_took_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let (app, shared) = (app(&dir), Shared::default());
        let id = add(&app, "new.wav");
        std::fs::write(app.config.media_dir.join("old.wav"), wav()).unwrap();
        analyze_one(&app, &shared, id, "old.wav").unwrap();
        assert_eq!(state(&app, id), (AnalysisState::Pending, false));
        assert_eq!(app.store.known_files().unwrap()["new.wav"].content_hash, None);

        // Its turn comes again under the new name.
        std::fs::write(app.config.media_dir.join("new.wav"), wav()).unwrap();
        analyze_one(&app, &shared, id, "new.wav").unwrap();
        assert_eq!(state(&app, id), (AnalysisState::Done, false));
        assert!(app.store.known_files().unwrap()["new.wav"].content_hash.is_some());
    }

    #[test]
    fn a_failure_waits_for_a_renaming_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(&dir);
        let media = &app.config.media_dir;
        std::fs::write(media.join("old.wav"), "no audio").unwrap();
        let id = add(&app, "old.wav");
        let files = lock(&app.files);
        analyze_tracks(&app).unwrap();
        // Time for the wrong thing to happen. The right one does not depend on it.
        std::thread::sleep(Duration::from_millis(500));
        std::fs::write(media.join("new.wav"), wav()).unwrap();
        std::fs::remove_file(media.join("old.wav")).unwrap();
        app.store.move_track(id, "new.wav").unwrap();
        drop(files);

        let start = Instant::now();
        while state(&app, id).0 == AnalysisState::Pending {
            assert!(start.elapsed() < Duration::from_secs(30), "never analyzed");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(state(&app, id), (AnalysisState::Done, false));
        app.stopping.store(true, Ordering::Release);
        app.analyze.notify();
    }
}
