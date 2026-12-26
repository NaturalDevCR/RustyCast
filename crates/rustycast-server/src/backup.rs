//! Copies of the database. Together with the music files, they are all that has to be saved.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use jiff::{Timestamp, tz::TimeZone};
use rustycast_store::Store;
use serde::Serialize;
use utoipa::ToSchema;

use crate::config::Config;
use crate::error::{ApiError, ApiResult};

const PREFIX: &str = "rustycast-";
const SUFFIX: &str = ".db";

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct BackupInfo {
    pub name: String,
    pub size: u64,
    pub created_at: i64,
}

/// Checks a name given by a user.
pub fn path(config: &Config, name: &str) -> ApiResult<PathBuf> {
    let middle = name.strip_prefix(PREFIX).and_then(|n| n.strip_suffix(SUFFIX));
    let valid =
        middle.is_some_and(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit() || b == b'-'));
    let path = config.backup_dir().join(name);
    if valid && path.is_file() { Ok(path) } else { Err(ApiError::not_found()) }
}

fn describe(path: &Path) -> Option<BackupInfo> {
    let name = path.file_name()?.to_str()?.to_owned();
    let meta = path.metadata().ok()?;
    let created = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    (name.starts_with(PREFIX) && name.ends_with(SUFFIX)).then_some(BackupInfo {
        name,
        size: meta.len(),
        created_at: created.as_secs() as i64,
    })
}

/// Newest first.
pub fn list(config: &Config) -> ApiResult<Vec<BackupInfo>> {
    let entries = std::fs::read_dir(config.backup_dir())?;
    let mut all: Vec<_> = entries.flatten().filter_map(|e| describe(&e.path())).collect();
    all.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(all)
}

pub fn create(store: &Store, config: &Config) -> ApiResult<BackupInfo> {
    let dir = config.backup_dir();
    std::fs::create_dir_all(&dir)?;
    let time = TimeZone::system().to_datetime(Timestamp::now()).strftime("%Y%m%d-%H%M%S");
    let target = dir.join(format!("{PREFIX}{time}{SUFFIX}"));
    // Under another name until it is complete and verified.
    let part = dir.join("unfinished.tmp");
    let _ = std::fs::remove_file(&part);
    let made = store.backup(&part).and_then(|()| Store::check(&part));
    if let Err(e) = made {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    std::fs::rename(&part, &target)?;
    describe(&target).ok_or_else(|| ApiError::internal("the backup has disappeared"))
}

/// Deletes all but the newest copies.
pub fn rotate(config: &Config, keep: usize) -> ApiResult<()> {
    for old in list(config)?.into_iter().skip(keep) {
        std::fs::remove_file(config.backup_dir().join(old.name))?;
    }
    Ok(())
}

/// Replaces the database while the server is off. The current one is kept beside it.
pub fn restore(config: &Config, from: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    Store::check(from)?;
    let database = config.database();
    let time = TimeZone::system().to_datetime(Timestamp::now()).strftime("%Y%m%d-%H%M%S");
    let before = config.data_dir.join(format!("before-restore-{time}.db"));
    if database.exists() {
        // Goes through SQLite, so that changes in the write-ahead log are included.
        Store::open(database.clone())?.backup(&before)?;
    }
    let new = config.data_dir.join("restore.tmp");
    std::fs::copy(from, &new)?;
    for side in ["-wal", "-shm"] {
        let mut name = database.clone().into_os_string();
        name.push(side);
        let _ = std::fs::remove_file(name);
    }
    std::fs::rename(&new, &database)?;
    Ok(before)
}
