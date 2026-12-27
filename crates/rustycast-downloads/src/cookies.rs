//! The cookies with which yt-dlp uses an account. They are worth as much as a password: only those
//! of the known sites are stored, only their owner can read them, and no error quotes them.
//!
//! yt-dlp rewrites the file that it is given, because cookies are renewed. So each run gets its own
//! [`CookieCopy`] with the cookies of one site, which can flow back with [`CookieCopy::keep`].

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::tools::{gone_already, is_folder};

/// The largest file that is accepted.
pub const MAX_SIZE: usize = 1 << 20;
/// yt-dlp refuses a file that does not start like this.
const HEADER: &str = "# Netscape HTTP Cookie File\n";
/// Marks a cookie that scripts of the page cannot read. Such a line is not a comment.
const HTTP_ONLY: &str = "#HttpOnly_";
/// The latest time that is stored: the end of the year 9999. Python reads a time as a floating
/// point number, which changes very large ones.
const LATEST: i64 = 253_402_300_799;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Site {
    Youtube,
    Soundcloud,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SiteCookies {
    pub site: Site,
    /// There is a session cookie that has not expired.
    pub logged_in: bool,
    /// When the session cookie expires, in seconds since 1970, if it does.
    pub expires_at: Option<i64>,
}

/// Why a file is not accepted. Never holds anything from the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CookieError {
    #[error("the file is larger than 1 MB")]
    TooLarge,
    #[error("this is not a cookies.txt file")]
    Format,
    #[error("the file has no cookies of YouTube or SoundCloud")]
    Empty,
}

#[derive(Debug, thiserror::Error)]
pub enum CookieFailure {
    #[error(transparent)]
    Invalid(#[from] CookieError),
    #[error("{0}")]
    Io(#[from] io::Error),
}

impl Site {
    const ALL: [Self; 2] = [Self::Youtube, Self::Soundcloud];

    fn domain(self) -> &'static str {
        match self {
            Self::Youtube => "youtube.com",
            Self::Soundcloud => "soundcloud.com",
        }
    }

    /// The name of the cookie that holds the session of somebody who is logged in.
    ///
    /// For YouTube it is `LOGIN_INFO`, which YouTube clears when the session ends, while other
    /// cookies of the account stay. yt-dlp requires it too, and also a cookie of the kind
    /// `SAPISID`, which is not looked for here.
    fn session(self) -> &'static str {
        match self {
            Self::Youtube => "LOGIN_INFO",
            Self::Soundcloud => "oauth_token",
        }
    }
}

/// One line of a file.
struct Cookie<'a> {
    http_only: bool,
    domain: &'a str,
    path: &'a str,
    secure: &'a str,
    /// Zero: when the session ends.
    expires: i64,
    name: &'a str,
    value: &'a str,
}

impl<'a> Cookie<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (http_only, line) = match line.strip_prefix(HTTP_ONLY) {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let flag = |text: &str| matches!(text, "TRUE" | "FALSE");
        let mut fields = line.split('\t');
        let mut next = || fields.next().filter(|f| !f.chars().any(char::is_control));
        let domain = next().filter(|d| !misleading(d))?;
        // Whether subdomains are included is written again from the domain.
        next().filter(|f| flag(f))?;
        let path = next()?;
        let secure = next().filter(|f| flag(f))?;
        let expires = seconds(next()?)?;
        let (name, value) = (next()?, next()?);
        let cookie = Self { http_only, domain, path, secure, expires, name, value };
        fields.next().is_none().then_some(cookie)
    }

    fn site(&self) -> Option<Site> {
        let domain = self.domain.strip_prefix('.').unwrap_or(self.domain).to_ascii_lowercase();
        Site::ALL.into_iter().find(|site| {
            domain.strip_suffix(site.domain()).is_some_and(|s| s.is_empty() || s.ends_with('.'))
        })
    }

    fn is_session_of(&self, site: Site) -> bool {
        self.site() == Some(site) && self.name == site.session()
    }

    fn live(&self, now: i64) -> bool {
        self.expires == 0 || self.expires > now
    }

    /// The line as yt-dlp accepts it. It skips a line with a negative time, or in older versions
    /// with decimals, and gives up on a file in which the second field does not fit the domain.
    /// Both times it shows the line.
    fn write(&self, to: &mut String) {
        let Self { domain, path, secure, expires, name, value, .. } = self;
        let http_only = if self.http_only { HTTP_ONLY } else { "" };
        let subdomains = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
        to.push_str(&format!(
            "{http_only}{domain}\t{subdomains}\t{path}\t{secure}\t{expires}\t{name}\t{value}\n"
        ));
    }
}

/// Whether a domain seems to be of a known site, but holds what can mean another thing to yt-dlp,
/// like a second mark or a comment. Odd domains of other sites do no harm: their lines are left out,
/// and a whole browser has some.
fn misleading(domain: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    let lower = domain.to_ascii_lowercase();
    !domain.bytes().all(plain) && Site::ALL.iter().any(|site| lower.ends_with(site.domain()))
}

/// A time in a file. Some programs write decimals, and nothing or -1 for a cookie that does not
/// expire. Times after [`LATEST`] become that.
fn seconds(text: &str) -> Option<i64> {
    if text.is_empty() {
        return Some(0);
    }
    let (whole, decimals) = match text.split_once('.') {
        Some((whole, decimals)) => (whole, Some(decimals)),
        None => (text, None),
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let good = digits(whole.strip_prefix('-').unwrap_or(whole)) && decimals.is_none_or(digits);
    good.then(|| match whole.strip_prefix('-') {
        Some(_) => 0,
        // Only digits: it fails if there are too many.
        None => whole.parse().map_or(LATEST, |n: i64| n.min(LATEST)),
    })
}

/// The cookies of the known sites. Every other line has to be a cookie, a comment or empty.
fn parse(text: &str) -> Result<Vec<Cookie<'_>>, CookieError> {
    let mut cookies = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || (line.starts_with('#') && !line.starts_with(HTTP_ONLY)) {
            continue;
        }
        let cookie = Cookie::parse(line).ok_or(CookieError::Format)?;
        if cookie.site().is_some() {
            cookies.push(cookie);
        }
    }
    Ok(cookies)
}

fn compose<'a>(cookies: impl IntoIterator<Item = &'a Cookie<'a>>) -> String {
    let mut text = HEADER.to_owned();
    for cookie in cookies {
        cookie.write(&mut text);
    }
    text
}

/// Makes what was renamed or deleted in the folder of a file last through a power cut, if that is
/// possible. The change is done already, so a failure must not be reported as if it were not.
fn sync_folder(file: &Path) {
    let folder = file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let _ = File::open(folder).and_then(|f| f.sync_all());
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn summary(cookies: &[Cookie<'_>]) -> Vec<SiteCookies> {
    let now = now();
    Site::ALL
        .into_iter()
        .filter(|&site| cookies.iter().any(|c| c.site() == Some(site)))
        .map(|site| {
            // The one that works longest says how long somebody stays logged in.
            let session = cookies
                .iter()
                .filter(|c| c.is_session_of(site))
                .max_by_key(|c| (c.live(now), if c.expires == 0 { i64::MAX } else { c.expires }));
            SiteCookies {
                site,
                logged_in: session.is_some_and(|c| c.live(now)),
                expires_at: session.map(|c| c.expires).filter(|&at| at != 0),
            }
        })
        .collect()
}

/// Makes a file that only its owner can read. Fails if something is there already, even a link.
fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// The stored cookies. Has no `Debug`, like [`CookieCopy`], so that they are not logged by mistake.
pub struct Cookies {
    path: PathBuf,
    /// Held while the file is changed.
    busy: Mutex<()>,
}

impl Cookies {
    pub fn new(path: PathBuf) -> Self {
        Self { path, busy: Mutex::new(()) }
    }

    /// Replaces the stored cookies with those of the known sites in this text.
    pub fn save(&self, text: &str) -> Result<Vec<SiteCookies>, CookieFailure> {
        if text.len() > MAX_SIZE {
            return Err(CookieError::TooLarge.into());
        }
        // Some editors put a byte order mark first.
        let cookies = parse(text.strip_prefix('\u{feff}').unwrap_or(text))?;
        if cookies.is_empty() {
            return Err(CookieError::Empty.into());
        }
        let _one = self.lock();
        self.replace(&compose(&cookies))?;
        Ok(summary(&cookies))
    }

    /// What is stored for each site. Empty if there is no file, or if it cannot be used.
    pub fn sites(&self) -> Vec<SiteCookies> {
        let text = self.read().ok().flatten().unwrap_or_default();
        parse(&text).map(|cookies| summary(&cookies)).unwrap_or_default()
    }

    pub fn remove(&self) -> io::Result<()> {
        let _one = self.lock();
        let file = gone_already(std::fs::remove_file(&self.path));
        file.and(gone_already(std::fs::remove_file(self.unfinished())))?;
        sync_folder(&self.path);
        Ok(())
    }

    /// A new file in `dir` with the cookies of one site, for one run of yt-dlp. `None` if there are
    /// none.
    pub fn copy_for(&self, site: Site, dir: &Path) -> io::Result<Option<CookieCopy<'_>>> {
        let Some(text) = self.read()? else { return Ok(None) };
        let cookies = parse(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let mut cookies = cookies.iter().filter(|c| c.site() == Some(site)).peekable();
        if cookies.peek().is_none() {
            return Ok(None);
        }
        let mut random = [0; 8];
        File::open("/dev/urandom")?.read_exact(&mut random)?;
        // yt-dlp runs in another folder.
        let name = format!("cookies-{:016x}.txt", u64::from_ne_bytes(random));
        let path = std::path::absolute(dir)?.join(name);
        let mut file = create(&path)?;
        // From here on, dropping it deletes the file.
        let original = Sha256::digest(&text).into();
        let copy = CookieCopy { path, original, site, from: self };
        file.write_all(compose(cookies).as_bytes())?;
        Ok(Some(copy))
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> io::Result<Option<String>> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Where the next version of the file is written.
    fn unfinished(&self) -> PathBuf {
        let mut path = self.path.clone().into_os_string();
        path.push(".new");
        path.into()
    }

    /// Writes the file completely or not at all. Only with the lock held.
    fn replace(&self, text: &str) -> io::Result<()> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let new = self.unfinished();
        // What a crash left.
        gone_already(std::fs::remove_file(&new))?;
        let done = create(&new)
            .and_then(|mut file| {
                file.write_all(text.as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&new, &self.path));
        if done.is_err() {
            let _ = std::fs::remove_file(&new);
        }
        done?;
        sync_folder(&self.path);
        Ok(())
    }
}

/// The cookies of one site for one run of yt-dlp. Dropping it deletes the file.
pub struct CookieCopy<'a> {
    path: PathBuf,
    /// SHA-256 of the stored file from which it was made.
    original: [u8; 32],
    site: Site,
    from: &'a Cookies,
}

impl CookieCopy<'_> {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether a text contains the value of one of these cookies, as it was or as yt-dlp has renewed
    /// it. Not for very short values: they are no secrets, and are in many texts by chance.
    pub(crate) fn quoted_in(&self, text: &str) -> bool {
        [self.from.read(), self.read()].into_iter().flatten().flatten().any(|file| {
            let values = file.lines().filter_map(Cookie::parse).map(|c| c.value);
            values.into_iter().any(|value| value.len() >= 8 && text.contains(value))
        })
    }

    /// Stores what yt-dlp has renewed in place of the cookies of this site. `false`, and nothing
    /// changes, if the stored file has changed since the copy was made, if the copy is no longer
    /// valid, or if it has lost the session.
    ///
    /// Only for a run of yt-dlp that ended by itself: one that was stopped may have left the file
    /// half written, and a cut at the end of a line cannot be told from a whole file.
    pub fn keep(self) -> io::Result<bool> {
        let _one = self.from.lock();
        let Some(current) = self.from.read()? else { return Ok(false) };
        if <[u8; 32]>::from(Sha256::digest(&current)) != self.original {
            return Ok(false);
        }
        let Some(renewed) = self.read()? else { return Ok(false) };
        // As yt-dlp writes it, from the start to the end of the last line.
        if !renewed.starts_with(HEADER) || !renewed.ends_with('\n') {
            return Ok(false);
        }
        let (Ok(old), Ok(new)) = (parse(&current), parse(&renewed)) else { return Ok(false) };
        let ours = |c: &&Cookie<'_>| c.site() == Some(self.site);
        let now = now();
        let logged_in = |cookies: &[Cookie<'_>]| {
            cookies.iter().any(|c| c.is_session_of(self.site) && c.live(now))
        };
        let lost = logged_in(&old) && !logged_in(&new);
        if lost || !new.iter().any(|c| ours(&c)) {
            return Ok(false);
        }
        let others = old.iter().filter(|c| !ours(c));
        self.from.replace(&compose(others.chain(new.iter().filter(ours))))?;
        Ok(true)
    }

    /// The copy as it is now, if it is still a file of text of a likely size.
    fn read(&self) -> io::Result<Option<String>> {
        let likely = |m: std::fs::Metadata| m.is_file() && m.len() <= 2 * MAX_SIZE as u64;
        match self.path.symlink_metadata().map(likely) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        match std::fs::read_to_string(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(None),
            text => text.map(Some),
        }
    }
}

impl Drop for CookieCopy<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Deletes the copies that a crash left in this folder: the files `cookies-*.txt`, and nothing
/// else. Links are not followed. For the start of the server, before there are new copies.
pub fn tidy(dir: &Path) {
    if !is_folder(dir) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    // All names first: the folder changes while its entries go away.
    let entries: Vec<_> = entries.flatten().collect();
    for entry in entries {
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        if name.starts_with(b"cookies-")
            && name.ends_with(b".txt")
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const FILE: &str = "# Netscape HTTP Cookie File\n\
        .youtube.com\tTRUE\t/\tTRUE\t4000000000\tLOGIN_INFO\tsecret-yt\n\
        #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tYSC\tsession\n\
        .google.com\tTRUE\t/\tTRUE\t4000000000\tSID\tsecret-google\n\
        .notyoutube.com\tTRUE\t/\tTRUE\t4000000000\tA\tother\n\
        soundcloud.com\tFALSE\t/\tTRUE\t4000000000\toauth_token\tsecret-sc\n";

    fn store() -> (tempfile::TempDir, Cookies) {
        let dir = tempfile::tempdir().unwrap();
        let cookies = Cookies::new(dir.path().join("cookies.txt"));
        (dir, cookies)
    }

    #[test]
    fn only_known_sites_are_kept_and_only_the_owner_can_read_them() {
        let (dir, c) = store();
        let sites = c.save(&FILE.replace('\n', "\r\n")).unwrap();
        assert_eq!(sites.len(), 2);
        assert!(sites.iter().all(|s| s.logged_in));
        assert_eq!(sites[0].expires_at, Some(4_000_000_000));
        let path = dir.path().join("cookies.txt");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("secret-yt") && text.contains("#HttpOnly_.youtube.com"));
        assert!(!text.contains("secret-google") && !text.contains("other"));
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn other_files_are_refused_and_change_nothing() {
        let (_dir, c) = store();
        c.save(FILE).unwrap();
        for bad in ["", "{\"cookies\": []}", "Cookie: a=b", ".youtube.com TRUE / TRUE 0 a b"] {
            assert!(matches!(c.save(bad), Err(CookieFailure::Invalid(_))), "{bad}");
        }
        let google = ".google.com\tTRUE\t/\tTRUE\t0\tSID\tx\n";
        assert!(matches!(c.save(google), Err(CookieFailure::Invalid(CookieError::Empty))));
        assert!(matches!(
            c.save(&"x".repeat(MAX_SIZE + 1)),
            Err(CookieFailure::Invalid(CookieError::TooLarge))
        ));
        assert_eq!(c.sites().len(), 2);
    }

    #[test]
    fn a_copy_holds_one_site_and_renews_it() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        let text = std::fs::read_to_string(copy.path()).unwrap();
        assert!(text.contains("secret-yt") && !text.contains("secret-sc"));
        std::fs::write(copy.path(), text.replace("secret-yt", "renewed")).unwrap();
        let path = copy.path().to_owned();
        assert!(copy.keep().unwrap());
        assert!(!path.exists());
        let all = std::fs::read_to_string(dir.path().join("cookies.txt")).unwrap();
        assert!(all.contains("renewed") && all.contains("secret-sc"));
    }

    #[test]
    fn new_cookies_are_not_replaced_by_an_old_copy() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        c.save(&FILE.replace("secret-yt", "uploaded")).unwrap();
        assert!(!copy.keep().unwrap());
        assert!(
            std::fs::read_to_string(dir.path().join("cookies.txt")).unwrap().contains("uploaded")
        );
    }

    fn line(domain: &str, expires: &str, name: &str, value: &str) -> String {
        let dot = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
        format!("{domain}\t{dot}\t/\tTRUE\t{expires}\t{name}\t{value}\n")
    }

    fn stored(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join("cookies.txt")).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn mode(path: &Path) -> u32 {
        path.metadata().unwrap().permissions().mode() & 0o777
    }

    fn youtube(logged_in: bool, expires_at: Option<i64>) -> Vec<SiteCookies> {
        vec![SiteCookies { site: Site::Youtube, logged_in, expires_at }]
    }

    #[test]
    fn the_session_cookie_tells_whether_and_how_long_somebody_is_logged_in() {
        let (_dir, c) = store();
        for (name, expires, logged_in, expires_at) in [
            ("LOGIN_INFO", "1000000000", false, Some(1_000_000_000)),
            ("LOGIN_INFO", "0", true, None),
            ("LOGIN_INFO", "-1", true, None),
            ("LOGIN_INFO", "4000000000.987", true, Some(4_000_000_000)),
            ("LOGIN_INFO", "", true, None),
            // It stays when YouTube ends the session.
            ("__Secure-3PSID", "4000000000", false, None),
            ("OTHER", "4000000000", false, None),
            ("oauth_token", "4000000000", false, None),
        ] {
            let saved = c.save(&line(".youtube.com", expires, name, "v")).unwrap();
            assert_eq!(saved, youtube(logged_in, expires_at), "{name} {expires}");
            assert_eq!(c.sites(), saved, "{name} {expires}");
        }
        // Of several, the one that works longest says how long.
        let two = line(".youtube.com", "1000000000", "LOGIN_INFO", "v")
            + &line("www.youtube.com", "4000000000", "LOGIN_INFO", "v");
        assert_eq!(c.save(&two).unwrap(), youtube(true, Some(4_000_000_000)));
    }

    #[test]
    fn what_is_saved_is_what_yt_dlp_reads() {
        let (dir, c) = store();
        // yt-dlp skips a line with -1, or decimals in older versions, and shows it in a warning.
        // It refuses a whole file, and shows the line, if the second field does not fit the dot.
        let text = ".youtube.com\tFALSE\t/\tTRUE\t4000000000.5\tLOGIN_INFO\ta b=\"é\"\n\
                    youtube.com\tTRUE\t/\tFALSE\t-1\tB\t\n";
        c.save(text).unwrap();
        assert_eq!(
            stored(&dir),
            "# Netscape HTTP Cookie File\n\
             .youtube.com\tTRUE\t/\tTRUE\t4000000000\tLOGIN_INFO\ta b=\"é\"\n\
             youtube.com\tFALSE\t/\tFALSE\t0\tB\t\n"
        );
    }

    #[test]
    fn an_empty_time_is_that_of_a_session_cookie() {
        let (dir, c) = store();
        c.save(&line(".youtube.com", "", "LOGIN_INFO", "v")).unwrap();
        assert!(stored(&dir).contains("\tTRUE\t0\tLOGIN_INFO\tv\n"));
    }

    #[test]
    fn a_very_late_time_is_cut_to_one_that_every_program_keeps() {
        let (dir, c) = store();
        for time in ["253402300800", "9007199254740993", "99999999999999999999.5"] {
            let saved = c.save(&line(".youtube.com", time, "LOGIN_INFO", "v")).unwrap();
            assert_eq!(saved, youtube(true, Some(253_402_300_799)), "{time}");
            assert!(stored(&dir).contains("\t253402300799\t"), "{time}");
        }
        let text = line(".youtube.com", "-99999999999999999999", "LOGIN_INFO", "v");
        assert_eq!(c.save(&text).unwrap(), youtube(true, None));
    }

    #[test]
    fn a_byte_order_mark_is_accepted() {
        let (dir, c) = store();
        c.save(&format!("\u{feff}{FILE}")).unwrap();
        assert!(stored(&dir).starts_with(HEADER));
        c.save(&format!("\u{feff}{}", line("youtube.com", "0", "a", "b"))).unwrap();
        assert!(stored(&dir).contains("youtube.com\tFALSE"));
    }

    #[test]
    fn only_the_domains_of_a_site_belong_to_it() {
        let (dir, c) = store();
        let mut text = String::new();
        for (i, domain) in [
            "youtube.com",
            "music.youtube.com",
            ".WWW.YouTube.COM",
            "#HttpOnly_accounts.youtube.com",
            "api-v2.soundcloud.com",
            "notyoutube.com",
            "youtube.com.evil.example",
            "youtube.co",
            "youtube.com.",
            "soundcloud.com.example",
            "xsoundcloud.com",
        ]
        .iter()
        .enumerate()
        {
            text += &line(domain, "0", "N", &format!("v{i}."));
        }
        c.save(&text).unwrap();
        let saved = stored(&dir);
        for i in 0..11 {
            assert_eq!(saved.contains(&format!("v{i}.")), i < 5, "{i}");
        }
        let copy = c.copy_for(Site::Soundcloud, dir.path()).unwrap().unwrap();
        let copied = std::fs::read_to_string(copy.path()).unwrap();
        assert!(copied.contains("v4.") && !copied.contains("v0."));
    }

    #[test]
    fn lines_that_are_not_cookies_are_refused_without_quoting_them() {
        let (dir, c) = store();
        for bad in [
            ".youtube.com\tyes\t/\tTRUE\t0\ta\tsecret",
            ".youtube.com\tTRUE\t/\ttrue\t0\ta\tsecret",
            ".youtube.com\tTRUE\t/\tTRUE\tsoon\ta\tsecret",
            ".youtube.com\tTRUE\t/\tTRUE\t1e9\ta\tsecret",
            ".youtube.com\tTRUE\t/\tTRUE\t1.\ta\tsecret",
            ".youtube.com\tTRUE\t/\tTRUE\t.5\ta\tsecret",
            ".youtube.com\tTRUE\t/\tTRUE\t0\ta",
            ".youtube.com\tTRUE\t/\tTRUE\t0\ta\tsecret\tmore",
            ".youtube.com\tTRUE\t/\tTRUE\t0\ta\tsec\0ret",
            ".youtube.com\tTRUE\t/\tTRUE\t0\ta\tsec\rret",
            ".youtube.com\tTRUE\t/\tTRUE\t0\ta\x1b\tsecret",
            "#HttpOnly_secret",
            // Each program takes one mark off, and then does not know what to make of the rest.
            "#HttpOnly_#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tn\tsecret",
            "#HttpOnly_#x.youtube.com\tTRUE\t/\tTRUE\t0\tn\tsecret",
            "$x.youtube.com\tTRUE\t/\tTRUE\t0\tn\tsecret",
            " .youtube.com\tTRUE\t/\tTRUE\t0\tn\tsecret",
            "x/.youtube.com\tTRUE\t/\tTRUE\t0\tn\tsecret",
            "bücher.YouTube.com\tFALSE\t/\tTRUE\t0\tn\tsecret",
            "[::1].soundcloud.com\tFALSE\t/\tTRUE\t0\tn\tsecret",
        ] {
            let e = c.save(&format!("{FILE}{bad}\n")).unwrap_err();
            assert!(matches!(e, CookieFailure::Invalid(CookieError::Format)), "{bad:?}");
            assert!(!format!("{e} {e:?}").contains("secret"), "{e:?}");
        }
        assert_eq!(names(dir.path()), [""; 0]);
    }

    #[test]
    fn odd_domains_of_other_sites_are_left_out() {
        let (dir, c) = store();
        // A whole browser has such cookies.
        let odd = ["[::1]", "müller.example", "#HttpOnly_#x.google.com", "a b"];
        let text: String = odd.iter().map(|d| line(d, "0", "n", "foreign")).collect();
        c.save(&(text.clone() + FILE)).unwrap();
        assert!(!stored(&dir).contains("foreign"));
        assert_eq!(c.sites().len(), 2);
        let e = c.save(&text).unwrap_err();
        assert!(matches!(e, CookieFailure::Invalid(CookieError::Empty)));
    }

    #[test]
    fn comments_and_empty_lines_are_left_out() {
        let (dir, c) = store();
        let text =
            format!("\n  \n# secret-comment\n{}\r\n\r\n", line("youtube.com", "0", "a", "b"));
        c.save(&text).unwrap();
        assert!(!stored(&dir).contains("secret-comment"));
        assert_eq!(stored(&dir).lines().count(), 2);
    }

    #[test]
    fn the_largest_file_is_accepted() {
        let (_dir, c) = store();
        let mut text = FILE.to_owned();
        text.push('#');
        text.push_str(&"x".repeat(MAX_SIZE - text.len()));
        assert_eq!(text.len(), 1 << 20);
        c.save(&text).unwrap();
    }

    #[test]
    fn a_missing_folder_is_made_for_the_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cookies::new(dir.path().join("a/b/cookies.txt"));
        assert!(c.sites().is_empty());
        assert!(c.copy_for(Site::Youtube, dir.path()).unwrap().is_none());
        c.remove().unwrap();
        c.save(FILE).unwrap();
        assert_eq!(mode(&dir.path().join("a")), 0o700);
        assert_eq!(mode(&dir.path().join("a/b")), 0o700);
    }

    #[test]
    fn what_a_crash_left_of_a_save_goes_away() {
        let (dir, c) = store();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::write(&elsewhere, "untouched").unwrap();
        let new = dir.path().join("cookies.txt.new");
        symlink(&elsewhere, &new).unwrap();
        c.save(FILE).unwrap();
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "untouched");
        assert_eq!(names(dir.path()), ["cookies.txt", "elsewhere"]);
        std::fs::write(&new, "old secret").unwrap();
        c.save(FILE).unwrap();
        assert_eq!(names(dir.path()), ["cookies.txt", "elsewhere"]);
        std::fs::write(&new, "old secret").unwrap();
        c.remove().unwrap();
        assert_eq!(names(dir.path()), ["elsewhere"]);
        assert!(c.sites().is_empty());
        c.remove().unwrap();
    }

    #[test]
    fn a_failed_save_leaves_nothing() {
        let (dir, c) = store();
        // A folder in the place of the file cannot be replaced.
        std::fs::create_dir_all(dir.path().join("cookies.txt/full")).unwrap();
        assert!(matches!(c.save(FILE), Err(CookieFailure::Io(_))));
        assert_eq!(names(dir.path()), ["cookies.txt"]);
    }

    #[test]
    fn what_is_done_counts_even_if_the_folder_cannot_be_synced() {
        let (dir, c) = store();
        // Files can be changed in it, but it cannot be opened.
        std::fs::set_permissions(dir.path(), Permissions::from_mode(0o300)).unwrap();
        let saved = c.save(FILE);
        let sites = c.sites().len();
        let removed = c.remove();
        std::fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
        assert_eq!((saved.unwrap().len(), sites), (2, 2));
        removed.unwrap();
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn copies_are_only_for_the_owner_and_leave_nothing() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copies = tempfile::tempdir().unwrap();
        let a = c.copy_for(Site::Youtube, copies.path()).unwrap().unwrap();
        let b = c.copy_for(Site::Youtube, copies.path()).unwrap().unwrap();
        assert_ne!(a.path(), b.path());
        for copy in [&a, &b] {
            assert!(copy.path().is_absolute());
            assert_eq!(mode(copy.path()), 0o600);
            let name = copy.path().file_name().unwrap().to_str().unwrap();
            let hex = name.strip_prefix("cookies-").unwrap().strip_suffix(".txt").unwrap();
            assert!(hex.len() == 16 && hex.bytes().all(|b| b"0123456789abcdef".contains(&b)));
            let text = std::fs::read_to_string(copy.path()).unwrap();
            assert!(text.starts_with("# Netscape HTTP Cookie File\n"));
        }
        drop(a);
        assert!(b.keep().unwrap());
        assert!(names(copies.path()).is_empty());
        assert_eq!(names(dir.path()), ["cookies.txt"]);
        assert_eq!(mode(&dir.path().join("cookies.txt")), 0o600);
    }

    #[test]
    fn there_is_no_copy_without_cookies_of_the_site() {
        let (dir, c) = store();
        c.save(&line("youtube.com", "0", "a", "b")).unwrap();
        assert!(c.copy_for(Site::Soundcloud, dir.path()).unwrap().is_none());
        assert_eq!(names(dir.path()), ["cookies.txt"]);
    }

    /// What happens to a copy, given its path and its text.
    type Spoil<'a> = &'a dyn Fn(&Path, String);

    #[test]
    fn a_copy_that_is_no_longer_good_changes_nothing() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let before = stored(&dir);
        let spoil: &[(&str, Spoil)] = &[
            ("not cookies", &|p, _| std::fs::write(p, "{}").unwrap()),
            ("empty", &|p, _| std::fs::write(p, "").unwrap()),
            ("not text", &|p, _| std::fs::write(p, [0xff, 0xfe]).unwrap()),
            ("huge", &|p, t| std::fs::write(p, t + &"#".repeat(3 * MAX_SIZE)).unwrap()),
            ("gone", &|p, _| std::fs::remove_file(p).unwrap()),
            ("a link", &|p, t| {
                let other = p.with_extension("other");
                std::fs::write(&other, t).unwrap();
                std::fs::remove_file(p).unwrap();
                symlink(&other, p).unwrap();
            }),
            ("logged out", &|p, t| {
                std::fs::write(p, t.replace("LOGIN_INFO", "OTHER")).unwrap();
            }),
            ("expired", &|p, t| std::fs::write(p, t.replace("4000000000", "1000000000")).unwrap()),
            ("cut in a value", &|p, t| {
                std::fs::write(p, &t[..t.find("secret-yt").unwrap() + 3]).unwrap();
            }),
            ("cut at the end of a value", &|p, t| std::fs::write(p, t.trim_end()).unwrap()),
            ("without its start", &|p, t| {
                std::fs::write(p, t.strip_prefix(HEADER).unwrap()).unwrap();
            }),
            ("another site", &|p, _| {
                let other = line("soundcloud.com", "0", "oauth_token", "x");
                std::fs::write(p, HEADER.to_owned() + &other).unwrap();
            }),
        ];
        for (what, spoil) in spoil {
            let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
            let text = std::fs::read_to_string(copy.path()).unwrap();
            spoil(copy.path(), text);
            assert!(!copy.keep().unwrap(), "{what}");
            assert_eq!(stored(&dir), before, "{what}");
        }
        assert!(names(dir.path()).iter().all(|n| !n.ends_with(".txt") || n == "cookies.txt"));
    }

    #[test]
    fn a_copy_renews_cookies_only_of_its_site() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        // As yt-dlp writes it, with what other sites have set meanwhile.
        let renewed = "# Netscape HTTP Cookie File\n\
            # This file is generated by yt-dlp.  Do not edit.\n\n"
            .to_owned()
            + &line(".youtube.com", "4100000000", "LOGIN_INFO", "renewed")
            + &line(".google.com", "0", "SID", "new-google")
            + &line(".soundcloud.com", "0", "oauth_token", "planted");
        std::fs::write(copy.path(), renewed).unwrap();
        assert!(copy.keep().unwrap());
        let all = stored(&dir);
        assert!(all.contains("renewed") && all.contains("secret-sc") && !all.contains("YSC"));
        assert!(!all.contains("new-google") && !all.contains("planted"));
        assert_eq!(c.sites()[0].expires_at, Some(4_100_000_000));
    }

    #[test]
    fn a_copy_as_yt_dlp_saves_it_is_kept() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        // Without the mark of HttpOnly, with 0 for session cookies, and with what it has collected.
        let saved = "# Netscape HTTP Cookie File\n\
            # This file is generated by yt-dlp.  Do not edit.\n\n"
            .to_owned()
            + &line(".youtube.com", "4000000000", "LOGIN_INFO", "secret-yt")
            + &line(".youtube.com", "0", "YSC", "session")
            + &line(".google.com", "4000000000", "SID", "new-google")
            + &line("accounts.google.com", "0", "LSID", "new-account");
        std::fs::write(copy.path(), saved).unwrap();
        assert!(copy.keep().unwrap());
        let all = stored(&dir);
        assert!(all.contains("\t0\tYSC\tsession\n") && all.contains("secret-sc"));
        assert!(!all.contains("google") && !all.contains("new-account"));
        assert_eq!(c.sites()[0], youtube(true, Some(4_000_000_000))[0]);
    }

    #[test]
    fn removed_cookies_do_not_come_back() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        c.remove().unwrap();
        assert!(!copy.keep().unwrap());
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn cookies_without_a_session_are_renewed_too() {
        let (dir, c) = store();
        c.save(&line("youtube.com", "0", "PREF", "old")).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        let renewed = HEADER.to_owned() + &line("youtube.com", "0", "PREF", "new");
        std::fs::write(copy.path(), renewed).unwrap();
        assert!(copy.keep().unwrap());
        assert!(stored(&dir).contains("new"));
    }

    #[test]
    fn tidying_deletes_left_copies_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let copies = dir.path().join("copies");
        std::fs::create_dir(&copies).unwrap();
        let kept = ["cookies.txt", "cookies.txt.new", "cookies-1.txt.bak", "my-cookies-1.txt"];
        for name in kept.iter().chain(&["cookies-0123456789abcdef.txt", "cookies-.txt"]) {
            std::fs::write(copies.join(name), "x").unwrap();
        }
        std::fs::create_dir(copies.join("cookies-folder.txt")).unwrap();
        std::fs::write(copies.join("cookies-folder.txt/cookies-in.txt"), "x").unwrap();
        std::fs::write(dir.path().join("cookies-outside.txt"), "x").unwrap();
        symlink(dir.path().join("cookies-outside.txt"), copies.join("cookies-link.txt")).unwrap();
        symlink(&copies, dir.path().join("linked")).unwrap();

        let all = names(&copies);
        tidy(&dir.path().join("linked"));
        tidy(&dir.path().join("missing"));
        assert_eq!(names(&copies), all);

        tidy(&copies);
        let mut left = kept.to_vec();
        left.extend(["cookies-folder.txt", "cookies-link.txt"]);
        left.sort_unstable();
        assert_eq!(names(&copies), left);
        assert!(dir.path().join("cookies-outside.txt").exists());
        assert!(copies.join("cookies-folder.txt/cookies-in.txt").exists());
    }
}
