//! The editor of the public page.

use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use rustycast_store::{PageBackground, PageDesign, PageImage, Role};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{check_color, live};
use crate::app::App;
use crate::error::{ApiError, ApiResult};
use crate::http::auth::Auth;
use crate::library;

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new().routes(routes!(page, set_page)).merge(
        OpenApiRouter::new()
            .routes(routes!(image, set_image, delete_image))
            .layer(DefaultBodyLimit::max(20 << 20)),
    )
}

#[derive(Serialize, ToSchema)]
struct StationPage {
    design: PageDesign,
    /// Address of the background picture, if there is one.
    background: Option<String>,
    /// Address of the logo, if there is one.
    logo: Option<String>,
}

fn station_page(app: &App, id: i64) -> ApiResult<StationPage> {
    let address = |image: PageImage| -> ApiResult<_> {
        let version = app.store.page_image_version(id, image)?;
        Ok(version.map(|v| format!("/api/v1/stations/{id}/page/{}?v={v}", image.name())))
    };
    Ok(StationPage {
        design: app.store.page(id)?,
        background: address(PageImage::Background)?,
        logo: address(PageImage::Logo)?,
    })
}

fn check(design: &PageDesign) -> ApiResult<()> {
    let bad = |text: &str| Err(ApiError::invalid(text));
    check_color(&design.accent)?;
    match &design.background {
        PageBackground::Music => {}
        PageBackground::Color { color } if color.is_empty() => {
            return bad("the background needs a color");
        }
        PageBackground::Color { color } => check_color(color)?,
        PageBackground::Gradient { from, to, .. } if from.is_empty() || to.is_empty() => {
            return bad("the background needs a color");
        }
        PageBackground::Gradient { from, to, angle } => {
            check_color(from)?;
            check_color(to)?;
            if *angle > 360 {
                return bad("the angle goes from 0 to 360 degrees");
            }
        }
        PageBackground::Image { dim, blur } => {
            if *dim > 100 || *blur > 60 {
                return bad("the picture can fade up to 100 % and blur up to 60 pixels");
            }
        }
    }
    let mut seen = HashSet::new();
    if !design.blocks.iter().all(|b| seen.insert(format!("{b:?}"))) {
        return bad("each part of the page can appear only once");
    }
    if design.text.chars().count() > 5000 {
        return bad("the text can have up to 5000 characters");
    }
    if design.links.len() > 20 {
        return bad("the page can have up to 20 links");
    }
    for link in &design.links {
        if link.label.trim().is_empty() || link.label.chars().count() > 60 {
            return bad("each link needs a name of up to 60 characters");
        }
        // Others, like `javascript:`, would run code.
        let safe = ["https://", "http://", "mailto:", "tel:"];
        if !safe.iter().any(|s| link.url.starts_with(s)) || link.url.len() > 2000 {
            return bad("links begin with https://, http://, mailto: or tel:");
        }
    }
    if design.css.len().max(design.js.len()) > 200_000 {
        return bad("CSS and JavaScript can have up to 200 KB each");
    }
    Ok(())
}

/// The look of the public page.
#[utoipa::path(get, path = "/stations/{station}/page", tag = "public page", params(("station" = i64, Path)),
    responses((status = OK, body = StationPage)))]
async fn page(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
) -> ApiResult<Json<StationPage>> {
    auth.station(Role::Viewer, id)?;
    Ok(Json(app.blocking(move |a| station_page(a, id)).await?))
}

/// Change the look of the public page. Only administrators can change the JavaScript.
#[utoipa::path(put, path = "/stations/{station}/page", tag = "public page", params(("station" = i64, Path)),
    responses((status = OK, body = StationPage)))]
async fn set_page(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(design): Json<PageDesign>,
) -> ApiResult<Json<StationPage>> {
    auth.station(Role::Manager, id)?;
    check(&design)?;
    app.blocking(move |a| -> ApiResult<_> {
        let live = live(a, id)?;
        // It runs at the address of the panel, where it could act for whoever is logged in.
        if design.js != a.store.page(id)?.js {
            auth.need(Role::Admin)?;
        }
        a.store.set_page(id, &design)?;
        auth.audit(a, "page.update", live.name());
        Ok(Json(station_page(a, id)?))
    })
    .await
}

#[utoipa::path(get, path = "/stations/{station}/page/{image}", tag = "public page",
    params(("station" = i64, Path), ("image" = inline(PageImage), Path)),
    responses((status = OK, content_type = "image/*", body = Vec<u8>)))]
async fn image(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((id, image)): Path<(i64, PageImage)>,
) -> ApiResult<Response> {
    auth.station(Role::Viewer, id)?;
    let (mime, data) = app.blocking(move |a| a.store.page_image(id, image)).await?;
    let cache = "private, max-age=31536000, immutable".to_owned();
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache)], data).into_response())
}

/// Store the background picture or the logo. JPEG, PNG or WebP, up to 20 MB.
#[utoipa::path(put, path = "/stations/{station}/page/{image}", tag = "public page",
    params(("station" = i64, Path), ("image" = inline(PageImage), Path)),
    request_body(content = Vec<u8>, content_type = "image/*"), responses((status = OK, body = StationPage)))]
async fn set_image(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((id, image)): Path<(i64, PageImage)>,
    data: Bytes,
) -> ApiResult<Json<StationPage>> {
    auth.station(Role::Manager, id)?;
    app.blocking(move |a| -> ApiResult<_> {
        let live = live(a, id)?;
        let (mime, data) = match image {
            PageImage::Background => ("image/jpeg", library::background(&data)?),
            PageImage::Logo => ("image/png", library::logo(&data)?),
        };
        a.store.set_page_image(id, image, Some((mime, &data)))?;
        auth.audit(a, "page.image", live.name());
        Ok(Json(station_page(a, id)?))
    })
    .await
}

#[utoipa::path(delete, path = "/stations/{station}/page/{image}", tag = "public page",
    params(("station" = i64, Path), ("image" = inline(PageImage), Path)), responses((status = OK, body = StationPage)))]
async fn delete_image(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path((id, image)): Path<(i64, PageImage)>,
) -> ApiResult<Json<StationPage>> {
    auth.station(Role::Manager, id)?;
    app.blocking(move |a| -> ApiResult<_> {
        let live = live(a, id)?;
        a.store.set_page_image(id, image, None)?;
        auth.audit(a, "page.image", live.name());
        Ok(Json(station_page(a, id)?))
    })
    .await
}
