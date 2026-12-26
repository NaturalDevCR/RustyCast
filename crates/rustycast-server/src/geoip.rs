//! Downloads the free country database of DB-IP, which is licensed under CC BY 4.0.

use std::io::Read;

use jiff::{Timestamp, ToSpan, tz::TimeZone};

use crate::access::dbip_url;
use crate::app::App;
use crate::web_client;

const MAX_SIZE: u64 = 200 << 20;

fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let mut response = web_client(60).get(url).call().map_err(|e| e.to_string())?;
    let body = response.body_mut().with_config().limit(MAX_SIZE).reader();
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(body)
        .take(MAX_SIZE)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    Ok(data)
}

pub fn download(app: &App) -> Result<(), String> {
    let today = TimeZone::UTC.to_datetime(Timestamp::now()).date();
    let last_month = today.first_of_month().saturating_sub(1.day());
    // On the first days of a month, the new edition may not be out yet.
    let data = fetch(&dbip_url(&today.strftime("%Y-%m").to_string()))
        .or_else(|_| fetch(&dbip_url(&last_month.strftime("%Y-%m").to_string())))?;
    app.geo.install(&data)
}
