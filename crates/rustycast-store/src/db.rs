use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Serialize, de::DeserializeOwned};

const SCHEMA: &str = include_str!("schema.sql");
/// Later versions append their changes here.
const MIGRATIONS: &[&str] = &[
    SCHEMA,
    include_str!("v2.sql"),
    include_str!("v3.sql"),
    include_str!("v4.sql"),
    include_str!("v5.sql"),
    include_str!("v6.sql"),
    include_str!("v7.sql"),
    include_str!("v8.sql"),
    include_str!("v9.sql"),
    include_str!("v10.sql"),
    include_str!("v11.sql"),
    include_str!("v12.sql"),
    include_str!("v13.sql"),
    include_str!("v14.sql"),
    include_str!("v15.sql"),
    include_str!("v16.sql"),
    include_str!("v17.sql"),
    include_str!("v18.sql"),
];
const READERS: usize = 4;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("stored data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("not found")]
    NotFound,
    #[error("{0} is already in use")]
    Taken(&'static str),
    #[error("at least one administrator is needed")]
    LastAdmin,
    #[error("the database was made by a newer version of RustyCast")]
    TooNew,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub(crate) type Result<T> = std::result::Result<T, StoreError>;

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

/// A column that holds JSON.
pub(crate) struct Json<T>(pub T);

impl<T: Serialize> ToSql for Json<T> {
    fn to_sql(&self, target: Assign) -> rusqlite::Result<()> {
        let text = serde_json::to_string(&self.0)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        text.to_sql(target)
    }
}

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Json)
            .map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

pub struct Store {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
}

fn lock(mutex: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    // An abandoned transaction was rolled back while unwinding, so the connection is fine.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Store {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let mut writer = Connection::open(&path)?;
        writer.busy_timeout(Duration::from_secs(10))?;
        writer.pragma_update(None, "journal_mode", "WAL")?;
        // With WAL, a power failure can lose the last moments but never damage the file.
        writer.pragma_update(None, "synchronous", "NORMAL")?;
        writer.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut writer)?;
        crate::rules::register(&writer)?;
        crate::moods::register(&writer)?;
        crate::deep::register(&writer)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let readers = (0..READERS)
            .map(|_| {
                let reader = Connection::open_with_flags(&path, flags)?;
                reader.busy_timeout(Duration::from_secs(10))?;
                crate::rules::register(&reader)?;
                crate::moods::register(&reader)?;
                crate::deep::register(&reader)?;
                Ok(Mutex::new(reader))
            })
            .collect::<Result<_>>()?;
        Ok(Self { path, writer: Mutex::new(writer), readers })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let free = self.readers.iter().find_map(|r| r.try_lock().ok());
        f(&free.unwrap_or_else(|| lock(&self.readers[0])))
    }

    pub(crate) fn write<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut writer = lock(&self.writer);
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = f(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    /// Writes a consistent copy while everything keeps running.
    pub fn backup(&self, to: &Path) -> Result<()> {
        let mut target = Connection::open(to)?;
        let source = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
        backup.run_to_completion(1000, Duration::from_millis(5), None)?;
        drop(backup);
        // A single file, without a write-ahead log beside it.
        target.pragma_update(None, "journal_mode", "DELETE")?;
        Ok(())
    }

    /// Verifies that a file is an intact RustyCast database of a supported version.
    pub fn check(path: &Path) -> Result<()> {
        let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version = version(&c)?;
        if version > MIGRATIONS.len() {
            return Err(StoreError::TooNew);
        }
        let state: String = c.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
        if state != "ok" || version == 0 {
            return Err(StoreError::Io(std::io::Error::other(
                "the file is damaged or not a RustyCast database",
            )));
        }
        Ok(())
    }

    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.read(|c| {
            let value = c
                .query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
            Ok(value.map(|v| serde_json::from_str(&v)).transpose()?)
        })
    }

    pub fn set_setting(&self, key: &str, value: &impl Serialize) -> Result<()> {
        let value = serde_json::to_string(value)?;
        self.write(|t| {
            t.execute("INSERT OR REPLACE INTO setting VALUES (?1, ?2)", [key, &value])?;
            Ok(())
        })
    }
}

fn version(connection: &Connection) -> Result<usize> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
    Ok(version.max(0) as usize)
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let version = version(connection)?;
    if version > MIGRATIONS.len() {
        return Err(StoreError::TooNew);
    }
    if version < 13 {
        let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8;
        connection.create_scalar_function("guest_device", 1, flags, |x| {
            Ok(crate::guest_device(x.get_raw(0).as_str()?))
        })?;
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let transaction = connection.transaction()?;
        transaction.execute_batch(sql)?;
        transaction.pragma_update(None, "user_version", i as i64 + 1)?;
        transaction.commit()?;
    }
    Ok(())
}

/// Turns a violated UNIQUE constraint into a message for people.
pub(crate) fn unique(what: &'static str) -> impl Fn(rusqlite::Error) -> StoreError {
    move |e| match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => StoreError::Taken(what),
        _ => e.into(),
    }
}

pub(crate) fn found(changed: usize) -> Result<()> {
    if changed > 0 { Ok(()) } else { Err(StoreError::NotFound) }
}
