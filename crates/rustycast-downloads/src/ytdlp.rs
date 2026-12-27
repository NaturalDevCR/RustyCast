//! Reads lists and downloads songs with yt-dlp.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

use crate::check::{failed_with_cookies, quickjs_ended, yt_dlp};
use crate::cookies::CookieCopy;
use crate::failure::{Failure, FailureKind, classify, tidy};
use crate::link::Source;
use crate::memory::YOUTUBE;
use crate::process::{Cancelled, Limits, ProcessError, run};
use crate::song::{LONGEST, Listing, MOST, Song, from_address, split};
use crate::split::{Chapter, announced};
use crate::tools::Toolbox;

const READ: Limits = Limits { total: Duration::from_secs(300), silence: Duration::from_secs(120) };
const DOWNLOAD: Limits =
    Limits { total: Duration::from_secs(2 * 3600), silence: Duration::from_secs(180) };
/// What is asked about a song, one object of JSON in a line.
const FIELDS: &str = "%(.{id,url,webpage_url,original_url,title,track,artists,artist,album,genre,genres,release_year,duration,channel,uploader,live_status,thumbnail,thumbnails,playlist_title,playlist_count,chapters,description})j";
/// Longest description that is kept, in characters. YouTube allows 5000.
const LONGEST_TEXT: usize = 50_000;
/// Before the lines that yt-dlp writes while it downloads. One can follow another without the end of
/// a line between them.
const INFO: &str = "rustycast-info ";
const PROGRESS: &str = "rustycast-progress ";

/// What every run needs.
#[derive(Clone, Copy)]
pub struct Session<'a> {
    pub tools: &'a Toolbox,
    pub cookies: Option<&'a CookieCopy<'a>>,
    pub cancelled: Cancelled<'a>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Info {
    id: Option<String>,
    url: Option<String>,
    webpage_url: Option<String>,
    original_url: Option<String>,
    title: Option<String>,
    track: Option<String>,
    artists: Option<Vec<String>>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    genres: Option<Vec<String>>,
    release_year: Option<i32>,
    duration: Option<f64>,
    channel: Option<String>,
    uploader: Option<String>,
    live_status: Option<String>,
    thumbnail: Option<String>,
    thumbnails: Option<Vec<Thumbnail>>,
    playlist_title: Option<String>,
    playlist_count: Option<usize>,
    chapters: Option<Vec<Mark>>,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Mark {
    start_time: Option<f64>,
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Thumbnail {
    url: Option<String>,
}

fn clean(text: Option<String>) -> Option<String> {
    let text: String =
        text?.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
    let text = text.trim();
    (!text.is_empty() && text != "NA").then(|| text.to_owned())
}

/// All artists, without those that the title names already: `Song (feat. Guest)`.
fn join(artists: Vec<String>, title: &str) -> String {
    let title = title.to_lowercase();
    let guests = title.find("feat").or_else(|| title.find("ft.")).map_or("", |at| &title[at..]);
    let mut kept: Vec<String> = Vec::new();
    for (i, artist) in artists.into_iter().filter_map(|a| clean(Some(a))).enumerate() {
        if i == 0 || !(guests.contains(&artist.to_lowercase()) || kept.contains(&artist)) {
            kept.push(artist);
        }
    }
    kept.join(", ")
}

impl Info {
    fn is_live(&self) -> bool {
        matches!(self.live_status.as_deref(), Some("is_live" | "is_upcoming" | "post_live"))
    }

    /// What the site says about songs within this one: chapters, and the description.
    fn take_parts(&mut self) -> (Vec<Chapter>, String) {
        let marks = self.chapters.take().unwrap_or_default().into_iter();
        let chapters = marks.filter_map(|m| {
            let start = m.start_time.filter(|s| s.is_finite() && *s >= 0.0)?;
            Some(Chapter { start, title: clean(m.title).unwrap_or_default() })
        });
        let text = self.description.take().unwrap_or_default();
        (chapters.collect(), text.chars().take(LONGEST_TEXT).collect())
    }

    fn song(self, source: Source) -> Option<Song> {
        let page = [self.webpage_url, self.url, self.original_url].into_iter().flatten();
        let url =
            page.into_iter().find(|u| u.starts_with("https://") || u.starts_with("http://"))?;
        let artists = self.artists.or_else(|| self.artist.map(|a| vec![a])).unwrap_or_default();
        let channel = clean(self.uploader).or_else(|| clean(self.channel)).unwrap_or_default();
        let (artist, title, exact) = match (clean(self.track), &artists[..]) {
            (Some(title), [_, ..]) => (join(artists, &title), title, true),
            _ => match clean(self.title) {
                Some(name) => {
                    let (artist, title) = split(&name, &channel);
                    (artist, title, false)
                }
                None => (String::new(), from_address(&url), false),
            },
        };
        let pictures = self.thumbnails.unwrap_or_default();
        let last = pictures.into_iter().rev().find_map(|p| p.url);
        // Two other sites can use the same one.
        let id = clean(self.id).filter(|_| source != Source::Other).unwrap_or_else(|| url.clone());
        Some(Song {
            source,
            id,
            url,
            title,
            artist,
            album: clean(self.album).unwrap_or_default(),
            genre: clean(self.genre)
                .or_else(|| self.genres?.into_iter().find_map(|g| clean(Some(g))))
                .unwrap_or_default(),
            year: self.release_year.filter(|y| (1000..=9999).contains(y)),
            duration: self.duration.filter(|d| d.is_finite() && *d > 0.0),
            artwork: self.thumbnail.or(last),
            exact,
            parts: 0,
        })
    }
}

/// What a failed run means, without anything of the cookies.
fn failed(session: &Session, e: ProcessError, folders: &[&Path]) -> Failure {
    let ProcessError::Failed { stderr, .. } = &e else {
        return match session.cookies {
            Some(copy) => failed_with_cookies(e, copy).into(),
            None => crate::ToolError::from(e).into(),
        };
    };
    if let Some(e) = quickjs_ended(stderr, session.cancelled) {
        return e.into();
    }
    let kind = classify(stderr);
    let errors = stderr.lines().rev().find(|l| l.starts_with("ERROR"));
    let message = errors.map_or_else(|| e.to_string(), str::to_owned);
    let message = match session.cookies {
        Some(copy) => {
            let e = ProcessError::Failed { code: None, stderr: message };
            match failed_with_cookies(e, copy) {
                crate::ToolError::Test(message) => message,
                e => e.to_string(),
            }
        }
        None => message,
    };
    Failure::new(kind, tidy(&message, folders))
}

impl Session<'_> {
    fn command(&self) -> Command {
        let mut c = yt_dlp(self.tools);
        if let Some(copy) = self.cookies {
            c.arg("--cookies").arg(copy.path());
        }
        c
    }
}

/// Reads a link: one song, or all of an album or playlist. Nothing is downloaded.
pub fn read(session: &Session, source: Source, url: &str) -> Result<Listing, Failure> {
    let most = (MOST + 1).to_string();
    // Its programs are only needed for the addresses of the sound, and take much memory.
    let mut c = session.command();
    c.args(["--extractor-args", "youtube:player_skip=js", "--ignore-no-formats-error"]);
    c.args(["--flat-playlist", "--no-playlist", "--playlist-end", &most, "--print", FIELDS]);
    c.arg("--").arg(url);
    let out = run(c, READ, &session.tools.memory, session.cancelled, &mut |_| {});
    let out = out.map_err(|e| failed(session, e, &[&session.tools.home]))?;
    listing(source, &out.stdout)
}

/// Looks for videos on YouTube, the best first.
pub fn search(session: &Session, words: &str, count: usize) -> Result<Listing, Failure> {
    // Whatever somebody types stays behind this, so it can be neither an option nor an address.
    let found = read(session, Source::Youtube, &format!("ytsearch{count}:{words}"))?;
    Ok(Listing { title: String::new(), total: None, ..found })
}

fn listing(source: Source, text: &str) -> Result<Listing, Failure> {
    let mut list = Listing::default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for line in &lines {
        let mut info: Info = serde_json::from_str(line).map_err(|e| {
            Failure::new(FailureKind::Extractor, format!("yt-dlp gave an unusual answer: {e}"))
        })?;
        list.total = list.total.or(info.playlist_count);
        if list.title.is_empty() {
            list.title = clean(info.playlist_title.take()).unwrap_or_default();
        }
        if list.songs.len() == MOST {
            break;
        }
        if info.is_live() || info.duration.is_some_and(|d| d > LONGEST) {
            list.left_out += 1;
        } else {
            let (chapters, description) = info.take_parts();
            let parts = announced(&chapters, &description, info.duration.unwrap_or(0.0));
            list.songs.extend(info.song(source).map(|song| Song { parts, ..song }));
        }
    }
    list.total = Some(list.total.unwrap_or(0).max(lines.len()));
    list.cut = lines.len() > MOST;
    Ok(list)
}

/// A song on the disk, as the site offers it.
#[derive(Debug)]
pub struct Downloaded {
    pub file: PathBuf,
    /// What the site says about it.
    pub song: Song,
    /// Songs within it, if it is a long recording.
    pub chapters: Vec<Chapter>,
    pub description: String,
}

/// The value after a mark in a line, which can come after something else.
fn after<'a>(line: &'a str, mark: &str) -> Option<&'a str> {
    line.rfind(mark).map(|at| &line[at + mark.len()..])
}

/// How much is there already, from 0 to 1.
fn progress(line: &str) -> Option<f64> {
    let mut numbers = after(line, PROGRESS)?.split_whitespace().map(|n| n.parse::<f64>().ok());
    let done = numbers.next()??;
    let total = numbers.next().flatten().or_else(|| numbers.next().flatten())?;
    (total > 0.0).then(|| (done / total).clamp(0.0, 1.0))
}

/// Downloads the best sound of a song into an empty folder. `aac`: rather than another one that may
/// be better, because that is what is wanted in the end.
pub fn download(
    session: &Session,
    source: Source,
    url: &str,
    folder: &Path,
    aac: bool,
    on_progress: &mut dyn FnMut(f64),
) -> Result<Downloaded, Failure> {
    if source == Source::Youtube {
        session.tools.memory.need(YOUTUBE, session.cancelled)?;
    }
    let mut c = session.command();
    let formats = if aac { "ba[acodec^=mp4a]/ba/b" } else { "ba/b" };
    c.args(["-f", formats, "--no-playlist", "--playlist-items", "1", "--fixup", "never"]);
    c.args(["--no-part", "--no-mtime", "--max-filesize", "4G", "--no-simulate"]);
    let longest = LONGEST as u64;
    c.arg("--match-filter")
        .arg(format!("!is_live & live_status!=?is_upcoming & duration<=?{longest}"));
    c.args(["--newline", "--progress", "--progress-template"]).arg(format!(
        "download:{PROGRESS}%(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s"
    ));
    c.arg("--print").arg(format!("before_dl:{INFO}{FIELDS}"));
    // `%` has a meaning in the name.
    let place = folder.to_string_lossy().replace('%', "%%");
    c.arg("-o").arg(format!("{place}/audio.%(ext)s")).arg("--").arg(url);
    let mut info: Option<Info> = None;
    let mut on_line = |line: &str| {
        if let Some(text) = after(line, INFO) {
            // Something can follow in the same line.
            let mut values = serde_json::Deserializer::from_str(text).into_iter::<Info>();
            info = values.next().and_then(Result::ok).or(info.take());
        } else if let Some(done) = progress(line) {
            on_progress(done);
        }
    };
    let done = run(c, DOWNLOAD, &session.tools.memory, session.cancelled, &mut on_line);
    let out = done.map_err(|e| failed(session, e, &[folder, &session.tools.home]))?;
    let Some(file) = only_file(folder)? else {
        if let Some(e) = quickjs_ended(&out.stderr, session.cancelled) {
            return Err(e.into());
        }
        // It says so as if nothing was wrong.
        let why = "it is a live stream, longer than 4 hours or larger than 4 GB";
        return Err(Failure::new(FailureKind::TooLong, why));
    };
    let (chapters, description) = info.as_mut().map(Info::take_parts).unwrap_or_default();
    let song = info.and_then(|i| i.song(source)).ok_or_else(|| {
        Failure::new(FailureKind::Extractor, "yt-dlp said nothing about the song")
    })?;
    Ok(Downloaded { file, song, chapters, description })
}

fn only_file(folder: &Path) -> std::io::Result<Option<PathBuf>> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let audio = name.as_encoded_bytes().starts_with(b"audio.");
        if audio && entry.file_type()?.is_file() && entry.metadata()?.len() > 0 {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_read_from_glued_lines() {
        for (line, done) in [
            ("rustycast-progress 50 200 NA", Some(0.25)),
            ("rustycast-progress 50 NA 100.0", Some(0.5)),
            ("rustycast-progress 1 4 NArustycast-progress 4 4 NA", Some(1.0)),
            ("rustycast-progress 300 200 NA", Some(1.0)),
            ("rustycast-progress NA NA NA", None),
            ("rustycast-progress 5 NA NA", None),
            ("[download] 100%", None),
        ] {
            assert_eq!(progress(line), done, "{line}");
        }
    }

    #[test]
    fn songs_within_a_recording_are_counted() {
        let text = r#"{"id": "a", "url": "https://www.youtube.com/watch?v=a", "title": "Album", "duration": 600, "chapters": [{"start_time": 0.0, "end_time": 200.0, "title": "One"}, {"start_time": 200.0, "end_time": 600.0, "title": "Two"}], "description": "Text"}
{"id": "b", "url": "https://www.youtube.com/watch?v=b", "title": "Album", "duration": 600, "chapters": null, "description": "All songs:\n0:00 One\n2:00 Two\n4:00 Three\n"}
{"id": "c", "url": "https://www.youtube.com/watch?v=c", "title": "Song", "duration": 200, "description": "Out at 9:00"}
"#;
        let list = listing(Source::Youtube, text).unwrap();
        assert_eq!(list.songs.iter().map(|s| s.parts).collect::<Vec<_>>(), [2, 3, 0]);
    }

    #[test]
    fn what_yt_dlp_says_becomes_songs() {
        // As written by version 2026.12.12.
        let text = r#"{"id": "4D7u5KF7SP8", "title": "Get Lucky (feat. Pharrell Williams and Nile Rodgers)", "track": "Get Lucky (feat. Pharrell Williams and Nile Rodgers)", "artists": ["Daft Punk", "Pharrell Williams", "Nile Rodgers"], "album": "Random Access Memories", "release_year": 2013, "duration": 370, "channel": "Daft Punk", "live_status": "not_live", "webpage_url": "https://www.youtube.com/watch?v=4D7u5KF7SP8"}
{"id": "fOT0BUpITw8", "url": "https://www.youtube.com/watch?v=fOT0BUpITw8", "title": "BELLAKEO (Video Oficial) - Peso Pluma, Anitta", "duration": 235, "channel": "Peso Pluma", "uploader": "Peso Pluma", "playlist_title": "Popular", "playlist_count": 182}
{"id": "x", "url": "https://www.youtube.com/watch?v=x", "title": "Radio", "live_status": "is_live"}
{"id": "y", "url": "https://www.youtube.com/watch?v=y", "title": "Ten hours", "duration": 36000}
"#;
        let list = listing(Source::Youtube, text).unwrap();
        assert_eq!((&list.title[..], list.left_out, list.total), ("Popular", 2, Some(182)));
        let [lucky, bellakeo] = &list.songs[..] else { panic!("{list:?}") };
        assert_eq!((&lucky.artist[..], lucky.year, lucky.exact), ("Daft Punk", Some(2013), true));
        assert_eq!((&bellakeo.artist[..], &bellakeo.title[..]), ("Peso Pluma, Anitta", "BELLAKEO"));
        assert!(!bellakeo.exact);

        let text = r#"{"id": "47127625", "url": "https://soundcloud.com/the-concept-band/gimme-twice-mastered", "album": "The Royal Concept EP", "playlist_title": "The Royal Concept EP", "playlist_count": 6}
{"id": "47127625", "title": "The Royal Concept - Gimme Twice", "track": "The Royal Concept - Gimme Twice", "duration": 205.193, "uploader": "the-concept-band", "webpage_url": "https://soundcloud.com/the-concept-band/gimme-twice-mastered", "genres": ["Alternative Pop"]}
"#;
        let list = listing(Source::Soundcloud, text).unwrap();
        assert_eq!(
            (&list.songs[0].title[..], &list.songs[0].artist[..]),
            ("Gimme twice mastered", "")
        );
        let song = &list.songs[1];
        assert_eq!(
            (&song.artist[..], &song.title[..], &song.genre[..]),
            ("The Royal Concept", "Gimme Twice", "Alternative Pop")
        );
        assert_eq!(listing(Source::Other, "no json").unwrap_err().kind, FailureKind::Extractor);
    }
}
