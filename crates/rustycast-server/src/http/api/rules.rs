//! Rules by which a playlist takes songs on its own.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use rustycast_store::{Playlist, Role, RulePreview, TrackRule, TrackValue, ValueField};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::program::{change_tracks, playlist_of};
use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::library::clean_path;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(set_rules))
        .routes(routes!(preview_rules))
        .routes(routes!(track_values))
}

#[derive(Deserialize, ToSchema)]
struct Rules {
    /// At most 20.
    rules: Vec<TrackRule>,
}

pub(super) fn check_range<T: PartialOrd + Copy>(
    min: Option<T>,
    max: Option<T>,
    all: (T, T),
) -> ApiResult<()> {
    if min.is_none() && max.is_none() {
        return Err(ApiError::invalid("a rule needs a value"));
    }
    if min.into_iter().chain(max).any(|v| !(all.0..=all.1).contains(&v)) {
        return Err(ApiError::invalid("a value of a rule is out of range"));
    }
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(ApiError::invalid("a rule must not end before it begins"));
    }
    Ok(())
}

pub(super) fn check_count(values: usize) -> ApiResult<()> {
    match values {
        0 => Err(ApiError::invalid("a rule needs a value")),
        1..=50 => Ok(()),
        _ => Err(ApiError::invalid("a rule can have up to 50 values")),
    }
}

/// Checks names and takes the spaces around them away.
pub(super) fn check_names(values: &mut [String]) -> ApiResult<()> {
    for value in values {
        *value = value.trim().to_owned();
        if !value.chars().any(char::is_alphanumeric) {
            return Err(ApiError::invalid("a rule needs a value"));
        }
        if value.chars().count() > 200 {
            return Err(ApiError::invalid("a value of a rule can have up to 200 characters"));
        }
    }
    Ok(())
}

/// Checks the rules and brings names into their usual form.
fn check(app: &App, station: i64, rules: &mut [TrackRule]) -> ApiResult<()> {
    if rules.len() > 20 {
        return Err(ApiError::invalid("a playlist can have up to 20 rules"));
    }
    for rule in rules {
        match rule {
            TrackRule::Tempo { min, max } => check_range(*min, *max, (20.0, 300.0))?,
            TrackRule::Energy { min, max } => check_range(*min, *max, (1.0, 10.0))?,
            TrackRule::Year { min, max } => check_range(*min, *max, (0, 9999))?,
            TrackRule::Key { keys, .. } => check_count(keys.len())?,
            TrackRule::Genre { values, .. } | TrackRule::Artist { values, .. } => {
                check_count(values.len())?;
                check_names(values)?;
            }
            TrackRule::Folder { values, .. } => {
                check_count(values.len())?;
                let access = app.store.folder_rules()?;
                for folder in values {
                    *folder = clean_path(folder)?;
                    if !access.allow(folder, &[station]) {
                        return Err(ApiError::invalid("this station cannot use this folder"));
                    }
                }
            }
            TrackRule::Mood { values, .. } => {
                check_count(values.len())?;
                let moods = app.store.library_moods()?;
                if values.iter().any(|v| moods.iter().all(|m| m.id != *v)) {
                    return Err(ApiError::invalid("there is no such mood"));
                }
            }
            TrackRule::Added { days: Some(days), from: None, to: None } => {
                check_range(Some(*days), None, (1, 36_500))?;
            }
            TrackRule::Added { days: None, from, to } => {
                let all = (jiff::civil::date(1970, 1, 2), jiff::civil::date(9998, 12, 31));
                check_range(*from, *to, all)?;
            }
            TrackRule::Added { .. } => {
                return Err(ApiError::invalid("choose either the last days or two dates"));
            }
        }
    }
    Ok(())
}

/// Choose rules. Tracks that fulfil all of them belong to the playlist, now and in the future, in
/// addition to those of its folders and those that were added one by one. Without rules, none do.
#[utoipa::path(put, path = "/stations/{station}/playlists/{playlist}/rules", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = Playlist)))]
async fn set_rules(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(mut body): Json<Rules>,
) -> ApiResult<Json<Playlist>> {
    change_tracks(app, auth, ids, move |a| {
        check(a, ids.0, &mut body.rules)?;
        Ok(a.store.set_playlist_rules(ids.1, &body.rules)?)
    })
    .await
}

/// Which tracks would fulfil some rules. Nothing changes.
#[utoipa::path(post, path = "/stations/{station}/playlists/{playlist}/rules/preview", tag = "playlists",
    params(("station" = i64, Path), ("playlist" = i64, Path)), responses((status = OK, body = RulePreview)))]
async fn preview_rules(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((station, id)): Path<(i64, i64)>,
    Json(mut body): Json<Rules>,
) -> ApiResult<Json<RulePreview>> {
    auth.station(Role::Manager, station)?;
    app.blocking(move |a| {
        playlist_of(a, station, id)?;
        check(a, station, &mut body.rules)?;
        ApiResult::Ok(Json(a.store.preview_rules(id, &body.rules)?))
    })
    .await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ValueQuery {
    #[param(inline)]
    field: ValueField,
    /// Part of the name.
    #[serde(default)]
    search: String,
}

/// Genres or artists of the library, the most frequent ones first. At most 50.
#[utoipa::path(get, path = "/tracks/values", tag = "library", params(ValueQuery),
    responses((status = OK, body = Vec<TrackValue>)))]
async fn track_values(
    State(app): State<Arc<App>>,
    auth: Auth,
    Query(q): Query<ValueQuery>,
) -> ApiResult<Json<Vec<TrackValue>>> {
    app.blocking(move |a| {
        ApiResult::Ok(Json(a.store.track_values(q.field, &q.search, auth.limit())?))
    })
    .await
}
