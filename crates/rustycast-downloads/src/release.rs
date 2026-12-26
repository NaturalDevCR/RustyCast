//! Releases on GitHub.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::ToolError;
use crate::process::Cancelled;

const MAX_SIZE: u64 = 400 << 20;

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// In hexadecimal, lower case.
    pub sha256: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub published_at: i64,
    pub assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    published_at: jiff::Timestamp,
    assets: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

fn is_safe(url: &str) -> bool {
    url.starts_with("https://")
}

/// A request that starts with HTTPS is never redirected to anything else.
fn agent(url: &str, seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(is_safe(url))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_redirects(3)
        .build()
        .new_agent()
}

fn failed(e: impl std::fmt::Display) -> ToolError {
    ToolError::Download(e.to_string())
}

/// Versions become names of folders.
fn is_version(v: &str) -> bool {
    (1..=40).contains(&v.len())
        && !v.starts_with('.')
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

/// `release` is a path like `yt-dlp/yt-dlp/releases/latest`.
pub fn latest(origin: &str, release: &str) -> Result<Release, ToolError> {
    let url = format!("{origin}/repos/{release}");
    let mut response = agent(&url, 30)
        .get(&url)
        .header("accept", "application/vnd.github+json")
        .call()
        .map_err(failed)?;
    let text = response.body_mut().with_config().limit(8 << 20).read_to_string().map_err(failed)?;
    parse(origin, &text)
}

fn parse(origin: &str, text: &str) -> Result<Release, ToolError> {
    let answer: Answer = serde_json::from_str(text).map_err(failed)?;
    // FFmpeg replaces the same release again and again.
    let version = if answer.tag_name == "latest" {
        answer.published_at.strftime("%Y-%m-%d").to_string()
    } else {
        answer.tag_name
    };
    if !is_version(&version) {
        return Err(failed("the version has an unusual name"));
    }
    let assets = answer
        .assets
        .into_iter()
        .filter_map(|f| {
            // Without a checksum, a file cannot be trusted.
            let sha256 = f.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
            if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            if is_safe(origin) && !is_safe(&f.browser_download_url) {
                return None;
            }
            Some(Asset { name: f.name, size: f.size, sha256, url: f.browser_download_url })
        })
        .collect();
    Ok(Release { version, published_at: answer.published_at.as_second(), assets })
}

/// Downloads a file and compares it with its checksum. `to` appears only when both agree; until
/// then the content is in a file beside it. Leaves nothing behind if that fails.
pub fn fetch(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ToolError> {
    // What an earlier attempt left must not be taken for the result of this one.
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_file(to);
    let result = fetch_inner(asset, &part, cancelled, progress)
        .and_then(|()| Ok(std::fs::rename(&part, to)?));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn fetch_inner(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ToolError> {
    if asset.size > MAX_SIZE {
        return Err(failed("the file is too large"));
    }
    if cancelled() {
        return Err(ToolError::Cancelled);
    }
    let mut response = agent(&asset.url, 3600).get(&asset.url).call().map_err(failed)?;
    // One byte more than announced shows that something is wrong.
    let mut body = response.body_mut().as_reader().take(asset.size + 1);
    let mut file = std::fs::File::create(to)?;
    let (mut hash, mut done, mut buffer) = (Sha256::new(), 0, vec![0; 64 << 10]);
    loop {
        if cancelled() {
            return Err(ToolError::Cancelled);
        }
        let n = body.read(&mut buffer).map_err(failed)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > asset.size {
            return Err(ToolError::Checksum);
        }
        file.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        progress(done, asset.size);
    }
    file.sync_all()?;
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if done == asset.size && sum == asset.sha256 { Ok(()) } else { Err(ToolError::Checksum) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(files: &[(&str, Option<&str>, &str)]) -> String {
        let assets: Vec<_> = files
            .iter()
            .map(|(name, digest, url)| {
                serde_json::json!({
                    "name": name, "size": 1, "digest": digest, "browser_download_url": url,
                })
            })
            .collect();
        serde_json::json!({
            "tag_name": "1.0", "published_at": "2026-12-12T00:00:00Z", "assets": assets,
        })
        .to_string()
    }

    fn names(origin: &str, text: &str) -> Vec<String> {
        parse(origin, text).unwrap().assets.into_iter().map(|a| a.name).collect()
    }

    #[test]
    fn files_without_a_whole_checksum_are_left_out() {
        let good = format!("sha256:{}", "AB".repeat(32));
        let other = format!("sha512:{}", "ab".repeat(32));
        let short = format!("sha256:{}", "ab".repeat(31));
        let letters = format!("sha256:{}", "xy".repeat(32));
        let url = "https://example.invalid/f";
        let text = release(&[
            ("good", Some(&good), url),
            ("none", None, url),
            ("empty", Some("sha256:"), url),
            ("other", Some(&other), url),
            ("short", Some(&short), url),
            ("letters", Some(&letters), url),
        ]);
        let release = parse("https://api.github.com", &text).unwrap();
        assert_eq!(release.assets.len(), 1);
        assert_eq!(release.assets[0].sha256, "ab".repeat(32));
    }

    #[test]
    fn a_safe_origin_does_not_lead_to_unsafe_files() {
        let sum = format!("sha256:{}", "ab".repeat(32));
        let text = release(&[
            ("safe", Some(&sum), "https://example.invalid/safe"),
            ("open", Some(&sum), "http://example.invalid/open"),
        ]);
        assert_eq!(names("https://api.github.com", &text), ["safe"]);
        assert_eq!(names("http://127.0.0.1:1", &text), ["safe", "open"]);
    }
}
