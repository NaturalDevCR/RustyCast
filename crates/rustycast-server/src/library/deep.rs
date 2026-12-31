//! Local analysis, on demand or from the durable queue. The playback and scan threads never wait for Python.
mod install;
mod queue;
use crate::{
    app::{App, lock},
    error::{ApiError, ApiResult},
};
pub(crate) use install::{Action, launch};
pub(crate) use queue::{DeepSettings, DeepStatus, automatic, configure, enqueue, start, status};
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
    pub(crate) running: Option<i64>,
    failed: Option<i64>,
    settings: DeepSettings,
    stage: Option<&'static str>,
    progress: u8,
    problem: Option<String>,
    retry_after: Option<Instant>,
    logs: Vec<String>,
}

impl Status {
    pub(crate) fn load(
        store: &rustycast_store::Store,
    ) -> Result<Self, rustycast_store::StoreError> {
        Ok(Self { settings: store.setting("deep")?.unwrap_or_default(), ..Self::default() })
    }
    pub(crate) fn ready(&self, app: &App) -> bool {
        self.settings.enabled() && self.stage.is_none() && python(app).is_some()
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
    map.processing = status.running == Some(id);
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
    if status.running == Some(id) {
        return Err(ApiError::conflict("deep analysis is already running"));
    }
    if !enable || app.store.structure(id)?.cached {
        app.store.use_model(id, &hash, enable, None)?;
        app.store.remove_deep(Some(id))?;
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
    if queue::resource_limit(app).is_some() {
        return Err(ApiError::conflict("not enough memory or disk for deep analysis"));
    }
    let threads = status.settings.threads();
    let worker = app.clone();
    std::thread::Builder::new()
        .name("rc-deep".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            let _ = rustix::process::nice(15);
            let result =
                run(&worker, &interpreter, &file, duration as f32, threads).and_then(|model| {
                    if rustycast_media::content_hash(&file)?.as_slice() != hash {
                        return Err("recording changed during analysis".into());
                    }
                    worker.store.use_model(id, &hash, true, Some(&model))?;
                    Ok(())
                });
            {
                let mut status = lock(&worker.deep);
                if queued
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
                status.running = None;
                if let Err(e) = result {
                    tracing::warn!(track = id, "deep analysis: {e}");
                    status.failed = Some(id);
                    status.log(format!("#{id}: {e}"));
                } else {
                    status.log(format!("#{id}: OK"));
                }
            }
            worker.deep_signal.notify();
            worker.library_changed();
        })
        .map_err(ApiError::internal)?;
    status.running = Some(id);
    status.failed = None;
    Ok(())
}

type WorkerResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, thiserror::Error)]
#[error("stopped to reserve memory for playback")]
struct LowMemory;

enum Task<'a> {
    Prepare,
    Test,
    Analyze(&'a Path),
}

fn execute(app: &App, python: &Path, task: Task<'_>, threads: usize) -> WorkerResult<Vec<u8>> {
    use rustix::process::{Pid, Signal, kill_process_group};
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir_in(&app.config.data_dir)?;
    let root = dir.path().canonicalize()?;
    let output = root.join("result.json");
    let log = root.join("worker.log");
    let mut cmd = Command::new(python);
    cmd.args(["-I", "-c", include_str!("deep.py")])
        .env("RUSTYCAST_DEEP_THREADS", threads.to_string());
    if external().as_deref() != Some(python) {
        let bin = python.parent().ok_or("invalid interpreter")?;
        cmd.env_clear()
            .env("PATH", std::env::join_paths([bin, Path::new("/usr/bin"), Path::new("/bin")])?)
            .env("HOME", &root)
            .env("TMPDIR", &root)
            .env("RUSTYCAST_DEEP_MANAGED", "1")
            .env("RUSTYCAST_DEEP_THREADS", threads.to_string());
    }
    match task {
        Task::Prepare => cmd.arg("--prepare"),
        Task::Test => cmd.arg("--test"),
        Task::Analyze(file) => cmd.arg(file).arg(&root),
    };
    let mut child = cmd
        .current_dir(&root)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&output)?)
        .stderr(fs::File::create(&log)?)
        .spawn()?;
    let start = Instant::now();
    let exit = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let low = app.config.memory.available().is_some_and(|left| left < 384 << 20);
        if low || app.is_stopping() || start.elapsed() > Duration::from_secs(1800) {
            if let Some(pid) = Pid::from_raw(child.id() as i32) {
                let _ = kill_process_group(pid, Signal::KILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            if low {
                return Err(LowMemory.into());
            }
            return Err("interrupted or timed out".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    if !exit.success() {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = fs::File::open(log)?;
        f.seek(SeekFrom::Start(f.metadata()?.len().saturating_sub(8192)))?;
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes)?;
        let message = String::from_utf8_lossy(&bytes);
        let detail = message
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("check packages and models");
        return Err(
            format!("worker {exit}: {}", detail.chars().take(300).collect::<String>()).into()
        );
    }
    if fs::metadata(&output)?.len() > 512 * 1024 {
        return Err("excessive worker output".into());
    }
    Ok(fs::read(output)?)
}

fn run(app: &App, python: &Path, file: &Path, duration: f32, threads: usize) -> WorkerResult<Deep> {
    let data: Deep = serde_json::from_slice(&execute(app, python, Task::Analyze(file), threads)?)?;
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
            let state = lock(&app.deep);
            if state.running.is_none() && state.stage.is_none() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
