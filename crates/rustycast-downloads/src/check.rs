//! Finds out whether tools work before they are used.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::ToolError;
use crate::process::{Cancelled, Limits, command, run};
use crate::tools::{Tool, Toolbox};

/// The first video of YouTube, which has always been there.
const VIDEO: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
const QUICK: Limits = Limits { total: Duration::from_secs(60), silence: Duration::from_secs(60) };
const ONLINE: Limits =
    Limits { total: Duration::from_secs(180), silence: Duration::from_secs(120) };

/// Whether yt-dlp says in this line that it went on without QuickJS. These are only warnings for
/// it. See also `deploy/linux/check-tools.sh`.
fn without_quickjs(line: &str) -> bool {
    let unsolved =
        line.split_once("Error solving ").is_some_and(|(_, rest)| rest.contains("challenge"));
    unsolved
        || [
            "Signature solving failed",
            "n challenge solving failed",
            "No supported JavaScript runtime",
        ]
        .iter()
        .any(|warning| line.contains(warning))
}

/// yt-dlp with everything turned off that could load foreign code or settings.
pub fn yt_dlp(tools: &Toolbox) -> Command {
    let mut c = command(&tools.yt_dlp, &tools.home);
    c.args(["--ignore-config", "--no-plugin-dirs", "--no-remote-components", "--no-js-runtimes"]);
    let mut engine = std::ffi::OsString::from("quickjs:");
    engine.push(&tools.quickjs);
    c.arg("--js-runtimes").arg(engine);
    c.arg("--ffmpeg-location").arg(tools.ffmpeg.parent().unwrap_or(&tools.home));
    c.args(["--no-cache-dir", "--no-progress", "--socket-timeout", "30"]);
    c
}

pub fn basic(tool: Tool, tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError> {
    let quick = |c: Command| run(c, QUICK, cancelled, &mut |_| {});
    match tool {
        Tool::YtDlp => {
            let mut c = yt_dlp(tools);
            c.arg("--version");
            if quick(c)?.stdout.trim().is_empty() {
                return Err(ToolError::Test("yt-dlp does not tell its version".into()));
            }
        }
        Tool::Ffmpeg => {
            let mut c = command(&tools.ffprobe, &tools.home);
            c.arg("-version");
            quick(c)?;
            let out = tools.home.join("tone.opus");
            let mut c = command(&tools.ffmpeg, &tools.home);
            c.args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"]);
            c.args(["-c:a", "libopus"]).arg(&out);
            let done = quick(c);
            let size = std::fs::metadata(&out).map_or(0, |m| m.len());
            let _ = std::fs::remove_file(&out);
            done?;
            if size == 0 {
                return Err(ToolError::Test("FFmpeg does not convert audio".into()));
            }
        }
        Tool::Quickjs => {
            let script = tools.home.join("test.js");
            std::fs::write(&script, "console.log(6 * 7)")?;
            let mut c = command(&tools.quickjs, &tools.home);
            c.arg(&script);
            let done = quick(c);
            let _ = std::fs::remove_file(&script);
            if done?.stdout.trim() != "42" {
                return Err(ToolError::Test("QuickJS does not calculate correctly".into()));
            }
        }
    }
    Ok(())
}

/// Whether YouTube accepts the cookies: only somebody who is logged in has this list.
pub fn youtube_login(
    tools: &Toolbox,
    cookies: &Path,
    cancelled: Cancelled,
) -> Result<(), ToolError> {
    let mut c = yt_dlp(tools);
    c.arg("--cookies").arg(cookies);
    c.args(["--flat-playlist", "--playlist-items", "1", "--simulate", "--", ":ytwatchlater"]);
    run(c, ONLINE, cancelled, &mut |_| {})?;
    Ok(())
}

/// Reads the formats of a video. Can also fail because of the address of this server.
pub fn youtube(tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError> {
    let mut c = yt_dlp(tools);
    c.args(["--simulate", "-f", "bestaudio", "--print", "%(acodec)s", "--", VIDEO]);
    let out = run(c, ONLINE, cancelled, &mut |_| {})?;
    if let Some(line) = out.stderr.lines().find(|line| without_quickjs(line)) {
        return Err(ToolError::Test(format!("yt-dlp could not use QuickJS: {line}")));
    }
    if out.stdout.trim().is_empty() {
        return Err(ToolError::Test("YouTube offers no audio".into()));
    }
    Ok(())
}
