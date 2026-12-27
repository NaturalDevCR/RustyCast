//! Requests to the sites that are asked directly, without yt-dlp.

use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::Duration;

use serde_json::Value;
use ureq::http::StatusCode;

use crate::failure::{Failure, FailureKind};
use crate::link::{Link, check_site, follow};
use crate::process::Cancelled;

/// How often a request asks whether it is cancelled.
const STEP: Duration = Duration::from_millis(50);
const TIME: Duration = Duration::from_secs(20);
/// Largest answer.
const MAX_ANSWER: u64 = 32 << 20;
const MAX_PICTURE: u64 = 12 << 20;
/// Some sites give an old page to programs that they do not know.
pub(crate) const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
/// Where the known sites keep their pictures.
const PICTURES: [&str; 8] = [
    "ytimg.com",
    "ggpht.com",
    "googleusercontent.com",
    "sndcdn.com",
    "dzcdn.net",
    "scdn.co",
    "spotifycdn.com",
    "youtube.com",
];

/// Where the sites are. Tests have their own.
#[derive(Clone, Debug, PartialEq)]
pub struct Sites {
    pub(crate) youtube_music: String,
    pub(crate) spotify: String,
    pub(crate) deezer: String,
    /// Tests may read pictures from here.
    pub(crate) pictures: Option<String>,
}

impl Default for Sites {
    fn default() -> Self {
        Self {
            youtube_music: "https://music.youtube.com".into(),
            spotify: "https://open.spotify.com".into(),
            deezer: "https://api.deezer.com".into(),
            pictures: None,
        }
    }
}

impl Sites {
    /// All of them on one server, for tests.
    pub fn at(origin: &str) -> Self {
        let origin = origin.trim_end_matches('/');
        let site = |name: &str| format!("{origin}/{name}");
        Self {
            youtube_music: site("youtube-music"),
            spotify: site("spotify"),
            deezer: site("deezer"),
            pictures: Some(site("pictures")),
        }
    }
}

fn agent(url: &str, redirects: u32) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(url.starts_with("https://"))
        .timeout_global(Some(TIME))
        .max_redirects(redirects)
        // Then a redirect is an answer.
        .max_redirects_will_error(redirects > 0)
        .http_status_as_error(true)
        .user_agent(BROWSER)
        .build()
        .new_agent()
}

fn refused(site: &str, e: ureq::Error) -> Failure {
    let kind = match &e {
        ureq::Error::StatusCode(429) => FailureKind::Blocked,
        ureq::Error::StatusCode(401 | 404 | 410) => FailureKind::Unavailable,
        ureq::Error::StatusCode(500..) => FailureKind::Network,
        ureq::Error::StatusCode(_) => FailureKind::Extractor,
        ureq::Error::BodyExceedsLimit(_) => FailureKind::Extractor,
        _ => FailureKind::Network,
    };
    Failure::new(kind, format!("{site} did not answer: {e}"))
}

/// Runs a request on a thread of its own, so that it can be given up. It ends there, at the latest
/// with its time limit.
fn unless<T: Send + 'static>(
    cancelled: Cancelled,
    request: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    let stop = || Failure::new(FailureKind::Cancelled, "cancelled");
    if cancelled() {
        return Err(stop());
    }
    let (to, answer) = sync_channel(1);
    std::thread::Builder::new().spawn(move || {
        let _ = to.send(request());
    })?;
    loop {
        match answer.recv_timeout(STEP) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) if cancelled() => return Err(stop()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Failure::new(
                    FailureKind::Internal,
                    "the request stopped unexpectedly",
                ));
            }
        }
    }
}

/// `site` is its name for people.
pub(crate) fn post_json(
    site: &'static str,
    url: String,
    headers: Vec<(&'static str, String)>,
    body: Value,
    cancelled: Cancelled,
) -> Result<Value, Failure> {
    unless(cancelled, move || {
        let mut request = agent(&url, 0).post(&url).header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let mut response = request.send(body.to_string()).map_err(|e| refused(site, e))?;
        let text = response.body_mut().with_config().limit(MAX_ANSWER).read_to_string();
        parse(site, &text.map_err(|e| refused(site, e))?)
    })
}

/// `site` is its name for people.
pub(crate) fn get_text(
    site: &'static str,
    url: String,
    cancelled: Cancelled,
) -> Result<String, Failure> {
    unless(cancelled, move || {
        let mut response = agent(&url, 3).get(&url).call().map_err(|e| refused(site, e))?;
        let text = response.body_mut().with_config().limit(MAX_ANSWER).read_to_string();
        text.map_err(|e| refused(site, e))
    })
}

pub(crate) fn get_json(
    site: &'static str,
    url: String,
    cancelled: Cancelled,
) -> Result<Value, Failure> {
    parse(site, &get_text(site, url, cancelled)?)
}

fn parse(site: &str, text: &str) -> Result<Value, Failure> {
    serde_json::from_str(text).map_err(|e| {
        Failure::new(FailureKind::Extractor, format!("{site} gave an unusual answer: {e}"))
    })
}

/// Finds out where a short link of a known site leads.
pub fn resolve(short: String, cancelled: Cancelled) -> Result<Link, Failure> {
    follow(short, &mut |url: &str| {
        let url = url.to_owned();
        unless(cancelled, move || {
            let answer = agent(&url, 0).get(&url).call().map_err(|e| refused("the site", e))?;
            let redirects = answer.status().is_redirection();
            let to = answer.headers().get("location").and_then(|to| to.to_str().ok());
            Ok(to.filter(|_| redirects).map(str::to_owned))
        })
    })
}

/// Gets a picture. `other`: from a site that is not known, which has to be on the Internet.
pub fn picture(
    sites: &Sites,
    url: &str,
    other: bool,
    cancelled: Cancelled,
) -> Result<Vec<u8>, Failure> {
    let test = sites.pictures.as_ref().is_some_and(|origin| url.starts_with(origin.as_str()));
    let host = url.strip_prefix("https://").map(|rest| {
        rest.split(['/', '?', '#', ':']).next().unwrap_or_default().to_ascii_lowercase()
    });
    let known = host.as_deref().is_some_and(|host| {
        PICTURES.iter().any(|d| {
            host.strip_suffix(d).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
    });
    if !(test || known || (other && host.is_some())) {
        return Err(Failure::new(FailureKind::Unavailable, "the picture is somewhere else"));
    }
    let url = url.to_owned();
    unless(cancelled, move || {
        if !(test || known) {
            check_site(&url)?;
        }
        let mut answer = agent(&url, 0).get(&url).call().map_err(|e| refused("the site", e))?;
        if answer.status() != StatusCode::OK {
            return Err(Failure::new(FailureKind::Unavailable, "there is no picture"));
        }
        let body = answer.body_mut().with_config().limit(MAX_PICTURE).read_to_vec();
        body.map_err(|e| refused("the site", e))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_only_come_from_known_places() {
        let get = |url: &str, other| picture(&Sites::default(), url, other, &|| false);
        for (url, other) in [
            ("http://i.ytimg.com/x.jpg", false),
            ("https://evil.test/i.ytimg.com", false),
            ("https://notytimg.com/x.jpg", false),
            ("https://i.ytimg.com@evil.test/x.jpg", false),
            ("https://127.0.0.1/x.jpg", true),
            ("http://127.0.0.1/x.jpg", true),
        ] {
            assert_eq!(get(url, other).unwrap_err().kind, FailureKind::Unavailable, "{url}");
        }
    }

    #[test]
    fn a_request_can_be_given_up() {
        let result = unless(&|| true, || Ok(()));
        assert_eq!(result.unwrap_err().kind, FailureKind::Cancelled);
    }
}
