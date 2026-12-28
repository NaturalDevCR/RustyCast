//! Moods that songs get on their own.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rustycast_store::{MoodLimits, Role, RulePreview};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::library::change;
use super::program::clean_mood;
use super::rules::{check_count, check_names, check_range};
use super::{Created, TrackIds};
use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(moods, create_mood))
        .routes(routes!(update_mood, delete_mood))
        .routes(routes!(preview_mood))
        .routes(routes!(set_track_moods))
}

/// The library belongs to all stations, and so do its moods.
fn need_everywhere(auth: &Auth) -> ApiResult<()> {
    auth.need(Role::Manager)?;
    if auth.limit().is_some() { Err(ApiError::forbidden()) } else { Ok(()) }
}

/// Checks the limits and brings names into their usual form.
fn check(limits: &mut MoodLimits) -> ApiResult<()> {
    let ranges = [
        (limits.energy_min, limits.energy_max, (1.0, 10.0)),
        (limits.tempo_min, limits.tempo_max, (20.0, 300.0)),
    ];
    for (min, max, all) in ranges {
        if min.is_some() || max.is_some() {
            check_range(min, max, all)?;
        }
    }
    for names in [&mut limits.genres, &mut limits.not_genres] {
        if !names.is_empty() {
            check_count(names.len())?;
            check_names(names)?;
        }
    }
    Ok(())
}

#[derive(Deserialize, ToSchema)]
struct MoodEdit {
    /// Up to 40 characters, without commas.
    name: String,
    limits: MoodLimits,
}

impl MoodEdit {
    fn check(mut self) -> ApiResult<Self> {
        self.name = clean_mood(&self.name);
        // In the settings of a playlist, commas separate moods.
        if self.name.is_empty() || self.name.chars().count() > 40 || self.name.contains(',') {
            return Err(ApiError::invalid(
                "the name of a mood has 1 to 40 characters and no commas",
            ));
        }
        check(&mut self.limits)?;
        Ok(self)
    }
}

#[derive(Serialize, ToSchema)]
struct LibraryMood {
    id: i64,
    name: String,
    limits: MoodLimits,
    /// How many tracks have it. Only if asked for.
    tracks: Option<i64>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct MoodQuery {
    /// Also count the tracks.
    #[serde(default)]
    count: bool,
}

/// The moods that songs can have.
#[utoipa::path(get, path = "/moods", tag = "library", params(MoodQuery),
    responses((status = OK, body = Vec<LibraryMood>)))]
async fn moods(
    State(app): State<Arc<App>>,
    auth: Auth,
    Query(q): Query<MoodQuery>,
) -> ApiResult<Json<Vec<LibraryMood>>> {
    app.blocking(move |a| {
        let counts = q.count.then(|| a.store.count_moods(auth.limit())).transpose()?;
        let moods = a.store.library_moods()?.into_iter().map(|mood| {
            let tracks = counts.as_ref().map(|c| c.get(&mood.id).copied().unwrap_or(0));
            LibraryMood { id: mood.id, name: mood.name, limits: mood.limits, tracks }
        });
        ApiResult::Ok(Json(moods.collect()))
    })
    .await
}

/// Create a mood. Songs within its limits have it from now on. Needs an account for all stations.
#[utoipa::path(post, path = "/moods", tag = "library", responses((status = CREATED, body = Created)))]
async fn create_mood(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<MoodEdit>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    need_everywhere(&auth)?;
    let body = body.check()?;
    app.blocking(move |a| {
        if a.store.library_moods()?.len() >= 50 {
            return Err(ApiError::conflict("the library can have up to 50 moods"));
        }
        let id = a.store.add_mood(&body.name, &body.limits)?;
        auth.audit(a, "mood.create", &body.name);
        a.library_changed();
        Ok((StatusCode::CREATED, Json(Created { id })))
    })
    .await
}

/// Change the name or the limits of a mood. Corrections by hand stay.
#[utoipa::path(put, path = "/moods/{mood}", tag = "library", params(("mood" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn update_mood(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<MoodEdit>,
) -> ApiResult<StatusCode> {
    need_everywhere(&auth)?;
    let body = body.check()?;
    app.blocking(move |a| {
        a.store.set_mood(id, &body.name, &body.limits)?;
        auth.audit(a, "mood.update", &body.name);
        a.library_changed();
        ApiResult::Ok(StatusCode::NO_CONTENT)
    })
    .await
}

/// Delete a mood and its corrections. Not possible while a rule of a playlist uses it.
#[utoipa::path(delete, path = "/moods/{mood}", tag = "library", params(("mood" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn delete_mood(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    need_everywhere(&auth)?;
    app.blocking(move |a| {
        let mood = a.store.library_moods()?.into_iter().find(|m| m.id == id);
        let name = mood.ok_or_else(ApiError::not_found)?.name;
        if let Some(playlist) = a.store.delete_mood(id)? {
            return Err(ApiError::conflict(format!(
                "a rule of the playlist `{playlist}` uses this mood"
            )));
        }
        auth.audit(a, "mood.delete", &name);
        a.library_changed();
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

/// Which tracks would have a mood because of some limits. Nothing changes.
#[utoipa::path(post, path = "/moods/preview", tag = "library", responses((status = OK, body = RulePreview)))]
async fn preview_mood(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(mut limits): Json<MoodLimits>,
) -> ApiResult<Json<RulePreview>> {
    need_everywhere(&auth)?;
    check(&mut limits)?;
    app.blocking(move |a| ApiResult::Ok(Json(a.store.preview_mood(&limits)?))).await
}

#[derive(Deserialize, ToSchema)]
struct TrackMoods {
    tracks: Vec<i64>,
    /// `true` gives the mood to the tracks and `false` takes it away. `null` returns to the limits
    /// of the mood.
    has: Option<bool>,
}

/// Correct a mood of some tracks by hand.
#[utoipa::path(put, path = "/moods/{mood}/tracks", tag = "library", params(("mood" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn set_track_moods(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(mood): Path<i64>,
    Json(body): Json<TrackMoods>,
) -> ApiResult<StatusCode> {
    let tracks = TrackIds { tracks: body.tracks }.check()?;
    let detail = format!("{} tracks", tracks.len());
    change(app, auth, tracks.clone(), "track.mood", detail, move |a| {
        a.store.set_track_mood(mood, &tracks, body.has)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
