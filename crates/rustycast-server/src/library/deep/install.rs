//! Build in the inactive slot. A single file rename publishes a tested runtime.
use super::*;
use flate2::read::GzDecoder;
use rustycast_downloads::release;
use serde::Deserialize;
use std::{io::Write, path::Component};
use utoipa::ToSchema;

const TAG: &str = "deep-v2";
const RELEASE: &str = "NaturalDevCR/RustyCast/releases/tags/deep-v2";

#[derive(Clone, Copy, Debug, Deserialize, ToSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Install,
    InstallSmall,
    Repair,
    Update,
    Test,
    Uninstall,
    Clear,
    ClearStems,
}
impl Action {
    pub(crate) fn audit(self) -> &'static str {
        match self {
            Self::InstallSmall => "module.deep.install_small",
            Self::Install => "module.deep.install",
            Self::Repair => "module.deep.repair",
            Self::Update => "module.deep.update",
            Self::Uninstall => "module.deep.uninstall",
            Self::ClearStems => "module.deep.clear_stems",
            Self::Clear => "module.deep.clear",
            Self::Test => "module.deep.test",
        }
    }
}
pub(super) fn supported() -> bool {
    cfg!(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))
}
fn root(app: &App) -> PathBuf {
    app.config.modules_dir().join("deep")
}
pub(super) fn small_dir(app: &App) -> PathBuf {
    root(app).join("small-v1")
}
pub(super) fn small_ready(app: &App) -> bool {
    small_dir(app).join("verified").is_file()
}
fn active(app: &App) -> Option<PathBuf> {
    let dir = root(app);
    match fs::read_to_string(dir.join("active")).ok()?.as_str() {
        "a" => Some(dir.join("a")),
        "b" => Some(dir.join("b")),
        _ => None,
    }
}
pub(super) fn version(app: &App) -> Option<String> {
    fs::read_to_string(active(app)?.join("version.txt")).ok()
}
pub(super) fn interpreter(app: &App) -> Option<PathBuf> {
    let slot = active(app)?;
    let python = slot.join("bin/python");
    if !["bin/python", "bin/ffmpeg", "bin/ffprobe", "version.txt"]
        .iter()
        .all(|path| slot.join(path).is_file())
    {
        return None;
    }
    python.canonicalize().ok()
}

pub(crate) fn launch(app: &Arc<App>, action: Action) -> ApiResult<()> {
    let mut state = lock(&app.deep);
    if action == Action::Clear {
        app.store.clear_deep_waiting(&state.ids())?;
        state.log("Queue cleared".into());
        drop(state);
        app.library_changed();
        return Ok(());
    }
    if !state.running.is_empty() || state.stage.is_some() {
        return Err(ApiError::conflict("deep analysis is already running"));
    }
    if matches!(action, Action::Test | Action::InstallSmall) {
        if python(app).is_none() {
            return Err(ApiError::conflict("deep analysis is not configured"));
        }
    } else if action != Action::ClearStems && external().is_some() {
        return Err(ApiError::conflict(
            "the external Python environment is managed outside RustyCast",
        ));
    } else if !matches!(action, Action::Uninstall | Action::ClearStems) && !supported() {
        return Err(ApiError::conflict("unsupported deep analysis platform"));
    }
    if action == Action::InstallSmall && small_ready(app) {
        return Err(ApiError::conflict("Stem Fission Small is already installed"));
    }
    let separator =
        if action == Action::InstallSmall { Separator::Small } else { state.settings.separator() };
    if !matches!(action, Action::Uninstall | Action::ClearStems)
        && (queue::resource_limit(app, separator).is_some()
            || (action != Action::Test
                && super::super::free_space(&app.config.data_dir).is_some_and(|n| n < 6 << 30)))
    {
        return Err(ApiError::conflict("not enough memory or disk for deep analysis"));
    }
    state.idle.clear();
    state.benchmark = None;
    let worker = app.clone();
    let threads = state.settings.threads();
    std::thread::Builder::new()
        .name("rc-deep-setup".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            let _ = rustix::process::nice(15);
            let result = perform(&worker, action, threads);
            let mut state = lock(&worker.deep);
            state.stage = None;
            match result {
                Ok(()) => {
                    state.progress = 100;
                    state.log(format!("{action:?}: OK"));
                }
                Err(e) => {
                    tracing::warn!("deep module: {e}");
                    state.log(format!("{action:?}: {e}"));
                    state.problem = Some(e.to_string());
                }
            }
            drop(state);
            worker.deep_signal.notify();
            worker.library_changed();
        })
        .map_err(ApiError::internal)?;
    state.stage = Some("checking");
    state.progress = 0;
    state.problem = None;
    state.log(format!("{action:?}"));
    Ok(())
}

fn stage(app: &App, name: &'static str) {
    let mut state = lock(&app.deep);
    state.stage = Some(name);
    state.progress = 0;
    state.log(name.into());
}

fn test(app: &App, python: &Path, threads: usize) -> WorkerResult<()> {
    stage(app, "testing");
    #[derive(Deserialize)]
    struct Probe {
        benchmark: Option<Benchmark>,
    }
    let data = execute(app, python, Task::Test, threads)?;
    let _: Deep = serde_json::from_slice(&data)?;
    lock(&app.deep).benchmark = serde_json::from_slice::<Probe>(&data)?.benchmark;
    Ok(())
}

fn perform(app: &App, action: Action, threads: usize) -> WorkerResult<()> {
    let dir = root(app);
    if action == Action::ClearStems {
        let cache = stems::directory(app);
        app.store.clear_stem_cache()?;
        if cache.try_exists()? {
            fs::remove_dir_all(cache)?;
        }
        return Ok(());
    }
    if action == Action::InstallSmall {
        let python = python(app).ok_or("missing interpreter")?;
        fs::create_dir_all(&dir)?;
        stage(app, "models");
        let mut runner =
            Runner::spawn(app, &python, threads, false, Separator::Small, "--install-small")?;
        let ready = runner.install_small(app)?;
        fs::write(ready.join("verified"), b"v1")?;
        fs::rename(ready, small_dir(app))?;
        return Ok(());
    }
    if action == Action::Uninstall {
        stage(app, "uninstalling");
        if dir.try_exists()? {
            fs::remove_dir_all(dir)?;
        }
        app.store.remove_deep(None)?;
        let mut state = lock(&app.deep);
        state.settings.reset_separator();
        app.store.set_setting("deep", &state.settings)?;
        return Ok(());
    }
    if action == Action::Test {
        return test(app, &python(app).ok_or("missing interpreter")?, threads);
    }
    let release = release::latest(&app.config.releases, RELEASE)?;
    if release.version != TAG {
        return Err("unexpected runtime release".into());
    }
    let name = format!("rustycast-deep-linux-{}.tar.gz", std::env::consts::ARCH);
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == name && a.size > 0)
        .ok_or("missing runtime or SHA-256 digest")?;
    let version_id = format!("{TAG}-{}", &asset.sha256[..12]);
    if action == Action::Update
        && version(app).as_deref() == Some(&version_id)
        && interpreter(app).is_some()
    {
        lock(&app.deep).log("Already up to date".into());
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    let previous = active(app);
    let slot = if previous == Some(dir.join("a")) { "b" } else { "a" };
    let next = dir.join(slot);
    if next.try_exists()? {
        fs::remove_dir_all(&next)?;
    }
    fs::create_dir(&next)?;
    let guard = tempfile::TempDir::new_in(&dir)?;
    let archive = guard.path().join("runtime.tar.gz");
    stage(app, "downloading");
    release::fetch_runtime(asset, &archive, &|| app.is_stopping(), &mut |n, total| {
        lock(&app.deep).progress = (n * 100 / total.max(1)).min(100) as u8;
    })?;
    stage(app, "extracting");
    let result = (|| -> WorkerResult<()> {
        extract(&archive, &next, || app.is_stopping())?;
        fs::remove_file(&archive)?;
        let python = next.join("bin/python").canonicalize()?;
        if !next.join("bin/ffmpeg").is_file() || !next.join("bin/ffprobe").is_file() {
            return Err("missing FFmpeg".into());
        }
        stage(app, "models");
        execute(app, &python, Task::Prepare, threads)?;
        test(app, &python, threads)?;
        fs::write(next.join("version.txt"), version_id)?;
        let mut marker = tempfile::NamedTempFile::new_in(&dir)?;
        marker.write_all(slot.as_bytes())?;
        marker.as_file().sync_all()?;
        marker.persist(dir.join("active"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(next);
    } else if let Some(old) = previous {
        let _ = fs::remove_dir_all(old);
    }
    result
}

fn extract(archive: &Path, to: &Path, stop: impl Fn() -> bool) -> WorkerResult<()> {
    let mut tar = tar::Archive::new(GzDecoder::new(fs::File::open(archive)?));
    let mut remaining = 4u64 << 30;
    for (i, entry) in tar.entries()?.enumerate() {
        if stop() {
            return Err("interrupted".into());
        }
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if i >= 200_000
            || !(kind.is_file() || kind.is_dir())
            || !entry
                .path()?
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err("unsafe runtime archive".into());
        }
        remaining =
            remaining.checked_sub(entry.size()).ok_or("runtime exceeds extraction limit")?;
        if !entry.unpack_in(to)? {
            return Err("invalid runtime path".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use sha2::{Digest, Sha256};
    use std::{io::Read, net::TcpListener};

    fn runtime(script: &str) -> Vec<u8> {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (name, content) in
            [("bin/python", script), ("bin/ffmpeg", "stub"), ("bin/ffprobe", "stub")]
        {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o755);
            header.set_size(content.len() as u64);
            header.set_cksum();
            tar.append_data(&mut header, name, content.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn broken_update_never_displaces_working_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::config::Config::load(dir.path(), |_| None).unwrap();
        config.memory = rustycast_downloads::fake::set_memory(dir.path(), 8192);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        config.releases = url.clone();
        let app = App::new(config).unwrap();
        let server = std::thread::spawn(move || {
            for script in [
                r#"#!/bin/sh
test "$4" = --prepare && exit 0
test "$4" = --test || exit 1
echo '{"sections":[],"bars":[],"vocals":[]}'
"#,
                "#!/bin/sh\nexit 1\n",
            ] {
                let blob = runtime(script);
                let name = format!("rustycast-deep-linux-{}.tar.gz", std::env::consts::ARCH);
                let meta = serde_json::json!({
                    "tag_name":TAG,"published_at":"2026-12-01T00:00:00Z",
                    "assets":[{"name":name,"browser_download_url":format!("{url}/file"),"size":blob.len(),
                    "digest":format!("sha256:{}",crate::app::hex(&Sha256::digest(&blob)))}]
                });
                for data in [meta.to_string().into_bytes(), blob] {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = [0u8; 4096];
                    let _ = stream.read(&mut request).unwrap();
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    )
                    .unwrap();
                    stream.write_all(&data).unwrap();
                }
            }
        });
        perform(&app, Action::Install, 1).unwrap();
        let installed = interpreter(&app).unwrap();
        assert!(perform(&app, Action::Update, 1).is_err());
        assert_eq!(interpreter(&app), Some(installed));
        perform(&app, Action::Test, 1).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn extraction_rejects_links() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bad.tar.gz");
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o755);
        h.set_size(0);
        h.set_entry_type(tar::EntryType::Symlink);
        tar.append_link(&mut h, "bin/python", "../../outside").unwrap();
        fs::write(&file, tar.into_inner().unwrap().finish().unwrap()).unwrap();
        assert!(extract(&file, dir.path(), || false).is_err());
        assert!(!dir.path().join("bin/python").is_symlink());
    }
}
