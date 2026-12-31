//! A single consumer. The database owns the queue, including the in-flight entry.
use super::*;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeepSettings {
    enabled: bool,
    automatic: bool,
    threads: usize,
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
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct DeepStatus {
    supported: bool,
    installed: bool,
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
    queued: usize,
    paused: Option<String>,
    settings: DeepSettings,
}

pub(crate) fn status(app: &App) -> ApiResult<DeepStatus> {
    let state = lock(&app.deep);
    let version = install::version(app);
    let external = external().is_some();
    Ok(DeepStatus {
        supported: install::supported(),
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
        running: state.running,
        current: app.store.deep_track(state.running, None)?,
        queued: app.store.deep_pending(state.running)?,
        paused: state.pause(app).map(String::from),
        settings: DeepSettings { threads: state.settings.threads(), ..state.settings.clone() },
    })
}

pub(crate) fn configure(app: &App, mut settings: DeepSettings) -> ApiResult<()> {
    if settings.threads() != settings.threads || settings.start_hour > 23 || settings.end_hour > 23
    {
        return Err(ApiError::invalid("invalid thread count or schedule"));
    }
    let mut state = lock(&app.deep);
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
        app.store.save_deep_settings(&settings, state.running)?;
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
    let added = app.store.queue_deep(tracks, folder, state.running)?;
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
        match app.store.queue_deep(Some(&[id]), None, state.running) {
            Err(e) => tracing::warn!("queuing deep analysis: {e}"),
            Ok(n) if n > 0 => app.deep_signal.notify(),
            _ => {}
        }
    }
}

impl Status {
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
            resource_limit(app)
        }
    }
}

pub(super) fn resource_limit(app: &App) -> Option<&'static str> {
    if app.config.memory.available().is_some_and(|n| n < 3 << 30) {
        Some("memory")
    } else if super::super::free_space(&app.config.data_dir).is_some_and(|n| n < 1 << 30) {
        Some("disk")
    } else {
        None
    }
}

fn tick(app: &Arc<App>) -> ApiResult<()> {
    let mut state = lock(&app.deep);
    if state.running.is_some() || state.pause(app).is_some() {
        return Ok(());
    }
    let Some((id, eligible)) = app.store.next_deep()? else { return Ok(()) };
    if eligible {
        match start_locked(app, &mut state, id, true, true) {
            Ok(()) => return Ok(()),
            Err(_) if resource_limit(app).is_some() => return Ok(()),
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
