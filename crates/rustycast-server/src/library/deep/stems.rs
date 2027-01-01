//! Disposable mix assets, separate from both library recordings and backups.
use super::*;
use rustycast_engine::Outro;
use sha2::{Digest, Sha256};

pub(super) fn directory(app: &App) -> PathBuf {
    app.config.modules_dir().join("stems-v1")
}

fn path(app: &App, id: i64) -> PathBuf {
    directory(app).join(format!("{id}.pcm"))
}

pub(super) fn present(app: &App, id: i64) -> bool {
    fs::metadata(path(app, id)).is_ok_and(|m| m.len() == Outro::BYTES as u64)
        && app.store.stem_identity(id).is_ok_and(|entry| entry.is_some())
}

fn digest(hash: &[u8], data: &[u8]) -> String {
    crate::app::hex(&Sha256::new().chain_update(hash).chain_update(data).finalize())
}

pub(super) fn publish(app: &App, id: i64, hash: &[u8], file: &Path) -> WorkerResult<String> {
    if fs::metadata(file)?.len() != Outro::BYTES as u64 {
        return Err("invalid stem file".into());
    }
    let data = fs::read(file)?;
    let key = digest(hash, &data);
    Outro::from_pcm(data).ok_or("invalid stem offset")?;
    let dest = path(app, id);
    fs::create_dir_all(dest.parent().ok_or("invalid stem directory")?)?;
    fs::rename(file, dest)?;
    Ok(key)
}

fn enabled(app: &App) -> bool {
    let state = lock(&app.deep);
    state.settings.enabled() && state.settings.stems()
}

/// Polling the queue should never load megabytes of PCM or hash audio files.
pub(crate) fn forecast_outro(app: &App, id: i64) -> Option<Arc<Outro>> {
    use std::io::Read;
    if !enabled(app) || !present(app, id) {
        return None;
    }
    let mut header = [0; 8];
    fs::File::open(path(app, id)).ok()?.read_exact(&mut header).ok()?;
    Outro::forecast(header).map(Arc::new)
}

/// Called by the track loader, never by the audio thread. Missing, outdated
/// and damaged files simply leave the existing transition in place.
pub(crate) fn outro(app: &App, id: i64, file: &Path) -> Option<Arc<Outro>> {
    if !enabled(app) {
        return None;
    }
    let (hash, expected) = app.store.stem_identity(id).ok()??;
    read_verified(&path(app, id), file, &hash, &expected)
}

fn read_verified(src: &Path, file: &Path, hash: &[u8], expected: &str) -> Option<Arc<Outro>> {
    if fs::metadata(src).ok()?.len() != Outro::BYTES as u64 {
        return None;
    }
    let data = fs::read(src).ok()?;
    if digest(hash, &data) != expected
        || rustycast_media::content_hash(file).ok()?.as_slice() != hash
    {
        return None;
    }
    Outro::from_pcm(data).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_damaged_or_stale_outro_is_never_mixed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("recording");
        let src = dir.path().join("cache");
        fs::write(&file, b"original").unwrap();
        let hash = rustycast_media::content_hash(&file).unwrap();
        let mut data = vec![0; Outro::BYTES];
        let expected = digest(&hash, &data);
        let load = || read_verified(&src, &file, &hash, &expected);
        assert!(load().is_none());
        fs::write(&src, &data).unwrap();
        assert!(load().is_some());
        fs::write(&file, b"replacement").unwrap();
        assert!(load().is_none());
        fs::write(&file, b"original").unwrap();
        data[100] = 1;
        fs::write(&src, &data).unwrap();
        assert!(load().is_none());
    }
}
