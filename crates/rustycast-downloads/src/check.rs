//! Finds out whether tools work before they are used.

use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use rustix::io::Errno;

use crate::ToolError;
use crate::cookies::CookieCopy;
use crate::memory::YOUTUBE;
use crate::process::{Cancelled, Limits, ProcessError, command, run, stopping};
use crate::tools::{Tool, Toolbox, is_program};

/// The first video of YouTube, which has always been there.
const VIDEO: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
pub(crate) const QUICK: Limits =
    Limits { total: Duration::from_secs(60), silence: Duration::from_secs(60) };
const ONLINE: Limits =
    Limits { total: Duration::from_secs(180), silence: Duration::from_secs(120) };
/// What yt-dlp writes, in lower case, when YouTube does not accept the cookies, and whether that
/// counts even if it goes on and succeeds.
const REFUSED: [(&str, bool); 4] = [
    ("login details are needed", true),
    ("cookies are no longer valid", true),
    // YouTube says this about the private list of somebody who is not logged in.
    ("the playlist does not exist", false),
    ("login required", false),
];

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

/// yt-dlp goes on when QuickJS ends, and only tells the number of the signal that ended it.
/// The same signals as for [`ProcessError::Killed`].
pub(crate) fn quickjs_ended(stderr: &str, cancelled: Cancelled) -> Option<ToolError> {
    let signals = ["(returncode: -9)", "(returncode: -15)"];
    let ended = |l: &str| l.contains("QuickJS") && signals.iter().any(|signal| l.contains(signal));
    stderr.lines().any(ended).then(|| {
        if stopping(cancelled) {
            ToolError::Cancelled
        } else {
            ToolError::Memory("the system stopped QuickJS".into())
        }
    })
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

/// Fails if nothing can be written where the tools run. They would fail too, and not always say why.
fn writable(home: &Path) -> std::io::Result<()> {
    let probe = home.join("probe");
    let mut file = std::fs::File::create(&probe)?;
    let done = file.write_all(&[1; 64 << 10]).and_then(|()| file.sync_all());
    done.and(std::fs::remove_file(&probe))
}

/// What the failure of a program in a check means, once it is known that its folder can be written.
fn verdict(program: &Path, e: ProcessError) -> ToolError {
    let damaged = match &e {
        ProcessError::Failed { stderr, .. } => {
            let full = ["No space left on device", "Disk quota exceeded", "Disc quota exceeded"];
            if full.iter().any(|text| stderr.contains(text)) {
                return ToolError::DiskFull;
            }
            true
        }
        // Not a program for this platform, or not a whole one.
        ProcessError::Start(why) => match why.kind() {
            ErrorKind::NotFound => true,
            // Otherwise the folder does not allow programs.
            ErrorKind::PermissionDenied => !is_program(program),
            _ => why.raw_os_error() == Some(Errno::NOEXEC.raw_os_error()),
        },
        _ => false,
    };
    if damaged { ToolError::Test(e.to_string()) } else { e.into() }
}

/// Whether a tool works at all. Only an error that [is damage](ToolError::is_damage) speaks against
/// the tool.
pub fn basic(tool: Tool, tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError> {
    writable(&tools.home)?;
    let quick = |program: &Path, c: Command| {
        run(c, QUICK, &tools.memory, cancelled, &mut |_| {}).map_err(|e| verdict(program, e))
    };
    match tool {
        Tool::YtDlp => {
            let mut c = yt_dlp(tools);
            c.arg("--version");
            if quick(&tools.yt_dlp, c)?.stdout.trim().is_empty() {
                return Err(ToolError::Test("yt-dlp does not tell its version".into()));
            }
        }
        Tool::Ffmpeg => {
            let mut c = command(&tools.ffprobe, &tools.home);
            c.arg("-version");
            quick(&tools.ffprobe, c)?;
            let out = tools.home.join("tone.opus");
            let mut c = command(&tools.ffmpeg, &tools.home);
            c.args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"]);
            c.args(["-c:a", "libopus"]).arg(&out);
            let done = quick(&tools.ffmpeg, c);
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
            let done = quick(&tools.quickjs, c);
            let _ = std::fs::remove_file(&script);
            if done?.stdout.trim() != "42" {
                return Err(ToolError::Test("QuickJS does not calculate correctly".into()));
            }
        }
    }
    Ok(())
}

/// Whether yt-dlp says that it cannot read the cookies. It quotes them then.
fn unreadable(message: &str) -> bool {
    message.contains("cookies file") || message.contains("cookie file entry")
}

const NOT_READ: &str = "yt-dlp could not read the cookies";

/// What to say instead of a message of a run with `--cookies`, if it could show some of them.
fn instead_of(message: &str, cookies: &CookieCopy) -> Option<&'static str> {
    /// Longer than any message of yt-dlp that is worth showing. Only the end of a very long line
    /// is kept, which may be part of a quoted cookie without the words before it.
    const LONGEST: usize = 2000;
    if unreadable(&message.to_ascii_lowercase()) {
        Some(NOT_READ)
    } else if message.len() > LONGEST {
        Some("yt-dlp failed with a message that is too long to show")
    } else if cookies.quoted_in(message) {
        Some("yt-dlp failed with a message that quotes the cookies")
    } else {
        None
    }
}

/// The error of a run of yt-dlp with `--cookies`, safe to show and to log. When yt-dlp cannot read
/// the file it quotes lines of it, with their values; such a message is replaced. Every run with
/// cookies has to report its errors through this.
pub fn failed_with_cookies(error: ProcessError, cookies: &CookieCopy) -> ToolError {
    if matches!(error, ProcessError::Failed { .. })
        && let Some(message) = instead_of(&error.to_string(), cookies)
    {
        return ToolError::Test(message.into());
    }
    error.into()
}

/// Whether YouTube accepts the cookies: only somebody who is logged in has this list. An error says
/// nothing about them, and never quotes yt-dlp.
pub fn youtube_login(
    tools: &Toolbox,
    cookies: &CookieCopy,
    cancelled: Cancelled,
) -> Result<bool, ToolError> {
    let mut c = yt_dlp(tools);
    c.arg("--cookies").arg(cookies.path());
    c.args(["--flat-playlist", "--playlist-items", "1", "--simulate", "--", ":ytwatchlater"]);
    let (succeeded, stderr) = match run(c, ONLINE, &tools.memory, cancelled, &mut |_| {}) {
        Ok(out) => (true, out.stderr),
        Err(ProcessError::Failed { stderr, .. }) => (false, stderr),
        Err(e) => return Err(e.into()),
    };
    // All of it: more can follow after the reason.
    let stderr = stderr.to_ascii_lowercase();
    if REFUSED.iter().any(|(text, always)| (*always || !succeeded) && stderr.contains(text)) {
        Ok(false)
    } else if succeeded {
        Ok(true)
    } else if unreadable(&stderr) {
        Err(ToolError::Test(NOT_READ.into()))
    } else {
        Err(ToolError::Test("yt-dlp failed, but not because YouTube refused the cookies".into()))
    }
}

/// Reads the formats of a video, with the cookies of YouTube if there are some. Can also fail
/// because of the address of this server. With [`ToolError::Memory`], nothing is known about
/// YouTube. No error quotes the cookies.
pub fn youtube(
    tools: &Toolbox,
    cookies: Option<&CookieCopy>,
    cancelled: Cancelled,
) -> Result<(), ToolError> {
    tools.memory.need(YOUTUBE, cancelled)?;
    let mut c = yt_dlp(tools);
    if let Some(copy) = cookies {
        c.arg("--cookies").arg(copy.path());
    }
    c.args(["--simulate", "-f", "bestaudio", "--print", "%(acodec)s", "--", VIDEO]);
    let out = run(c, ONLINE, &tools.memory, cancelled, &mut |_| {}).map_err(|e| match e {
        ProcessError::Killed => ToolError::Memory("the system stopped yt-dlp".into()),
        ProcessError::Failed { ref stderr, .. } => {
            quickjs_ended(stderr, cancelled).unwrap_or_else(|| match cookies {
                Some(copy) => failed_with_cookies(e, copy),
                None => e.into(),
            })
        }
        e => e.into(),
    })?;
    if let Some(e) = quickjs_ended(&out.stderr, cancelled) {
        return Err(e);
    }
    if let Some(line) = out.stderr.lines().find(|line| without_quickjs(line)) {
        let line = cookies.and_then(|copy| instead_of(line, copy)).unwrap_or(line);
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
    use crate::cookies::{Cookies, Site};
    use crate::fake::QUICKJS_KILLED;

    #[test]
    fn quickjs_can_be_ended_by_a_shutdown() {
        for signal in ["-9", "-15"] {
            let text = QUICKJS_KILLED.replace("-9", signal);
            let ended = |cancelled| quickjs_ended(&text, cancelled).unwrap().code();
            assert_eq!((ended(&|| true), ended(&|| false)), ("cancelled", "memory"));
        }
        assert!(quickjs_ended(&QUICKJS_KILLED.replace("-9", "1"), &|| true).is_none());
    }

    #[test]
    fn no_message_quotes_the_cookies() {
        let dir = tempfile::tempdir().unwrap();
        let cookies = Cookies::new(dir.path().join("cookies.txt"));
        let line = |value| format!(".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\t{value}\n");
        cookies.save(&(line("old-value") + &line("no").replace("LOGIN_INFO", "PREF"))).unwrap();
        let copy = cookies.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        let failed = |stderr: &str| {
            let e = ProcessError::Failed { code: Some(1), stderr: stderr.into() };
            match failed_with_cookies(e, &copy) {
                ToolError::Test(message) => message,
                e => panic!("{e:?}"),
            }
        };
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
        // Whatever it is about. Very short values are in many messages by chance.
        std::fs::write(copy.path(), line("new-value")).unwrap();
        for value in ["old-value", "new-value"] {
            let message = failed(&format!("ERROR: HTTP Error 400 for {value}\n"));
            assert_eq!(message, "yt-dlp failed with a message that quotes the cookies");
        }
        assert_eq!(failed("ERROR: no video\n"), "ERROR: no video");
        let e = failed_with_cookies(ProcessError::Cancelled, &copy);
        assert!(matches!(e, ToolError::Cancelled));
    }
}
