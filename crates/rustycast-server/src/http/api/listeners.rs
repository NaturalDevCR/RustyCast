//! What listeners told the stations: songs that they miss, and ratings.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use rustycast_store::{Role, Track, TrackQuery, Vote, Votes, Wish, WishStatus};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::{App, Event};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(wishes))
        .routes(routes!(fulfil))
        .routes(routes!(decline))
        .routes(routes!(votes))
        .routes(routes!(rate))
}

/// A song of the library that could be the one a listener misses.
#[derive(Serialize, ToSchema)]
struct WishMatch {
    track: i64,
    title: String,
    artist: String,
}

#[derive(Serialize, ToSchema)]
struct OpenWish {
    #[serde(flatten)]
    wish: Wish,
    /// Found in the library, perhaps because somebody added it in the meantime.
    found: Option<WishMatch>,
}

fn find(app: &App, wish: &Wish) -> ApiResult<Option<WishMatch>> {
    if wish.status != WishStatus::Open {
        return Ok(None);
    }
    let query = TrackQuery {
        search: format!("{} {}", wish.artist, wish.title),
        station: Some(wish.station),
        limit: Some(5),
        ..Default::default()
    };
    let track = app.store.tracks(&query)?.0.into_iter().find(|t| !t.missing);
    Ok(track.map(|t| WishMatch { track: t.id, title: t.title, artist: t.artist }))
}

/// Songs that listeners asked for and that the station did not have. The open ones come first.
#[utoipa::path(get, path = "/stations/{station}/wishes", tag = "requests", params(("station" = i64, Path)),
    responses((status = OK, body = Vec<OpenWish>)))]
async fn wishes(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<OpenWish>>> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| {
        let mut list = Vec::new();
        for wish in a.store.wishes(id)? {
            list.push(OpenWish { found: find(a, &wish)?, wish });
        }
        ApiResult::Ok(Json(list))
    })
    .await
}

async fn close(
    app: Arc<App>,
    auth: Auth,
    (station, id): (i64, i64),
    track: Option<i64>,
) -> ApiResult<Json<Wish>> {
    auth.station(Role::Operator, station)?;
    app.blocking(move |a| {
        let wish = a.store.wish(id)?;
        if wish.station != station {
            return Err(ApiError::not_found());
        }
        if wish.status != WishStatus::Open {
            return Err(ApiError::conflict("this request has already been dealt with"));
        }
        if let Some(track) = track {
            auth.hears(a, &[track])?;
            if !a.store.unusable_tracks(&[track], &[station], true)?.is_empty() {
                return Err(ApiError::invalid("this station cannot use some of these tracks"));
            }
        }
        a.store.close_wish(id, track)?;
        a.emit(Event::Requests { station });
        Ok(Json(a.store.wish(id)?))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct Fulfil {
    /// The song that the listeners meant.
    track: i64,
}

/// Say that the library has the song now. Those who asked for it can see that on the page.
#[utoipa::path(post, path = "/stations/{station}/wishes/{wish}/fulfil", tag = "requests",
    params(("station" = i64, Path), ("wish" = i64, Path)), responses((status = OK, body = Wish)))]
async fn fulfil(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
    Json(body): Json<Fulfil>,
) -> ApiResult<Json<Wish>> {
    close(app, auth, ids, Some(body.track)).await
}

/// The station does not want the song. For a month, nobody can ask for it again.
#[utoipa::path(post, path = "/stations/{station}/wishes/{wish}/reject", tag = "requests",
    params(("station" = i64, Path), ("wish" = i64, Path)), responses((status = OK, body = Wish)))]
async fn decline(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(ids): Path<(i64, i64)>,
) -> ApiResult<Json<Wish>> {
    close(app, auth, ids, None).await
}

/// Everybody has one vote for a song. A key of the API counts as somebody of its own.
fn voter(auth: &Auth) -> String {
    match auth.user {
        Some(id) => format!("user:{id}"),
        None => format!("key:{}", auth.key.expect("authenticated API key")),
    }
}

/// The songs that you like and dislike.
#[utoipa::path(get, path = "/votes", tag = "library", responses((status = OK, body = Votes)))]
async fn votes(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<Json<Votes>> {
    Ok(Json(app.blocking(move |a| a.store.votes(&voter(&auth))).await?))
}

#[derive(Deserialize, ToSchema)]
struct NewVote {
    /// `null` takes it back.
    vote: Option<Vote>,
}

/// Like or dislike a song. Votes only affect rotation when enabled in Auto-DJ planning.
#[utoipa::path(put, path = "/tracks/{track}/vote", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn rate(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<NewVote>,
) -> ApiResult<Json<Track>> {
    auth.need(Role::Operator)?;
    app.blocking(move |a| {
        auth.hears(a, &[id])?;
        a.store.track(id)?;
        a.store.rate(id, &voter(&auth), "", body.vote)?;
        ApiResult::Ok(Json(a.store.track(id)?))
    })
    .await
}
