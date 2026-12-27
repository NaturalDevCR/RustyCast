use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use rustycast_media::{AnalysisError, FingerprintIndex, Tags, analyze, content_hash, similarity};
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
            let _ = app.store.mark_failed(id, &e.to_string());
        }
        lock(&shared.busy).retain(|b| *b != id);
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
