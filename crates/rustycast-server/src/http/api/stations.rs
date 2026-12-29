use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rustycast_dsp::{DspSettings, Preset};
use rustycast_engine::Format;
use rustycast_engine::encode::{Mp3Encoder, OpusEncoder};
use rustycast_scheduler::Separation;
use rustycast_store::{AudienceHour, Role, Station, StationAccess, StationSettings, now};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{Created, check_windows, live};
use crate::access::Verdict;
use crate::app::{App, Event};
use crate::error::{ApiError, ApiResult};
use crate::http::auth::{Auth, valid_name};
use crate::live::{
    ListenerInfo, Live, LiveAccess, StationStatus, find_preset, preset_id, timezone,
};

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(get, delete))
        .routes(routes!(settings, update))
        .routes(routes!(skip))
        .routes(routes!(pause))
        .routes(routes!(resume))
        .routes(routes!(volume))
        .routes(routes!(set_manual, end_manual))
        .routes(routes!(set_mood, end_mood))
        .routes(routes!(dsp, set_dsp))
        .routes(routes!(apply_preset))
        .routes(routes!(presets, save_preset))
        .routes(routes!(delete_preset))
        .routes(routes!(access, set_access))
        .routes(routes!(test_access))
        .routes(routes!(listeners))
        .routes(routes!(disconnect))
        .routes(routes!(audience))
}

/// All stations that the account may see.
#[utoipa::path(get, path = "/stations", tag = "stations", responses((status = OK, body = Vec<StationStatus>)))]
async fn list(State(app): State<Arc<App>>, auth: Auth) -> Json<Vec<StationStatus>> {
    Json(app.lives().iter().filter(|l| auth.sees(l.id)).map(|l| l.status()).collect())
}

#[derive(Deserialize, ToSchema)]
struct NewStation {
    name: String,
    /// Part of the addresses. Derived from the name if missing.
    slug: Option<String>,
}

fn check_slug(slug: &str) -> ApiResult<()> {
    let ok = (1..=40).contains(&slug.len())
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-');
    if ok {
        Ok(())
    } else {
        Err(ApiError::invalid("the short name may only contain a-z, 0-9 and -"))
    }
}

fn slug_from(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        let c = match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(40);
    let slug = slug.trim_matches('-');
    if slug.is_empty() { "station".into() } else { slug.into() }
}

#[utoipa::path(post, path = "/stations", tag = "stations", responses((status = CREATED, body = StationStatus)))]
async fn create(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewStation>,
) -> ApiResult<(StatusCode, Json<StationStatus>)> {
    auth.need(Role::Admin)?;
    let name = valid_name(&body.name)?.to_owned();
    let slug = match body.slug.filter(|s| !s.is_empty()) {
        Some(slug) => slug,
        None => {
            let base = slug_from(&name);
            let free = |s: &String| app.live_by_slug(s).is_none();
            (1..)
                .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
                .find(free)
                .unwrap_or(base)
        }
    };
    check_slug(&slug)?;
    let live = app
        .blocking(move |a| -> ApiResult<_> {
            let station = a.store.create_station(&slug, &name)?;
            auth.audit(a, "station.create", &name);
            Live::open(a, station.id)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(live.status())))
}

#[utoipa::path(get, path = "/stations/{station}", tag = "stations", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn get(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationStatus>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(live(&app, id)?.status()))
}

/// Delete a station with its playlists and its history. The music files stay.
#[utoipa::path(delete, path = "/stations/{station}", tag = "stations", params(("station" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn delete(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Admin, id)?;
    app.blocking(move |a| -> ApiResult<_> {
        let live = live(a, id)?;
        a.store.delete_station(id)?;
        a.remove_live(id);
        live.stop();
        auth.audit(a, "station.delete", live.name());
        a.emit(Event::StationRemoved { station: id });
        // Others may have played its playlists.
        a.library_changed();
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/stations/{station}/settings", tag = "stations", params(("station" = i64, Path)),
    responses((status = OK, body = Station)))]
async fn settings(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Station>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(live(&app, id)?.station().as_ref().clone()))
}

#[derive(Deserialize, ToSchema)]
struct StationUpdate {
    name: String,
    slug: String,
    #[serde(default)]
    description: String,
    enabled: bool,
    settings: StationSettings,
}

fn check_settings(app: &App, id: i64, s: &StationSettings) -> ApiResult<()> {
    let bad = |text: &str| Err(ApiError::invalid(text));
    timezone(&s.timezone).map_err(ApiError::invalid)?;
    if s.outputs.is_empty() || s.outputs.len() > 8 {
        return bad("a station needs 1 to 8 outputs");
    }
    let mut names = HashSet::new();
    for output in &s.outputs {
        check_slug(&output.id)?;
        if !names.insert(&output.id) {
            return bad("two outputs have the same name");
        }
        let valid = match output.format {
            Format::Mp3 { bitrate } => Mp3Encoder::BITRATES.contains(&bitrate),
            Format::Opus { bitrate } => {
                (OpusEncoder::MIN_KBPS..=OpusEncoder::MAX_KBPS).contains(&bitrate)
            }
            Format::Flac => true,
        };
        if !valid {
            return bad("this bit rate is not supported");
        }
    }
    if !(0.0..=12.0).contains(&s.crossfade_secs) {
        return bad("the crossfade can last 0 to 12 seconds");
    }
    if !(2.0..=12.0).contains(&s.harmonic.tempo_percent) {
        return bad("the tempo may differ by 2 to 12 percent");
    }
    if !(-30.0..=-8.0).contains(&s.target_lufs) {
        return bad("the loudness must be between -30 and -8 LUFS");
    }
    let dj = &s.auto_dj;
    if !(1..=10).contains(&dj.lookahead) || !(1..=10000).contains(&dj.minimum_votes) {
        return bad("choose 1 to 10 songs and 1 to 10000 votes");
    }
    if dj.entry.max_skip > 90 {
        return bad("skip at most 90 seconds");
    }
    if dj.energy.len() > 50 {
        return bad("too many energy curves");
    }
    for curve in &dj.energy {
        check_windows(std::slice::from_ref(&curve.window))?;
        if !(1.0..=10.0).contains(&curve.start) || !(1.0..=10.0).contains(&curve.end) {
            return bad("energy must be between 1 and 10");
        }
    }
    if let Some(playlist) = dj.emergency_playlist
        && !app
            .store
            .playlists(id)?
            .iter()
            .any(|p| p.id == playlist && p.enabled && !p.settings.jingle)
    {
        return bad("choose an enabled music playlist of this station");
    }
    if s.separation.longest() > Separation::MAX_MINUTES {
        return bad("anti-repetition covers one week at most");
    }
    if s.dsp_schedule.len() > 50 {
        return bad("too many entries in the sound schedule");
    }
    for slot in &s.dsp_schedule {
        check_windows(std::slice::from_ref(&slot.window))?;
        if find_preset(&app.store, &slot.preset)?.is_none() {
            return bad("the sound schedule uses a preset that does not exist");
        }
    }
    if s.requests.max_pending > 1000 || s.requests.songs_between > 100 {
        return bad("the limits for requests are too high");
    }
    check_windows(&s.closed)?;
    check_windows(&s.requests.windows)
}

/// Change a station. Listeners are only interrupted if outputs change.
#[utoipa::path(put, path = "/stations/{station}/settings", tag = "stations", params(("station" = i64, Path)),
    responses((status = OK, body = Station)))]
async fn update(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<StationUpdate>,
) -> ApiResult<Json<Station>> {
    auth.station(Role::Manager, id)?;
    let name = valid_name(&body.name)?.to_owned();
    check_slug(&body.slug)?;
    if body.description.chars().count() > 500 {
        return Err(ApiError::invalid("the description is too long"));
    }
    let station = app
        .blocking(move |a| -> ApiResult<_> {
            check_settings(a, id, &body.settings)?;
            let mut station = a.store.station(id)?;
            station.name = name;
            station.slug = body.slug;
            station.description = body.description.trim().to_owned();
            station.enabled = body.enabled;
            station.settings = body.settings;
            a.store.update_station(&station)?;
            live(a, id)?.reload()?;
            auth.audit(a, "station.update", &station.name);
            Ok(station)
        })
        .await?;
    Ok(Json(station))
}

/// Go to the next track.
#[utoipa::path(post, path = "/stations/{station}/skip", tag = "control", params(("station" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn skip(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Operator, id)?;
    let engine =
        live(&app, id)?.engine().ok_or_else(|| ApiError::conflict("the station is off"))?;
    engine.skip(false);
    app.blocking(move |a| -> ApiResult<_> {
        auth.audit(a, "station.skip", id.to_string());
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn pausing(
    app: Arc<App>,
    auth: Auth,
    id: i64,
    paused: bool,
) -> ApiResult<Json<StationStatus>> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| {
        let live = live(a, id)?;
        live.set_paused(paused)?;
        auth.audit(a, if paused { "station.pause" } else { "station.resume" }, live.name());
        Ok::<_, ApiError>(Json(live.status()))
    })
    .await
}

/// Send silence until the station is resumed. Listeners stay connected.
#[utoipa::path(post, path = "/stations/{station}/pause", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn pause(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationStatus>> {
    pausing(app, auth, id, true).await
}

#[utoipa::path(post, path = "/stations/{station}/resume", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn resume(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationStatus>> {
    pausing(app, auth, id, false).await
}

#[derive(Deserialize, ToSchema)]
struct Volume {
    /// 1 is full volume.
    #[schema(minimum = 0, maximum = 1)]
    volume: f32,
}

#[utoipa::path(put, path = "/stations/{station}/volume", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn volume(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Volume>,
) -> ApiResult<Json<StationStatus>> {
    auth.station(Role::Operator, id)?;
    if !(0.0..=1.0).contains(&body.volume) {
        return Err(ApiError::invalid("the volume goes from 0 to 1"));
    }
    app.blocking(move |a| {
        let live = live(a, id)?;
        live.set_volume(body.volume)?;
        Ok::<_, ApiError>(Json(live.status()))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct Manual {
    playlist: i64,
    /// Return to the program after this time. Without it, the playlist stays.
    #[schema(minimum = 1, maximum = 10080)]
    minutes: Option<u32>,
}

/// Play one playlist instead of the program.
#[utoipa::path(put, path = "/stations/{station}/manual", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn set_manual(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Manual>,
) -> ApiResult<Json<StationStatus>> {
    auth.station(Role::Operator, id)?;
    if body.minutes.is_some_and(|m| !(1..=10_080).contains(&m)) {
        return Err(ApiError::invalid("choose 1 minute to 7 days"));
    }
    app.blocking(move |a| {
        let live = live(a, id)?;
        let playlist = a.store.playlist(body.playlist)?;
        if playlist.station != id {
            return Err(ApiError::not_found());
        }
        if !playlist.enabled || playlist.tracks == 0 {
            return Err(ApiError::conflict("this playlist is off or empty"));
        }
        auth.audit(a, "station.manual", &playlist.name);
        let until = body.minutes.map(|m| now() + m as i64 * 60);
        live.set_manual(Some((playlist.id, playlist.name, until)))?;
        Ok(Json(live.status()))
    })
    .await
}

/// Return to the program.
#[utoipa::path(delete, path = "/stations/{station}/manual", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn end_manual(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationStatus>> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| {
        let live = live(a, id)?;
        live.set_manual(None)?;
        Ok::<_, ApiError>(Json(live.status()))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct Mood {
    /// One of the `moods` of the station.
    mood: String,
}

async fn change_mood(
    app: Arc<App>,
    auth: Auth,
    id: i64,
    mood: Option<String>,
) -> ApiResult<Json<StationStatus>> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| {
        let live = live(a, id)?;
        live.set_mood(mood.as_deref())?;
        auth.audit(a, "station.mood", mood.unwrap_or_default());
        Ok::<_, ApiError>(Json(live.status()))
    })
    .await
}

/// Leave out the playlists of other moods. Heard from the next track on.
#[utoipa::path(put, path = "/stations/{station}/mood", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn set_mood(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<Mood>,
) -> ApiResult<Json<StationStatus>> {
    change_mood(app, auth, id, Some(body.mood)).await
}

/// Use the playlists of all moods.
#[utoipa::path(delete, path = "/stations/{station}/mood", tag = "control", params(("station" = i64, Path)),
    responses((status = OK, body = StationStatus)))]
async fn end_mood(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationStatus>> {
    change_mood(app, auth, id, None).await
}

#[derive(Serialize, ToSchema)]
struct Sound {
    /// In use now, which can come from the schedule.
    active: DspSettings,
    /// The permanent setting.
    saved: DspSettings,
    /// Name of the preset in use, if it has not been modified.
    preset: Option<String>,
}

fn sound(live: &Live) -> Sound {
    Sound { active: live.dsp(), saved: live.station().dsp, preset: live.status().preset }
}

#[utoipa::path(get, path = "/stations/{station}/dsp", tag = "sound", params(("station" = i64, Path)),
    responses((status = OK, body = Sound)))]
async fn dsp(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Sound>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(sound(&*live(&app, id)?)))
}

#[derive(Deserialize, ToSchema)]
struct SoundUpdate {
    settings: DspSettings,
    /// `false` only tries the sound out, until the next change or restart.
    save: bool,
}

/// Change the sound while the station plays.
#[utoipa::path(put, path = "/stations/{station}/dsp", tag = "sound", params(("station" = i64, Path)),
    responses((status = OK, body = Sound)))]
async fn set_dsp(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<SoundUpdate>,
) -> ApiResult<Json<Sound>> {
    auth.station(Role::Manager, id)?;
    app.blocking(move |a| {
        let live = live(a, id)?;
        live.set_dsp(body.settings, body.save)?;
        if body.save {
            auth.audit(a, "sound.update", live.name());
        }
        Ok::<_, ApiError>(Json(sound(&live)))
    })
    .await
}

#[derive(Deserialize, ToSchema)]
struct PresetChoice {
    /// `id` of the preset.
    preset: String,
}

/// Use a preset from now on.
#[utoipa::path(post, path = "/stations/{station}/dsp/preset", tag = "sound", params(("station" = i64, Path)),
    responses((status = OK, body = Sound)))]
async fn apply_preset(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<PresetChoice>,
) -> ApiResult<Json<Sound>> {
    auth.station(Role::Operator, id)?;
    app.blocking(move |a| {
        let live = live(a, id)?;
        let (name, dsp) = find_preset(&a.store, &body.preset)?.ok_or_else(ApiError::not_found)?;
        live.set_dsp(dsp, true)?;
        auth.audit(a, "sound.preset", format!("{}: {name}", live.name()));
        Ok::<_, ApiError>(Json(sound(&live)))
    })
    .await
}

#[derive(Serialize, ToSchema)]
struct PresetInfo {
    id: String,
    name: String,
    /// Built-in presets cannot be changed.
    builtin: bool,
    settings: DspSettings,
}

#[utoipa::path(get, path = "/presets", tag = "sound", responses((status = OK, body = Vec<PresetInfo>)))]
async fn presets(State(app): State<Arc<App>>, _: Auth) -> ApiResult<Json<Vec<PresetInfo>>> {
    let builtin = Preset::ALL.into_iter().map(|p| PresetInfo {
        id: preset_id(p),
        name: preset_id(p),
        builtin: true,
        settings: DspSettings::preset(p),
    });
    let custom =
        app.blocking(|a| a.store.presets()).await?.into_iter().map(|(id, name, settings)| {
            PresetInfo { id: id.to_string(), name, builtin: false, settings }
        });
    Ok(Json(builtin.chain(custom).collect()))
}

#[derive(Deserialize, ToSchema)]
struct NewPreset {
    name: String,
    settings: DspSettings,
}

/// Save a preset. One with the same name is replaced.
#[utoipa::path(post, path = "/presets", tag = "sound", responses((status = CREATED, body = Created)))]
async fn save_preset(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewPreset>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    auth.need(Role::Manager)?;
    body.settings.validate().map_err(|e| ApiError::invalid(e.to_string()))?;
    let name = valid_name(&body.name)?.to_owned();
    if Preset::ALL.iter().any(|p| preset_id(*p) == name) {
        return Err(ApiError::conflict("built-in presets cannot be changed"));
    }
    let id = app
        .blocking(move |a| -> ApiResult<_> {
            let id = a.store.save_preset(&name, &body.settings)?;
            a.lives().iter().for_each(|l| l.refresh_sound());
            a.emit(Event::Presets);
            Ok(id)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[utoipa::path(delete, path = "/presets/{preset}", tag = "sound", params(("preset" = i64, Path)),
    responses((status = NO_CONTENT)))]
async fn delete_preset(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    auth.need(Role::Manager)?;
    let used = app
        .lives()
        .iter()
        .any(|l| l.station().settings.dsp_schedule.iter().any(|s| s.preset == id.to_string()));
    if used {
        return Err(ApiError::conflict("the sound schedule of a station uses this preset"));
    }
    app.blocking(move |a| {
        if a.store.is_preset_used(&id.to_string())? {
            return Err(ApiError::conflict("a playlist uses this preset"));
        }
        a.store.delete_preset(id)?;
        a.emit(Event::Presets);
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Who may listen. Only for administrators.
#[utoipa::path(get, path = "/stations/{station}/access", tag = "access", params(("station" = i64, Path)),
    responses((status = OK, body = StationAccess)))]
async fn access(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationAccess>> {
    auth.station(Role::Admin, id)?;
    Ok(Json(live(&app, id)?.access().config.clone()))
}

/// Change who may listen. Listeners who are no longer allowed are disconnected at once.
#[utoipa::path(put, path = "/stations/{station}/access", tag = "access", params(("station" = i64, Path)),
    responses((status = OK, body = StationAccess)))]
async fn set_access(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<StationAccess>,
) -> ApiResult<Json<StationAccess>> {
    auth.station(Role::Admin, id)?;
    let checked = LiveAccess::new(body).map_err(ApiError::invalid)?.config;
    if checked.pcm.enabled {
        let taken = |l: &Arc<Live>| {
            let pcm = &l.access().config.pcm;
            l.id != id && pcm.enabled && pcm.port == checked.pcm.port
        };
        if checked.pcm.port == app.config.listen.port() || app.lives().iter().any(taken) {
            return Err(ApiError::conflict("this port is already in use"));
        }
    }
    app.blocking(move |a| {
        let live = live(a, id)?;
        a.store.set_station_access(id, &checked)?;
        live.reload()?;
        auth.audit(a, "access.update", live.name());
        Ok::<_, ApiError>(Json(checked))
    })
    .await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct AccessTest {
    ip: String,
}

#[derive(Serialize, ToSchema)]
struct AccessResult {
    verdict: Verdict,
    country: Option<String>,
}

/// Find out what would happen to an address.
#[utoipa::path(get, path = "/stations/{station}/access/test", tag = "access",
    params(("station" = i64, Path), AccessTest), responses((status = OK, body = AccessResult)))]
async fn test_access(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(test): Query<AccessTest>,
) -> ApiResult<Json<AccessResult>> {
    auth.station(Role::Admin, id)?;
    let ip: IpAddr =
        test.ip.trim().parse().map_err(|_| ApiError::invalid("this is not an IP address"))?;
    let verdict = live(&app, id)?.access().rules.check(ip, &app.geo);
    Ok(Json(AccessResult { verdict, country: app.geo.country(ip) }))
}

/// Who is listening right now.
#[utoipa::path(get, path = "/stations/{station}/listeners", tag = "listeners", params(("station" = i64, Path)),
    responses((status = OK, body = Vec<ListenerInfo>)))]
async fn listeners(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<ListenerInfo>>> {
    auth.station(Role::Operator, id)?;
    Ok(Json(live(&app, id)?.listeners.list()))
}

/// Disconnect a listener. Most players connect again, so use the access rules to lock somebody out.
#[utoipa::path(delete, path = "/stations/{station}/listeners/{listener}", tag = "listeners",
    params(("station" = i64, Path), ("listener" = u64, Path)), responses((status = NO_CONTENT)))]
async fn disconnect(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((id, listener)): Path<(i64, u64)>,
) -> ApiResult<StatusCode> {
    auth.station(Role::Operator, id)?;
    if live(&app, id)?.listeners.kick(listener) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Days {
    /// Default: 7
    #[param(minimum = 1, maximum = 366)]
    days: Option<u32>,
}

/// Listeners per hour.
#[utoipa::path(get, path = "/stations/{station}/audience", tag = "listeners",
    params(("station" = i64, Path), Days), responses((status = OK, body = Vec<AudienceHour>)))]
async fn audience(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Query(q): Query<Days>,
) -> ApiResult<Json<Vec<AudienceHour>>> {
    auth.station(Role::Viewer, id)?;
    let from = now() - q.days.unwrap_or(7).clamp(1, 366) as i64 * 86_400;
    Ok(Json(app.blocking(move |a| a.store.audience(id, from)).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_come_from_names() {
        assert_eq!(slug_from("Piscina & Jardín"), "piscina-jardin");
        assert_eq!(slug_from("  Bar 2 "), "bar-2");
        assert_eq!(slug_from("日本"), "station");
        for name in ["Piscina & Jardín", "日本", &"x ".repeat(60)] {
            check_slug(&slug_from(name)).unwrap();
        }
        assert!(check_slug("../x").is_err() && check_slug("").is_err() && check_slug("A").is_err());
    }
}
