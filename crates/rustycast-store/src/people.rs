use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::{Json, Result, found, unique};
use crate::{Store, StoreError, now};

/// Each role includes the ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Sees everything about the assigned stations, changes nothing.
    Viewer,
    /// Skips, pauses, changes the volume and handles requests.
    Operator,
    /// Library, playlists, schedule and sound.
    Manager,
    /// Users, access rules, webhooks and settings.
    Admin,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub role: Role,
    /// `null` means all stations.
    pub stations: Option<Vec<i64>>,
    pub created_at: i64,
    pub last_login: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ApiKey {
    pub id: i64,
    pub name: String,
    /// The first characters, to recognize it.
    pub hint: String,
    pub role: Role,
    /// `null` means all stations.
    pub stations: Option<Vec<i64>>,
    pub created_at: i64,
    pub last_used: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AuditEntry {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub ip: String,
    pub action: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEvent {
    TrackChanged,
    StationState,
    RequestReceived,
    /// Somebody asks for a song that the station does not have.
    WishReceived,
    Alert,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Webhook {
    pub id: i64,
    pub name: String,
    pub url: String,
    /// Key of the HMAC-SHA256 signature.
    pub secret: String,
    pub events: Vec<WebhookEvent>,
    pub enabled: bool,
    pub last_at: Option<i64>,
    /// Result of the last delivery.
    pub last_status: Option<String>,
}

fn user(r: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get("id")?,
        name: r.get("name")?,
        role: r.get::<_, Json<_>>("role")?.0,
        stations: r.get::<_, Json<_>>("stations")?.0,
        created_at: r.get("created_at")?,
        last_login: r.get("last_login")?,
    })
}

fn api_key(r: &Row) -> rusqlite::Result<ApiKey> {
    Ok(ApiKey {
        id: r.get("id")?,
        name: r.get("name")?,
        hint: r.get("hint")?,
        role: r.get::<_, Json<_>>("role")?.0,
        stations: r.get::<_, Json<_>>("stations")?.0,
        created_at: r.get("created_at")?,
        last_used: r.get("last_used")?,
    })
}

fn webhook(r: &Row) -> rusqlite::Result<Webhook> {
    Ok(Webhook {
        id: r.get("id")?,
        name: r.get("name")?,
        url: r.get("url")?,
        secret: r.get("secret")?,
        events: r.get::<_, Json<_>>("events")?.0,
        enabled: r.get("enabled")?,
        last_at: r.get("last_at")?,
        last_status: r.get("last_status")?,
    })
}

impl Store {
    pub fn users(&self) -> Result<Vec<User>> {
        self.read(|c| {
            let mut s = c.prepare_cached("SELECT * FROM user ORDER BY name")?;
            Ok(s.query_map([], user)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn has_users(&self) -> Result<bool> {
        self.read(|c| Ok(c.query_row("SELECT EXISTS (SELECT 1 FROM user)", [], |r| r.get(0))?))
    }

    pub fn create_user(
        &self,
        name: &str,
        password: &str,
        role: Role,
        stations: &Option<Vec<i64>>,
    ) -> Result<User> {
        self.write(|t| {
            t.query_row(
                "INSERT INTO user (name, password, role, stations, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 RETURNING *",
                params![name, password, Json(role), Json(stations), now()],
                user,
            )
            .map_err(unique("this name"))
        })
    }

    /// Creates the first user. Fails when there already is one.
    pub fn create_first_user(&self, name: &str, password: &str) -> Result<User> {
        self.write(|t| {
            t.query_row(
                "INSERT INTO user (name, password, role, stations, created_at)
                 SELECT ?1, ?2, ?3, 'null', ?4 WHERE NOT EXISTS (SELECT 1 FROM user) RETURNING *",
                params![name, password, Json(Role::Admin), now()],
                user,
            )
            .optional()?
            .ok_or(StoreError::Taken("the first account"))
        })
    }

    pub fn update_user(
        &self,
        id: i64,
        name: &str,
        role: Role,
        stations: &Option<Vec<i64>>,
    ) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE user SET name = ?2, role = ?3, stations = ?4 WHERE id = ?1",
                params![id, name, Json(role), Json(stations)],
            )
            .map_err(unique("this name"))
            .and_then(found)?;
            keep_an_admin(t)
        })
    }

    pub fn delete_user(&self, id: i64) -> Result<()> {
        self.write(|t| {
            found(t.execute("DELETE FROM user WHERE id = ?1", [id])?)?;
            keep_an_admin(t)
        })
    }

    /// Changes the password and ends all sessions of the user.
    pub fn set_password(&self, id: i64, password: &str) -> Result<()> {
        self.write(|t| {
            found(
                t.execute("UPDATE user SET password = ?2 WHERE id = ?1", params![id, password])?,
            )?;
            t.execute("DELETE FROM session WHERE user = ?1", [id])?;
            Ok(())
        })
    }

    /// The user and the password hash.
    pub fn credentials(&self, name: &str) -> Result<Option<(User, String)>> {
        self.read(|c| {
            Ok(c.query_row("SELECT * FROM user WHERE name = ?1", [name], |r| {
                Ok((user(r)?, r.get("password")?))
            })
            .optional()?)
        })
    }

    pub fn create_session(&self, token_hash: &[u8], user: i64, expires_at: i64) -> Result<()> {
        self.write(|t| {
            t.execute(
                "INSERT INTO session VALUES (?1, ?2, ?3, ?4)",
                params![token_hash, user, now(), expires_at],
            )?;
            t.execute("UPDATE user SET last_login = ?2 WHERE id = ?1", [user, now()])?;
            Ok(())
        })
    }

    pub fn session(&self, token_hash: &[u8]) -> Result<Option<User>> {
        self.read(|c| {
            Ok(c.prepare_cached(
                "SELECT u.* FROM session s JOIN user u ON u.id = s.user WHERE s.token = ?1 AND s.expires_at > ?2",
            )?
            .query_row(params![token_hash, now()], user)
            .optional()?)
        })
    }

    pub fn end_session(&self, token_hash: &[u8]) -> Result<()> {
        self.write(|t| {
            t.execute("DELETE FROM session WHERE token = ?1", [token_hash])?;
            Ok(())
        })
    }

    pub fn api_keys(&self) -> Result<Vec<ApiKey>> {
        self.read(|c| {
            let mut s = c.prepare_cached("SELECT * FROM api_key ORDER BY name, id")?;
            Ok(s.query_map([], api_key)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn create_api_key(
        &self,
        name: &str,
        token_hash: &[u8],
        hint: &str,
        role: Role,
        stations: &Option<Vec<i64>>,
    ) -> Result<ApiKey> {
        self.write(|t| {
            Ok(t.query_row(
                "INSERT INTO api_key (name, token, hint, role, stations, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING *",
                params![name, token_hash, hint, Json(role), Json(stations), now()],
                api_key,
            )?)
        })
    }

    pub fn api_key(&self, token_hash: &[u8]) -> Result<Option<ApiKey>> {
        let key = self.read(|c| {
            let mut s = c.prepare_cached("SELECT * FROM api_key WHERE token = ?1")?;
            Ok(s.query_row([token_hash], api_key).optional()?)
        })?;
        if let Some(key) = &key
            && key.last_used.is_none_or(|t| t < now() - 60)
        {
            self.write(|t| {
                t.execute("UPDATE api_key SET last_used = ?2 WHERE id = ?1", [key.id, now()])?;
                Ok(())
            })?;
        }
        Ok(key)
    }

    pub fn delete_api_key(&self, id: i64) -> Result<()> {
        self.write(|t| found(t.execute("DELETE FROM api_key WHERE id = ?1", [id])?))
    }

    pub fn audit(&self, actor: &str, ip: &str, action: &str, detail: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "INSERT INTO audit (at, actor, ip, action, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![now(), actor, ip, action, detail],
            )?;
            Ok(())
        })
    }

    pub fn audit_log(&self, before: Option<i64>, limit: u32) -> Result<Vec<AuditEntry>> {
        self.read(|c| {
            let mut s =
                c.prepare_cached("SELECT * FROM audit WHERE id < ?1 ORDER BY id DESC LIMIT ?2")?;
            let rows = s.query_map(params![before.unwrap_or(i64::MAX), limit], |r| {
                Ok(AuditEntry {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    actor: r.get(2)?,
                    ip: r.get(3)?,
                    action: r.get(4)?,
                    detail: r.get(5)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn webhooks(&self) -> Result<Vec<Webhook>> {
        self.read(|c| {
            let mut s = c.prepare_cached("SELECT * FROM webhook ORDER BY name, id")?;
            Ok(s.query_map([], webhook)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn create_webhook(
        &self,
        name: &str,
        url: &str,
        secret: &str,
        events: &[WebhookEvent],
    ) -> Result<Webhook> {
        self.write(|t| {
            Ok(t.query_row(
                "INSERT INTO webhook (name, url, secret, events) VALUES (?1, ?2, ?3, ?4) RETURNING *",
                params![name, url, secret, Json(events)],
                webhook,
            )?)
        })
    }

    pub fn update_webhook(
        &self,
        id: i64,
        name: &str,
        url: &str,
        events: &[WebhookEvent],
        enabled: bool,
    ) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE webhook SET name = ?2, url = ?3, events = ?4, enabled = ?5 WHERE id = ?1",
                params![id, name, url, Json(events), enabled],
            )?)
        })
    }

    pub fn delete_webhook(&self, id: i64) -> Result<()> {
        self.write(|t| found(t.execute("DELETE FROM webhook WHERE id = ?1", [id])?))
    }

    pub fn set_webhook_result(&self, id: i64, status: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE webhook SET last_at = ?2, last_status = ?3 WHERE id = ?1",
                params![id, now(), status],
            )?;
            Ok(())
        })
    }
}

/// Undoes a change that would leave nobody in charge.
fn keep_an_admin(t: &rusqlite::Transaction) -> Result<()> {
    let admins: i64 =
        t.query_row("SELECT count(*) FROM user WHERE role = ?1", [Json(Role::Admin)], |r| {
            r.get(0)
        })?;
    if admins == 0 { Err(StoreError::LastAdmin) } else { Ok(()) }
}
