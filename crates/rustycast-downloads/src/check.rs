//! Finds out whether tools work before they are used.

use std::process::Command;
use std::time::Duration;

use crate::ToolError;
use crate::cookies::CookieCopy;
use crate::process::{Cancelled, Limits, ProcessError, command, run};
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

/// The error of a run of yt-dlp with `--cookies`, safe to show and to log. When yt-dlp cannot read
/// the file it quotes lines of it, with their values; such a message is replaced. Every run with
/// cookies has to report its errors through this.
pub fn failed_with_cookies(error: ProcessError) -> ToolError {
    /// Longer than any message of yt-dlp that is worth showing. Only the end of a very long line
    /// is kept, which may be part of a quoted cookie without the words before it.
    const LONGEST: usize = 2000;
    if matches!(error, ProcessError::Failed { .. }) {
        let line = error.to_string().to_ascii_lowercase();
        if line.contains("cookies file") || line.contains("cookie file entry") {
            return ToolError::Test("yt-dlp could not read the cookies".into());
        }
        if line.len() > LONGEST {
            let message = "yt-dlp failed with a message that is too long to show";
            return ToolError::Test(message.into());
        }
    }
    error.into()
}

/// Whether YouTube accepts the cookies: only somebody who is logged in has this list.
pub fn youtube_login(
    tools: &Toolbox,
    cookies: &CookieCopy,
    cancelled: Cancelled,
) -> Result<(), ToolError> {
    let mut c = yt_dlp(tools);
    c.arg("--cookies").arg(cookies.path());
    c.args(["--flat-playlist", "--playlist-items", "1", "--simulate", "--", ":ytwatchlater"]);
    run(c, ONLINE, cancelled, &mut |_| {}).map_err(failed_with_cookies)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(stderr: &str) -> String {
        let e = ProcessError::Failed { code: Some(1), stderr: stderr.into() };
        match failed_with_cookies(e) {
            ToolError::Test(message) => message,
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn no_message_quotes_the_cookies() {
        for line in [
            "http.cookiejar.LoadError: invalid Netscape format cookies file '/x': 'a\\tsecret'",
            "WARNING: skipping cookie file entry due to invalid length 6: 'a\\tsecret'",
            "ERROR: Cookies File must be Netscape formatted: secret",
        ] {
            assert_eq!(failed(&format!("first\n{line}\n")), "yt-dlp could not read the cookies");
        }
        // The end of a line that was too long to be kept whole, so without its start. It may have
        // nothing to do with cookies.
        let long = failed(&format!("first\n{}\n", "secret".repeat(1000)));
        assert_eq!(long, "yt-dlp failed with a message that is too long to show");
        assert_eq!(failed("secret cookies file\nERROR: login required\n"), "ERROR: login required");
        let e = failed_with_cookies(ProcessError::Cancelled);
        assert!(matches!(e, ToolError::Cancelled));
    }
}
