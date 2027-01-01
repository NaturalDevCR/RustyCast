//! The database owns the queue, including jobs in flight. One dispatcher budgets CPU and memory.
use super::*;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeepSettings {
    enabled: bool,
    automatic: bool,
    threads: usize,
    /// Zero chooses one job per four CPU threads, up to four.
    parallel: Option<usize>,
    gpu: Option<bool>,
    separator: Option<Separator>,
    stems: Option<bool>,
    start_hour: u8,
    end_hour: u8,
    paused: bool,
    exclusions: Option<rustycast_store::DeepExclusions>,
}

fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}
impl Default for DeepSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            automatic: false,
            threads: cpus().min(2),
            parallel: Some(0),
            gpu: Some(false),
            separator: Some(Separator::Demucs),
            stems: Some(false),
            start_hour: 0,
            end_hour: 0,
            paused: false,
            exclusions: Some(Default::default()),
        }
    }
}
impl DeepSettings {
    fn allows(&self, hour: u8) -> bool {
        let (a, b) = (self.start_hour, self.end_hour);
        if a < b { (a..b).contains(&hour) } else { hour >= a || hour < b }
    }
    pub(super) fn threads(&self) -> usize {
        self.threads.clamp(1, cpus().min(16))
    }
    pub(super) fn paused(&self) -> bool {
        self.paused
    }
    pub(super) fn gpu(&self) -> bool {
        external().is_some() && self.gpu.unwrap_or(false)
    }
    pub(super) fn reset_separator(&mut self) {
        self.separator = Some(Separator::Demucs);
    }
    pub(super) fn separator(&self) -> Separator {
        self.separator.unwrap_or_default()
    }
    pub(super) fn stems(&self) -> bool {
        self.stems.unwrap_or(false)
    }
    fn slots(&self) -> usize {
        let threads = self.threads();
        if self.gpu() || self.separator() == Separator::Small {
            return 1;
        }
        match self.parallel.unwrap_or(0) {
            0 => (threads / 4).clamp(1, 4),
            n => n.clamp(1, threads.min(4)),
        }
    }
    pub(super) fn per_job(&self) -> usize {
        self.threads() / self.slots()
    }
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct DeepJob {
    pub id: i64,
    pub track: rustycast_store::DeepTrack,
    phase: String,
    percent: u8,
    elapsed: u64,
    remaining: Option<u64>,
    device: String,
    threads: usize,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct DeepStatus {
    supported: bool,
    installed: bool,
    small_installed: bool,
    external: bool,
    ready: bool,
    memory: Option<u64>,
    disk: Option<u64>,
    cpus: usize,
    version: Option<String>,
    stage: Option<String>,
    progress: u8,
    problem: Option<String>,
    logs: Vec<String>,
    running: Option<i64>,
    current: Option<rustycast_store::DeepTrack>,
    jobs: Vec<DeepJob>,
    benchmark: Option<Benchmark>,
    slots: usize,
    queued: usize,
    paused: Option<String>,
    settings: DeepSettings,
}

pub(crate) fn status(app: &App) -> ApiResult<DeepStatus> {
    let state = lock(&app.deep);
    let version = install::version(app);
    let external = external().is_some();
    let jobs = state.jobs(app, None)?;
    Ok(DeepStatus {
        supported: install::supported(),
        small_installed: install::small_ready(app),
        installed: external || version.is_some(),
        external,
        ready: state.ready(app),
        memory: app.config.memory.available(),
        disk: super::super::free_space(&app.config.data_dir),
        cpus: cpus(),
        version,
        stage: state.stage.map(String::from),
        progress: state.progress,
        problem: state.problem.clone(),
        logs: state.logs.clone(),
        running: jobs.first().map(|j| j.id),
        current: jobs.first().map(|j| j.track.clone()),
        jobs,
        slots: state.settings.slots(),
        benchmark: state.benchmark.clone(),
        queued: app.store.deep_pending(state.ids())?,
        paused: state.pause(app).map(String::from),
        settings: DeepSettings { threads: state.settings.threads(), ..state.settings.clone() },
    })
}

pub(crate) fn configure(app: &App, mut settings: DeepSettings) -> ApiResult<()> {
    if settings.parallel.unwrap_or_default() > 4
        || settings.threads() != settings.threads
        || settings.start_hour > 23
        || settings.end_hour > 23
    {
        return Err(ApiError::invalid("invalid thread count or schedule"));
    }
    let mut state = lock(&app.deep);
    settings.parallel = settings.parallel.or(state.settings.parallel);
    settings.gpu = settings.gpu.or(state.settings.gpu);
    settings.separator = settings.separator.or(state.settings.separator);
    settings.stems = settings.stems.or(state.settings.stems);
    if settings.separator() != state.settings.separator() {
        if state.stage.is_some() || !state.running.is_empty() {
            return Err(ApiError::conflict("deep analysis is already running"));
        }
        if settings.separator() == Separator::Small && !install::small_ready(app) {
            return Err(ApiError::conflict("install Stem Fission Small first"));
        }
    }
    // Older panels send all their settings on pause, without exclusions.
    if settings.exclusions.is_none() {
        settings.exclusions.clone_from(&state.settings.exclusions);
    }
    if settings.exclusions.as_ref().is_some_and(|rules| !rules.valid()) {
        return Err(ApiError::invalid("invalid deep analysis exclusions"));
    }
    if settings.exclusions == state.settings.exclusions {
        app.store.set_setting("deep", &settings)?;
    } else {
        app.store.save_deep_settings(&settings, &state.ids())?;
    }
    if settings.separator() != state.settings.separator() {
        state.benchmark = None;
        state.idle.clear();
    }
    if settings.per_job() != state.settings.per_job()
        || settings.gpu() != state.settings.gpu()
        || settings.paused
        || !settings.enabled
    {
        state.idle.clear();
    }
    state.settings = settings;
    drop(state);
    app.deep_signal.notify();
    app.library_changed();
    Ok(())
}

pub(crate) fn enqueue(app: &App, tracks: Option<&[i64]>, folder: Option<&str>) -> ApiResult<usize> {
    let state = lock(&app.deep);
    if !state.ready(app) {
        return Err(ApiError::conflict("deep analysis is not configured"));
    }
    let added = app.store.queue_deep(tracks, folder, &state.ids(), true)?;
    drop(state);
    if added > 0 {
        app.deep_signal.notify();
        app.library_changed();
    }
    Ok(added)
}

pub(crate) fn automatic(app: &App, id: i64) {
    let state = lock(&app.deep);
    if state.settings.enabled && state.settings.automatic && python(app).is_some() {
        match app.store.queue_deep(Some(&[id]), None, &state.ids(), false) {
            Err(e) => tracing::warn!("queuing deep analysis: {e}"),
            Ok(n) if n > 0 => app.deep_signal.notify(),
            _ => {}
        }
    }
}

impl Status {
    pub(crate) fn jobs(&self, app: &App, stations: Option<&[i64]>) -> ApiResult<Vec<DeepJob>> {
        let mut jobs = Vec::new();
        for (&id, active) in &self.running {
            let Some(track) = app.store.deep_track(Some(id), stations)? else { continue };
            let elapsed = active.started.elapsed().as_secs();
            let percent = active.progress.percent.min(99);
            let remaining = active
                .estimated_total
                .filter(|total| *total > elapsed)
                .map(|total| total - elapsed);
            jobs.push(DeepJob {
                id,
                track,
                elapsed,
                remaining,
                percent,
                threads: active.threads,
                phase: active.progress.phase.clone(),
                device: active.progress.device.clone(),
            });
        }
        Ok(jobs)
    }

    pub(super) fn capacity(&self, app: &App) -> bool {
        let n = self.running.len();
        if n == 0 {
            return true;
        }
        n < self.settings.slots()
            && !self.running.values().any(|j| j.gpu)
            && self.running.values().map(|j| j.threads).sum::<usize>() + self.settings.per_job()
                <= self.settings.threads()
            && app.config.memory.available().is_some_and(|m| m >= ((n as u64 + 1) * 3) << 30)
            && super::super::free_space(&app.config.data_dir)
                .is_some_and(|m| m >= (n as u64 + 1) << 30)
    }
    fn pause(&self, app: &App) -> Option<&'static str> {
        if !self.settings.enabled {
            Some("disabled")
        } else if self.settings.paused {
            Some("manual")
        } else if !self.ready(app) {
            Some("unavailable")
        } else if self.retry_after.is_some_and(|deadline| Instant::now() < deadline) {
            Some("memory")
        } else if !self.settings.allows(jiff::ZonedDateTime::now().hour() as u8) {
            Some("schedule")
        } else {
            resource_limit(app, self.settings.separator())
        }
    }
}

pub(super) fn resource_limit(app: &App, separator: Separator) -> Option<&'static str> {
    let gib = if separator == Separator::Small { 6 } else { 3 };
    if app.config.memory.available().is_some_and(|n| n < gib << 30) {
        Some("memory")
    } else if super::super::free_space(&app.config.data_dir).is_some_and(|n| n < 1 << 30) {
        Some("disk")
    } else {
        None
    }
}

fn tick(app: &Arc<App>) -> ApiResult<()> {
    let mut state = lock(&app.deep);
    if state.pause(app).is_some() {
        state.idle.clear();
        return Ok(());
    }
    state.idle.retain_mut(Runner::reusable);
    if !state.capacity(app) {
        return Ok(());
    }
    let Some((id, eligible)) = app.store.next_deep(&state.ids())? else { return Ok(()) };
    if eligible {
        match start_locked(app, &mut state, id, true, true) {
            Ok(()) => {
                app.deep_signal.notify();
                return Ok(());
            }
            Err(_) if resource_limit(app, state.settings.separator()).is_some() => return Ok(()),
            Err(e) => state.log(format!("#{id}: {}", e.message)),
        }
    }
    app.store.remove_deep(Some(id))?;
    app.deep_signal.notify();
    Ok(())
}

pub(crate) fn start(app: &Arc<App>) -> std::io::Result<()> {
    let weak = Arc::downgrade(app);
    std::thread::Builder::new().name("rc-deep-queue".into()).spawn(move || {
        let mut seen = 0;
        while let Some(app) = weak.upgrade().filter(|a| !a.is_stopping()) {
            if let Err(e) = tick(&app) {
                tracing::warn!("deep queue: {}", e.message);
            }
            app.deep_signal.wait(&mut seen, Duration::from_secs(15));
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hours_include_start_and_accept_overnight() {
        let mut s = DeepSettings::default();
        assert!((0..24).all(|h| s.allows(h)));
        s.start_hour = 22;
        s.end_hour = 2;
        assert_eq!((0..24).filter(|h| s.allows(*h)).collect::<Vec<_>>(), [0, 1, 22, 23]);
        s.start_hour = 5;
        s.end_hour = 7;
        assert_eq!((0..24).filter(|h| s.allows(*h)).collect::<Vec<_>>(), [5, 6]);
    }
}
