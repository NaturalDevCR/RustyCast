//! Local analysis, on demand or from the durable queue. The playback and scan threads never wait for Python.
mod install;
mod process;
mod queue;
mod stems;
use crate::{
    app::{App, lock},
    error::{ApiError, ApiResult},
};
pub(crate) use install::{Action, launch};
use process::{Benchmark, Progress, Runner, Task, execute};
pub(crate) use queue::DeepJob;
pub(crate) use queue::{DeepSettings, DeepStatus, automatic, configure, enqueue, start, status};
use rustycast_cues::{Deep, Separator, Structure};
use std::collections::BTreeMap;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
pub(crate) use stems::{forecast_outro, outro};

#[derive(Default)]
pub(crate) struct Status {
    running: BTreeMap<i64, Active>,
    idle: Vec<Runner>,
    benchmark: Option<Benchmark>,
    failed: Option<i64>,
    settings: DeepSettings,
    stage: Option<&'static str>,
    progress: u8,
    problem: Option<String>,
    retry_after: Option<Instant>,
    logs: Vec<String>,
}

struct Active {
    started: Instant,
    estimated_total: Option<u64>,
    progress: Progress,
    threads: usize,
    gpu: bool,
}

impl Status {
    pub(crate) fn ids(&self) -> Vec<i64> {
        self.running.keys().copied().collect()
    }

    pub(crate) fn load(
        store: &rustycast_store::Store,
    ) -> Result<Self, rustycast_store::StoreError> {
        Ok(Self { settings: store.setting("deep")?.unwrap_or_default(), ..Self::default() })
    }
    pub(crate) fn ready(&self, app: &App) -> bool {
        self.settings.enabled()
            && self.stage.is_none()
            && python(app).is_some()
            && (self.settings.separator() != Separator::Small || install::small_ready(app))
    }
    fn log(&mut self, message: String) {
        if self.logs.len() >= 40 {
            self.logs.remove(0);
        }
        self.logs.push(format!("{} {}", jiff::Timestamp::now().strftime("%F %T UTC"), message));
    }
}

fn python(app: &App) -> Option<PathBuf> {
    external().or_else(|| install::interpreter(app))
}

fn external() -> Option<PathBuf> {
    std::env::var_os("RUSTYCAST_DEEP_PYTHON")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
}

pub(crate) fn view(app: &App, id: i64) -> ApiResult<Structure> {
    let status = lock(&app.deep);
    let mut map = app.store.structure(id)?;
    map.available = status.ready(app);
    if map.deep {
        map.stems = Some(stems::present(app, id));
    }
    map.processing = status.running.contains_key(&id);
    map.failed = status.failed == Some(id);
    Ok(map)
}

pub(crate) fn select(app: &Arc<App>, id: i64, enable: bool) -> ApiResult<()> {
    start_locked(app, &mut lock(&app.deep), id, enable, false)
}

fn start_locked(
    app: &Arc<App>,
    status: &mut Status,
    id: i64,
    enable: bool,
    queued: bool,
) -> ApiResult<()> {
    let track = app.store.track(id)?;
    let duration =
        track.duration.ok_or_else(|| ApiError::conflict("the track has not been analyzed yet"))?;
    if enable && !(30.0..=600.).contains(&duration) {
        return Err(ApiError::invalid(
            "deep analysis needs a song between 30 seconds and 10 minutes",
        ));
    }
    let hash = app.store.audio_identity(id)?;
    if status.running.contains_key(&id) {
        return Err(ApiError::conflict("deep analysis is already running"));
    }
    if !enable || (!queued && app.store.structure(id)?.cached) {
        app.store.use_model(id, &hash, enable, None)?;
        if status.failed == Some(id) {
            status.failed = None;
        }
        return Ok(());
    }
    if track.deep == Some(rustycast_store::DeepState::Excluded) {
        return Err(ApiError::conflict("track excluded from deep analysis"));
    }
    let interpreter = python(app)
        .filter(|_| status.ready(app))
        .ok_or_else(|| ApiError::conflict("deep analysis is not configured"))?;
    if !status.capacity(app) {
        return Err(ApiError::conflict("deep analysis is already running"));
    }
    let file =
        app.config.media_dir.join(track.path).canonicalize().map_err(|_| ApiError::not_found())?;
    if !file.starts_with(app.config.media_dir.canonicalize().map_err(ApiError::internal)?)
        || !file.is_file()
    {
        return Err(ApiError::not_found());
    }
    let previous = app.store.structure(id)?;
    let activate = !previous.cached || previous.deep;
    let separator = status.settings.separator();
    let stems = status.settings.stems();
    if queue::resource_limit(app, separator).is_some() {
        return Err(ApiError::conflict("not enough memory or disk for deep analysis"));
    }
    let threads = status.settings.per_job();
    let gpu = status.settings.gpu();
    let cached = status
        .idle
        .pop()
        .filter(|job| job.threads == threads && job.gpu == gpu)
        .and_then(|mut job| job.reusable().then_some(job));
    let worker = app.clone();
    std::thread::Builder::new()
        .name("rc-deep".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            let _ = rustix::process::nice(15);
            let mut runner = cached;
            let result = (|| -> WorkerResult<()> {
                if runner.is_none() {
                    runner = Some(Runner::spawn(
                        &worker,
                        &interpreter,
                        threads,
                        gpu,
                        separator,
                        "--serve",
                    )?);
                }
                let model = runner.as_mut().ok_or("missing worker")?.analyze(
                    &worker,
                    id,
                    &file,
                    duration as f32,
                    stems.then_some(hash.as_slice()),
                )?;
                if rustycast_media::content_hash(&file)?.as_slice() != hash {
                    return Err("recording changed during analysis".into());
                }
                worker.store.use_model(id, &hash, activate, Some(&model))?;
                Ok(())
            })();
            {
                let mut status = lock(&worker.deep);
                if result.is_ok()
                    && !worker.is_stopping()
                    && status.settings.enabled()
                    && !status.settings.paused()
                    && status.settings.per_job() == threads
                    && status.settings.gpu() == gpu
                    && status.settings.separator() == separator
                    && let Some(mut cached) = runner.take()
                    && cached.reusable()
                {
                    status.idle.push(cached);
                }
                if queued
                    && result.is_err()
                    && !worker.is_stopping()
                    && !matches!(result.as_ref(), Err(e) if e.is::<LowMemory>())
                    && let Err(e) = worker.store.remove_deep(Some(id))
                {
                    status.log(e.to_string());
                }
                if queued && matches!(result.as_ref(), Err(e) if e.is::<LowMemory>()) {
                    // Avoid repeatedly restarting a large recording when the worker releases RAM.
                    status.retry_after = Some(Instant::now() + Duration::from_secs(300));
                }
                let seconds =
                    status.running.remove(&id).map_or(0, |job| job.started.elapsed().as_secs());
                if let Err(e) = result {
                    tracing::warn!(track = id, "deep analysis: {e}");
                    status.failed = Some(id);
                    status.log(format!("#{id}: {e}"));
                } else {
                    let cache = if stems { ", stems" } else { "" };
                    status.log(format!(
                        "#{id}: OK ({separator:?}{cache}, {seconds}s, {threads} threads)"
                    ));
                }
            }
            worker.deep_signal.notify();
            worker.library_changed();
        })
        .map_err(ApiError::internal)?;
    status.running.insert(
        id,
        Active {
            threads,
            gpu,
            started: Instant::now(),
            estimated_total: None,
            progress: Progress { phase: "loading".into(), percent: 0, device: "".into() },
        },
    );
    if status.failed == Some(id) {
        status.failed = None;
    }
    Ok(())
}

type WorkerResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, thiserror::Error)]
#[error("stopped to reserve memory for playback")]
struct LowMemory;

fn validate(data: Deep, duration: f32) -> WorkerResult<Deep> {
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

/// Give the worker time to terminate its process group and drop temporary stems.
pub(crate) async fn finish(app: &App, limit: Duration) {
    let start = Instant::now();
    while start.elapsed() < limit {
        {
            let mut state = lock(&app.deep);
            state.idle.clear();
            if state.running.is_empty() && state.stage.is_none() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
