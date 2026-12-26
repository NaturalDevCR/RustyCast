//! Uploads in pieces, which can continue after an interruption.

use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::files::{clean_name, clean_path, free_name, is_audio, move_file};
use super::scan::import;
use crate::app::{App, lock, random_token};
use crate::error::{ApiError, ApiResult};

/// Largest file: 4 GiB, the limit of WAV.
const MAX_SIZE: u64 = 4 << 30;
/// Space that is left alone, so that the database can keep working.
const RESERVE: u64 = 500 << 20;
const EXPIRES: Duration = Duration::from_secs(48 * 3600);

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct NewUpload {
    /// Target folder. Empty for the top level.
    #[serde(default)]
    pub folder: String,
    pub name: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UploadState {
    pub id: String,
    /// Bytes received so far. Continue from here.
    pub offset: u64,
    pub size: u64,
    /// Set as soon as the file is complete.
    pub track: Option<i64>,
}

fn folder(app: &App) -> PathBuf {
    app.config.cache_dir().join("uploads")
}

fn files(app: &App, id: &str) -> ApiResult<(PathBuf, PathBuf)> {
    if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::not_found());
    }
    Ok((folder(app).join(format!("{id}.json")), folder(app).join(format!("{id}.part"))))
}

pub fn free_space(path: &std::path::Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(path).ok()?;
    Some(stat.f_bavail * stat.f_frsize)
}

pub fn begin_upload(app: &App, mut upload: NewUpload) -> ApiResult<UploadState> {
    upload.folder = clean_path(&upload.folder)?;
    upload.name = clean_name(&upload.name);
    if !is_audio(&upload.name) {
        return Err(ApiError::new(
            axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "not_audio",
            format!("`{}` is not a supported audio file", upload.name),
        ));
    }
    if upload.size == 0 || upload.size > MAX_SIZE {
        return Err(ApiError::invalid("files can have up to 4 GB"));
    }
    std::fs::create_dir_all(folder(app))?;
    if free_space(&folder(app)).is_some_and(|free| free < upload.size + RESERVE) {
        return Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into());
    }
    let id = random_token();
    let (info, part) = files(app, &id)?;
    std::fs::write(&part, [])?;
    std::fs::write(&info, serde_json::to_vec(&upload).map_err(ApiError::internal)?)?;
    Ok(UploadState { id, offset: 0, size: upload.size, track: None })
}

fn load(app: &App, id: &str) -> ApiResult<(NewUpload, u64)> {
    let (info, part) = files(app, id)?;
    let upload: NewUpload =
        serde_json::from_slice(&std::fs::read(info)?).map_err(ApiError::internal)?;
    Ok((upload, std::fs::metadata(part)?.len()))
}

pub fn upload_state(app: &App, id: &str) -> ApiResult<UploadState> {
    let (upload, offset) = load(app, id)?;
    Ok(UploadState { id: id.into(), offset, size: upload.size, track: None })
}

pub fn continue_upload(app: &App, id: &str, offset: u64, data: &[u8]) -> ApiResult<UploadState> {
    let (upload, received) = load(app, id)?;
    if offset != received {
        return Err(ApiError::conflict(format!("continue at {received}")));
    }
    if received + data.len() as u64 > upload.size {
        return Err(ApiError::invalid("more data than announced"));
    }
    let (info, part) = files(app, id)?;
    let mut file = std::fs::OpenOptions::new().write(true).open(&part)?;
    file.seek(SeekFrom::Start(offset))?;
    if let Err(e) = file.write_all(data) {
        // Leave a state from which the client can continue.
        let _ = file.set_len(offset);
        return Err(e.into());
    }
    let offset = offset + data.len() as u64;
    let mut state = UploadState { id: id.into(), offset, size: upload.size, track: None };
    if offset == upload.size {
        file.sync_all()?;
        drop(file);
        let _files = lock(&app.files);
        let media = &app.config.media_dir;
        let target = free_name(media, &upload.folder, &upload.name);
        move_file(&part, &media.join(&target))?;
        let _ = std::fs::remove_file(info);
        state.track = Some(import(app, &target)?);
        app.analyze.notify();
        app.library_changed();
    }
    Ok(state)
}

pub fn cancel_upload(app: &App, id: &str) -> ApiResult<()> {
    let (info, part) = files(app, id)?;
    std::fs::remove_file(info)?;
    Ok(std::fs::remove_file(part)?)
}

/// Removes uploads that nobody continued.
pub fn expire_uploads(app: &App) {
    let Ok(entries) = std::fs::read_dir(folder(app)) else { return };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > EXPIRES));
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
