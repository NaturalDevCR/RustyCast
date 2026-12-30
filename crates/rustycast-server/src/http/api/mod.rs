//! The API for the panel and for other programs.

mod admin;
mod deep;
mod downloads;
mod files;
mod library;
mod listeners;
mod migration;
mod modules;
mod moods;
mod page;
mod program;
mod rules;
mod splits;
mod stations;

use std::sync::Arc;

use rustycast_scheduler::Window;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth;
use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::live::Live;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(auth::status))
        .routes(routes!(auth::setup))
        .routes(routes!(auth::login))
        .routes(routes!(auth::logout))
        .routes(routes!(auth::change_password))
        .merge(stations::routes())
        .merge(program::routes())
        .merge(rules::routes())
        .merge(page::routes())
        .merge(library::routes())
        .merge(listeners::routes())
        .merge(moods::routes())
        .merge(files::routes())
        .merge(admin::routes())
        .merge(migration::routes())
        .merge(modules::routes())
        .merge(deep::routes())
        .merge(downloads::routes())
        .merge(splits::routes())
}

fn live(app: &App, id: i64) -> ApiResult<Arc<Live>> {
    app.live(id).ok_or_else(ApiError::not_found)
}

fn check_windows(windows: &[Window]) -> ApiResult<()> {
    if windows.len() > 100 {
        return Err(ApiError::invalid("too many time windows"));
    }
    windows.iter().try_for_each(|w| w.validate()).map_err(ApiError::invalid)
}

fn check_color(color: &str) -> ApiResult<()> {
    let hex = color
        .strip_prefix('#')
        .is_some_and(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()));
    if color.is_empty() || hex {
        Ok(())
    } else {
        Err(ApiError::invalid("colors look like #1e90ff"))
    }
}

/// A list of tracks to do something with.
#[derive(Debug, Deserialize, ToSchema)]
struct TrackIds {
    tracks: Vec<i64>,
}

impl TrackIds {
    fn check(self) -> ApiResult<Vec<i64>> {
        if self.tracks.len() > 10_000 {
            return Err(ApiError::invalid("at most 10000 tracks at once"));
        }
        Ok(self.tracks)
    }
}

#[derive(Serialize, ToSchema)]
struct Created {
    id: i64,
}
