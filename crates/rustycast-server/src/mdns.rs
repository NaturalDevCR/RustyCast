//! Announces the server on the local network, so that Home Assistant can find it.

use mdns_sd::{ServiceDaemon, ServiceInfo};

use crate::app::App;

const SERVICE: &str = "_rustycast._tcp.local.";

/// The announcement ends when the returned value is shut down.
pub fn announce(app: &App) -> Result<ServiceDaemon, mdns_sd::Error> {
    let daemon = ServiceDaemon::new()?;
    let id = &app.server_id[..12];
    let properties = [
        ("id", app.server_id.as_str()),
        ("version", env!("CARGO_PKG_VERSION")),
        ("api", "/api/v1"),
    ];
    let name = format!("{} {id}", app.active().settings.name);
    // Labels have at most 63 bytes.
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '.')
        .scan(0, |n, c| {
            *n += c.len_utf8();
            (*n <= 63).then_some(c)
        })
        .collect();
    let host = format!("rustycast-{id}.local.");
    let info =
        ServiceInfo::new(SERVICE, &name, &host, "", app.config.listen.port(), &properties[..])?;
    daemon.register(info.enable_addr_auto())?;
    Ok(daemon)
}
