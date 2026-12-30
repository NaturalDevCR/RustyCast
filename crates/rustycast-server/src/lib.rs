//! The RustyCast server: web panel, API, streams and everything that keeps stations running.

pub mod access;
pub mod app;
pub mod backup;
pub mod config;
pub mod downloads;
pub mod error;
pub mod geoip;
pub mod http;
pub mod library;
pub mod live;
pub mod mdns;
pub mod splits;
pub mod system;
pub mod webhooks;

use std::sync::Arc;
use std::time::Duration;

use app::App;
use live::Live;

/// For requests to other servers.
fn web_client(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(seconds)))
        .http_status_as_error(false)
        .max_redirects(3)
        .build()
        .new_agent()
}

/// Opens all stations and starts everything that runs in the background.
pub async fn start(app: &Arc<App>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let stations = app.blocking(|a| a.store.stations()).await.map_err(|e| e.message)?;
    for station in stations {
        // One broken station must not keep the others from playing.
        if let Err(e) = app.blocking(move |a| Live::open(a, station.id)).await {
            tracing::error!(station = station.name, "cannot start: {}", e.message);
        }
    }
    app.check_geoip();

    let thread = |name: &str| std::thread::Builder::new().name(name.to_owned());
    let weak = Arc::downgrade(app);
    let runtime = tokio::runtime::Handle::current();
    thread("rc-clock").spawn(move || {
        let _runtime = runtime.enter();
        live::clock(&weak);
    })?;
    let (weak, media) = (Arc::downgrade(app), app.config.media_dir.clone());
    thread("rc-scan").spawn(move || library::watch(weak, media))?;
    let weak = Arc::downgrade(app);
    thread("rc-chores").spawn(move || system::housekeeping(&weak))?;
    library::deep::start(app)?;
    library::analyze_tracks(app)?;
    tokio::spawn(library::report_analysis(Arc::downgrade(app)));
    downloads::recover(app);
    splits::recover(app);
    tokio::spawn(webhooks::run(Arc::downgrade(app)));
    tokio::spawn(http::PcmServers::run(Arc::downgrade(app)));
    Ok(())
}
