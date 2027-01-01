//! Each process owns one pair of model instances. Files for an individual track
//! live only until its response has been read, even if the process is reused.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    os::unix::process::CommandExt,
    process::Child,
};
use utoipa::ToSchema;

#[derive(Clone, Deserialize, Serialize, ToSchema)]
pub(crate) struct Benchmark {
    seconds: f64,
    separation: f64,
    structure: f64,
    threads: usize,
    device: String,
}

#[derive(Deserialize)]
pub(super) struct Progress {
    pub phase: String,
    pub percent: u8,
    pub device: String,
}

pub(super) struct Runner {
    child: Child,
    home: tempfile::TempDir,
    last_used: Instant,
    pub threads: usize,
    pub gpu: bool,
    separator: Separator,
    jobs: u32,
}

impl Drop for Runner {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            use rustix::process::{Pid, Signal, kill_process_group};
            if let Some(pid) = Pid::from_raw(self.child.id() as i32) {
                let _ = kill_process_group(pid, Signal::KILL);
            }
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

impl Runner {
    pub fn spawn(
        app: &App,
        python: &Path,
        threads: usize,
        gpu: bool,
        separator: Separator,
        mode: &str,
    ) -> WorkerResult<Self> {
        let home = tempfile::tempdir_in(&app.config.data_dir)?;
        let root = home.path().canonicalize()?;
        let mut cmd = Command::new(python);
        if external().as_deref() != Some(python) {
            let bin = python.parent().ok_or("invalid interpreter")?;
            cmd.env_clear()
                .env("PATH", std::env::join_paths([bin, Path::new("/usr/bin"), Path::new("/bin")])?)
                .env("HOME", &root)
                .env("TMPDIR", &root)
                .env("RUSTYCAST_DEEP_MANAGED", "1");
        }
        let model_dir =
            if mode == "--install-small" { root.join("small") } else { install::small_dir(app) };
        let child = cmd
            .env("RUSTYCAST_FISSION_DIR", std::path::absolute(model_dir)?)
            .env(
                "RUSTYCAST_SEPARATOR",
                if separator == Separator::Small { "small" } else { "demucs" },
            )
            .args(["-I", "-c", include_str!("../deep.py"), mode])
            .env("RUSTYCAST_DEEP_THREADS", threads.to_string())
            .env("RUSTYCAST_DEEP_DEVICE", if gpu { "auto" } else { "cpu" })
            .current_dir(&root)
            .process_group(0)
            .stdin(if mode == "--serve" { Stdio::piped() } else { Stdio::null() })
            .stdout(fs::File::create(root.join("output"))?)
            .stderr(fs::File::create(root.join("worker.log"))?)
            .spawn()?;
        Ok(Self { child, home, last_used: Instant::now(), threads, gpu, separator, jobs: 0 })
    }

    pub fn install_small(&mut self, app: &App) -> WorkerResult<PathBuf> {
        self.wait(app, None)?;
        Ok(self.home.path().join("small"))
    }

    pub fn reusable(&mut self) -> bool {
        self.jobs < 64
            && self.last_used.elapsed() < Duration::from_secs(60)
            && matches!(self.child.try_wait(), Ok(None))
    }

    fn failure(&self, status: std::process::ExitStatus) -> WorkerResult<Vec<u8>> {
        let mut f = fs::File::open(self.home.path().join("worker.log"))?;
        f.seek(SeekFrom::Start(f.metadata()?.len().saturating_sub(8192)))?;
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes)?;
        let message = String::from_utf8_lossy(&bytes);
        let detail = message
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("check packages and models");
        Err(format!("worker {status}: {}", detail.chars().take(300).collect::<String>()).into())
    }

    fn wait(&mut self, app: &App, job: Option<(i64, &Path)>) -> WorkerResult<Vec<u8>> {
        let start = Instant::now();
        let output = job
            .map_or_else(|| self.home.path().join("output"), |(_, root)| root.join("result.json"));
        let progress_path = job.map_or(self.home.path(), |(_, root)| root).join("progress.json");
        let mut last = Vec::new();
        loop {
            if let Some(exit) = self.child.try_wait()? {
                if !exit.success() || (job.is_some() && !output.is_file()) {
                    return self.failure(exit);
                }
                break;
            }
            if app.config.memory.available().is_some_and(|left| left < 384 << 20) {
                return Err(LowMemory.into());
            }
            if app.is_stopping()
                || start.elapsed()
                    > Duration::from_secs(if self.separator == Separator::Small {
                        7200
                    } else {
                        1800
                    })
            {
                return Err("interrupted or timed out".into());
            }
            if let Ok(data) = fs::read(&progress_path)
                && data != last
                && let Ok(progress) = serde_json::from_slice::<Progress>(&data)
            {
                let mut status = lock(&app.deep);
                if let Some((id, _)) = job {
                    if let Some(active) = status.running.get_mut(&id) {
                        // Estimate only when the worker reports progress. Between
                        // checkpoints the remaining time counts down.
                        active.estimated_total = (progress.percent >= 10).then(|| {
                            (active.started.elapsed().as_secs_f64() * 100.0
                                / f64::from(progress.percent))
                            .ceil() as u64
                        });
                        active.progress = progress;
                    }
                } else {
                    status.progress = progress.percent.min(99);
                }
                last = data;
            }
            if job.is_some() && output.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if fs::metadata(&output)?.len() > 512 * 1024 {
            return Err("excessive worker output".into());
        }
        Ok(fs::read(output)?)
    }

    pub fn analyze(
        &mut self,
        app: &App,
        id: i64,
        file: &Path,
        duration: f32,
        stems: Option<&[u8]>,
    ) -> WorkerResult<Deep> {
        let job = tempfile::tempdir_in(self.home.path())?;
        let root = job.path().canonicalize()?;
        // Use the very same decoder and gapless trimming as the player. An MP3
        // offset of just a few samples makes subtraction of a vocal unusable.
        if stems.is_some() {
            let mut decoder = rustycast_media::Decoder::open(file)?;
            let mut pcm = fs::File::create(root.join("mix.f32"))?;
            let mut block = Vec::new();
            let mut bytes = Vec::new();
            loop {
                if app.is_stopping() || decoder.frames() > 601 * 48000 {
                    return Err("interrupted or excessive audio".into());
                }
                block.clear();
                let more = decoder.read(&mut block)?;
                bytes.clear();
                bytes.extend(block.iter().flat_map(|sample| sample.to_le_bytes()));
                pcm.write_all(&bytes)?;
                if !more {
                    break;
                }
            }
        }
        let request = serde_json::to_string(&(file, &root))?;
        writeln!(self.child.stdin.as_mut().ok_or("missing worker pipe")?, "{request}")?;
        let data = self.wait(app, Some((id, &root)))?;
        self.last_used = Instant::now();
        self.jobs += 1;
        let mut result = validate(serde_json::from_slice(&data)?, duration)?;
        result.separator = self.separator;
        result.stem_digest = if let Some(hash) = stems {
            let path = root.join("tail.pcm");
            let digest = stems::publish(app, id, hash, &path)?;
            Some(digest)
        } else {
            None
        };
        Ok(result)
    }
}

pub(super) enum Task {
    Prepare,
    Test,
}

pub(super) fn execute(
    app: &App,
    python: &Path,
    task: Task,
    threads: usize,
) -> WorkerResult<Vec<u8>> {
    let mode = match task {
        Task::Prepare => "--prepare",
        Task::Test => "--test",
    };
    let settings = lock(&app.deep).settings.clone();
    let separator =
        if matches!(task, Task::Test) { settings.separator() } else { Separator::Demucs };
    Runner::spawn(app, python, threads, settings.gpu(), separator, mode)?.wait(app, None)
}
