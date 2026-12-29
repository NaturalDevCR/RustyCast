//! On-demand, local analysis. The playback and scan threads never wait for Python.
use crate::{
    app::{App, lock},
    error::{ApiError, ApiResult},
};
use rustycast_cues::{Deep, Structure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Status {
    running: Option<i64>,
    failed: Option<i64>,
}

fn python() -> Option<PathBuf> {
    std::env::var_os("RUSTYCAST_DEEP_PYTHON")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
}

pub(crate) fn view(app: &App, id: i64) -> ApiResult<Structure> {
    let status = lock(&app.deep);
    let mut map = app.store.structure(id)?;
    map.available = python().is_some();
    map.processing = status.running == Some(id);
    map.failed = status.failed == Some(id);
    Ok(map)
}

pub(crate) fn select(app: &Arc<App>, id: i64, enable: bool) -> ApiResult<()> {
    let track = app.store.track(id)?;
    let duration =
        track.duration.ok_or_else(|| ApiError::conflict("the track has not been analyzed yet"))?;
    if enable && !(30.0..=600.).contains(&duration) {
        return Err(ApiError::invalid(
            "deep analysis needs a song between 30 seconds and 10 minutes",
        ));
    }
    let mut status = lock(&app.deep);
    let hash = app.store.audio_identity(id)?;
    if status.running == Some(id) {
        return Err(ApiError::conflict("deep analysis is already running"));
    }
    if !enable || app.store.structure(id)?.cached {
        app.store.use_model(id, &hash, enable, None)?;
        if status.failed == Some(id) {
            status.failed = None;
        }
        return Ok(());
    }
    let interpreter =
        python().ok_or_else(|| ApiError::conflict("deep analysis is not configured"))?;
    if status.running.is_some() {
        return Err(ApiError::conflict("deep analysis is already running"));
    }
    let file =
        app.config.media_dir.join(track.path).canonicalize().map_err(|_| ApiError::not_found())?;
    if !file.starts_with(app.config.media_dir.canonicalize().map_err(ApiError::internal)?)
        || !file.is_file()
    {
        return Err(ApiError::not_found());
    }
    let worker = app.clone();
    std::thread::Builder::new()
        .name("rc-deep".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            let _ = rustix::process::nice(15);
            let result = run(&worker, &interpreter, &file, duration as f32).and_then(|model| {
                if rustycast_media::content_hash(&file)?.as_slice() != hash {
                    return Err("recording changed during analysis".into());
                }
                worker.store.use_model(id, &hash, true, Some(&model))?;
                Ok(())
            });
            {
                let mut status = lock(&worker.deep);
                status.running = None;
                if let Err(e) = result {
                    tracing::warn!(track = id, "deep analysis: {e}");
                    status.failed = Some(id);
                }
            }
            worker.library_changed();
        })
        .map_err(ApiError::internal)?;
    status.running = Some(id);
    status.failed = None;
    Ok(())
}

fn run(
    app: &App,
    python: &Path,
    file: &Path,
    duration: f32,
) -> Result<Deep, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let output = dir.path().join("result.json");
    let mut process = Command::new(python)
        .args(["-I", "-c", include_str!("deep.py")])
        .arg(file)
        .arg(dir.path())
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(fs::File::create(&output)?)
        .stderr(Stdio::from(fs::File::create(dir.path().join("analysis.log"))?))
        .spawn()?;
    let start = Instant::now();
    let exit = loop {
        if let Some(status) = process.try_wait()? {
            break status;
        }
        if app.is_stopping() || start.elapsed() > Duration::from_secs(1800) {
            let _ = process.kill();
            let _ = process.wait();
            return Err("interrupted or timed out".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    if !exit.success() || fs::metadata(&output)?.len() > 512 * 1024 {
        return Err(
            format!("worker exited with {exit}, check Python packages and model cache").into()
        );
    }
    let data: Deep = serde_json::from_slice(&fs::read(&output)?)?;
    let inside = |t: f32| (0.0..=duration + 0.1).contains(&t);
    if data.sections.is_empty()
        || data.sections.len() > 300
        || data.bars.len() > 1500
        || data.sections.iter().any(|m| !inside(m.time) || m.kind.is_none())
        || data.bars.iter().any(|t| !inside(*t))
        || data.vocals.iter().any(|[a, b]| !inside(*a) || !inside(*b) || b <= a)
        || data.vocals.windows(2).any(|pair| pair[0][1] > pair[1][0])
    {
        return Err("invalid section map".into());
    }
    Ok(data)
}
