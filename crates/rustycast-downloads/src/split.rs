//! Finds the songs in a long recording: by chapters, by a list of times, by silence or by a fixed
//! interval. Knows nothing about files.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Seconds between two values of the levels of a recording.
pub const STEP: f64 = 0.1;
/// Shortest part, in seconds.
pub const SHORTEST: f64 = 5.0;
/// Most parts of a recording.
pub const MOST: usize = 300;
/// Longest part that silence can leave without somebody having a look, in seconds. A longer one
/// probably lacks a cut.
pub const DOUBTFUL: f64 = 20.0 * 60.0;

/// Where something begins, in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
}

/// How to find the parts of a recording.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schema(as = SplitMethod)]
pub enum Method {
    /// The first that finds something: chapters, the times in the description, silence.
    #[default]
    Auto,
    Chapters,
    /// Lines with a time and a name.
    Tracklist {
        /// Without it, the description of the recording is used.
        #[serde(default)]
        text: Option<String>,
    },
    Silence {
        /// How much quieter than the whole recording it has to be, in LU.
        #[schema(minimum = -60, maximum = -15)]
        threshold: f64,
        /// How long it has to last, in seconds.
        #[schema(minimum = 0.3, maximum = 10)]
        length: f64,
        /// Shortest song, in seconds.
        #[schema(minimum = 5, maximum = 1800)]
        song: f64,
    },
    Interval {
        /// Length of each part.
        #[schema(minimum = 10, maximum = 7200)]
        seconds: f64,
        /// Cut at the quietest moment up to this many seconds away. 0: exactly.
        #[serde(default)]
        #[schema(minimum = 0, maximum = 30)]
        around: f64,
    },
}

/// Usually right for albums.
const SILENCE: Method = Method::Silence { threshold: -35.0, length: 1.5, song: 60.0 };

impl Method {
    /// Whether all numbers are within their limits.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Auto | Self::Chapters => true,
            Self::Tracklist { text } => text.as_ref().is_none_or(|t| t.len() <= 100_000),
            Self::Silence { threshold, length, song } => {
                (-60.0..=-15.0).contains(threshold)
                    && (0.3..=10.0).contains(length)
                    && (5.0..=1800.0).contains(song)
            }
            Self::Interval { seconds, around } => {
                (10.0..=7200.0).contains(seconds) && (0.0..=30.0).contains(around)
            }
        }
    }
}

/// What is known about a recording.
#[derive(Clone, Copy, Debug, Default)]
pub struct Recording<'a> {
    pub duration: f64,
    pub chapters: &'a [Chapter],
    pub description: &'a str,
    /// Loudness of every [`STEP`], in LUFS as in [`level`].
    pub levels: &'a [u8],
    /// Of the whole recording. `None` if it is practically silent.
    pub loudness: Option<f64>,
}

/// A part as it was found. Together they cover the whole recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub start: f64,
    pub end: f64,
    pub name: Option<String>,
    /// `false` for what comes before the first name.
    pub wanted: bool,
}

/// Why a method gives nothing to work with.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("fewer than two parts were found")]
    Few,
    #[error("more than 300 parts were found")]
    Many,
    #[error("line {0} is not later than the one before")]
    Order(usize),
    #[error("the time in line {0} is after the end of the recording")]
    After(usize),
    #[error("the part of line {0} is shorter than 5 seconds")]
    Short(usize),
}

/// Loudness behind a value of the levels, in LUFS.
pub fn level(value: u8) -> f64 {
    f64::from(value) / 2.0 - 100.0
}

/// The value for a loudness in LUFS.
pub fn value(lufs: f64) -> u8 {
    ((lufs + 100.0) * 2.0).round().clamp(0.0, 255.0) as u8
}

/// Looks for the parts. Gives them with the method that found them, which is another one for `Auto`.
pub fn detect(r: &Recording, method: &Method) -> Result<(Method, Vec<Found>), Problem> {
    if *method != Method::Auto {
        return Ok((method.clone(), with(r, method)?));
    }
    for method in [Method::Chapters, Method::Tracklist { text: None }, SILENCE] {
        if let Ok(found) = with(r, &method) {
            return Ok((method, found));
        }
    }
    Err(Problem::Few)
}

fn with(r: &Recording, method: &Method) -> Result<Vec<Found>, Problem> {
    let found = match method {
        Method::Auto => return detect(r, method).map(|(_, found)| found),
        Method::Chapters => chapters(r),
        Method::Tracklist { text } => tracklist(r, text.as_deref().unwrap_or(r.description))?,
        Method::Silence { threshold, length, song } => silence(r, *threshold, *length, *song),
        Method::Interval { seconds, around } => interval(r, *seconds, *around),
    };
    match found.len() {
        0 | 1 => Err(Problem::Few),
        n if n > MOST => Err(Problem::Many),
        _ => Ok(found),
    }
}

/// How many songs the site of a recording names, by chapters or by times in the description.
pub fn announced(chapters: &[Chapter], description: &str, duration: f64) -> usize {
    let r = Recording { duration, chapters, description, ..Recording::default() };
    let found =
        with(&r, &Method::Chapters).or_else(|_| with(&r, &Method::Tracklist { text: None }));
    found.map_or(0, |parts| parts.iter().filter(|p| p.wanted).count())
}

/// Whether the parts can be cut without anybody having a look at them.
pub fn is_clear(method: &Method, found: &[Found]) -> bool {
    !matches!(method, Method::Silence { .. }) || found.iter().all(|p| p.end - p.start <= DOUBTFUL)
}

/// The parts that begin at these times. What comes before the first one has no name, unless it is
/// so short that it belongs to it.
fn from_starts(starts: Vec<(f64, String)>, duration: f64) -> Vec<Found> {
    let mut parts: Vec<Found> = Vec::with_capacity(starts.len() + 1);
    for (start, name) in starts {
        let start = match parts.last_mut() {
            Some(before) => {
                before.end = start;
                start
            }
            None if start > SHORTEST => {
                parts.push(Found { start: 0.0, end: start, name: None, wanted: false });
                start
            }
            None => 0.0,
        };
        let name = Some(name).filter(|n| !n.is_empty());
        parts.push(Found { start, end: duration, name, wanted: true });
    }
    parts
}

fn chapters(r: &Recording) -> Vec<Found> {
    let mut starts: Vec<(f64, String)> = Vec::new();
    for c in r.chapters {
        let far = starts.last().is_none_or(|(before, _)| c.start - before >= SHORTEST);
        if c.start.is_finite() && c.start >= 0.0 && far && r.duration - c.start >= SHORTEST {
            starts.push((c.start, c.title.trim().to_owned()));
        }
    }
    // One chapter over everything is none.
    if starts.len() < 2 { Vec::new() } else { from_starts(starts, r.duration) }
}

/// Reads `m:ss`, `mm:ss` or `h:mm:ss` at the beginning. Gives the seconds and what follows.
fn time(text: &str) -> Option<(f64, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit() && c != ':').unwrap_or(text.len());
    let (time, rest) = text.split_at(end);
    // `12:30h` or `3:45am` are times of the day, and `1:23.5` is something else.
    if rest.starts_with(|c: char| c.is_alphanumeric() || c == '.' || c == ',') {
        return None;
    }
    let numbers: Vec<&str> = time.split(':').collect();
    let (hours, minutes, seconds) = match numbers[..] {
        [m, s] => ("0", m, s),
        [h, m, s] if m.len() == 2 => (h, m, s),
        _ => return None,
    };
    let long = numbers.len() == 3;
    if seconds.len() != 2 || minutes.is_empty() || minutes.len() > 3 || hours.len() > 2 {
        return None;
    }
    let number = |text: &str| text.parse::<u32>().ok();
    let (h, m, s) = (number(hours)?, number(minutes)?, number(seconds)?);
    (s < 60 && !(long && m > 59)).then(|| (f64::from(h * 3600 + m * 60 + s), rest))
}

const DASHES: [char; 5] = ['-', '–', '—', '―', '~'];

fn is_filler(c: char) -> bool {
    c.is_whitespace() || DASHES.contains(&c) || matches!(c, '|' | ':' | '•' | '·' | '→' | '►' | '▶')
}

fn bracket(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '【' => Some('】'),
        _ => None,
    }
}

/// A time in front, with or without brackets, and what follows.
fn time_in_front(text: &str) -> Option<(f64, &str)> {
    let open = text.chars().next()?;
    match bracket(open) {
        Some(close) => {
            let (at, rest) = time(text[open.len_utf8()..].trim_start())?;
            // The end of the part can be in the same brackets.
            let inside = rest.find(close)?;
            let between = rest[..inside].trim_matches(is_filler);
            let whole = between.is_empty() || time(between).is_some_and(|(_, r)| r.is_empty());
            whole.then(|| (at, &rest[inside + close.len_utf8()..]))
        }
        None => time(text),
    }
}

/// A time at the end, and what comes before it.
fn time_at_the_end(text: &str) -> Option<(f64, &str)> {
    let bare = text.trim_end_matches([')', ']', '】']);
    let start = bare
        .rfind(|c: char| !c.is_ascii_digit() && c != ':')
        .map_or(0, |i| i + bare[i..].chars().next().map_or(1, char::len_utf8));
    let (at, _) = time(&bare[start..])?;
    let before = &bare[..start];
    let last = before.chars().next_back()?;
    (last.is_whitespace() || bracket(last).is_some() || is_filler(last))
        .then(|| (at, before.trim_end_matches(|c| bracket(c).is_some() || is_filler(c))))
}

/// The length of a number in front, like `1.`, `02)`, `#3` or `4 -`, with the space after it.
/// `place`: only this one counts if nothing but a dash follows, because `22 - Song` can be a name.
fn number_in_front(text: &str, place: Option<usize>) -> usize {
    let hash = text.starts_with('#');
    let rest = &text[usize::from(hash)..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return 0;
    }
    let after = &rest[digits..];
    let mark = after.starts_with(['.', ')', ':']);
    let tail = &after[usize::from(mark)..];
    let name = tail.trim_start();
    let end = |rest: &str| text.len() - rest.len();
    if name.is_empty() || name.len() == tail.len() {
        // `7.5` and `99Luftballons` are names, and a number alone is one too.
        return 0;
    }
    if mark || hash {
        return end(name.trim_start_matches(is_filler));
    }
    let is_place = place.is_some() && rest[..digits].parse().ok() == place;
    if is_place && name.starts_with(DASHES) { end(name.trim_start_matches(is_filler)) } else { 0 }
}

/// Time and name of a line, if it has a time in front or at the end.
fn line(text: &str) -> Option<(f64, String)> {
    let text = text.trim().trim_start_matches(|c: char| {
        !c.is_alphanumeric() && c != '#' && bracket(c).is_none() && c != '"' && c != '\''
    });
    // `1. 0:00 Song`
    let numbered = &text[number_in_front(text, None)..];
    let front = time_in_front(text).or_else(|| time_in_front(numbered)).or_else(|| {
        // `01 0:00 Song`
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        time_in_front(text[digits..].strip_prefix(' ')?.trim_start())
    });
    let (at, name) = match front {
        Some((at, rest)) => {
            let rest = rest.trim_start_matches(is_filler);
            // The end of the part: `0:00 - 3:45 Song`
            let rest = time_in_front(rest).map_or(rest, |(_, rest)| rest);
            (at, rest.trim_start_matches(is_filler))
        }
        None => time_at_the_end(text)?,
    };
    Some((at, name.trim_end_matches(is_filler).trim().to_owned()))
}

fn tracklist(r: &Recording, text: &str) -> Result<Vec<Found>, Problem> {
    let mut starts: Vec<(f64, String)> = Vec::new();
    let mut last_line = 0;
    for (i, text) in text.lines().enumerate() {
        let Some((at, name)) = line(text) else { continue };
        if at >= r.duration {
            return Err(Problem::After(i + 1));
        }
        if let Some((before, _)) = starts.last() {
            if at <= *before {
                return Err(Problem::Order(i + 1));
            }
            if at - before < SHORTEST {
                return Err(Problem::Short(last_line));
            }
        }
        if r.duration - at < SHORTEST {
            return Err(Problem::Short(i + 1));
        }
        starts.push((at, name));
        last_line = i + 1;
        if starts.len() > MOST {
            return Err(Problem::Many);
        }
    }
    // The time of a single line is something else.
    if starts.len() < 2 { Ok(Vec::new()) } else { Ok(from_starts(starts, r.duration)) }
}

/// Parts without names between cuts.
fn from_cuts(mut cuts: Vec<f64>, duration: f64) -> Vec<Found> {
    cuts.sort_by(f64::total_cmp);
    let starts = std::iter::once(0.0).chain(cuts.iter().copied());
    let ends = cuts.iter().copied().chain(std::iter::once(duration));
    starts.zip(ends).map(|(start, end)| Found { start, end, name: None, wanted: true }).collect()
}

fn silence(r: &Recording, threshold: f64, length: f64, song: f64) -> Vec<Found> {
    let Some(loudness) = r.loudness else { return Vec::new() };
    let limit = loudness + threshold;
    let mut quiet: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (i, v) in r.levels.iter().enumerate() {
        match (level(*v) < limit, start) {
            (true, None) => start = Some(i),
            (false, Some(from)) => {
                quiet.push((from, i));
                start = None;
            }
            _ => {}
        }
    }
    // One that lasts until the end was not added, and one from the beginning cuts nothing either.
    quiet.retain(|(from, to)| *from > 0 && (to - from) as f64 * STEP >= length - STEP / 2.0);
    quiet.sort_by_key(|(from, to)| std::cmp::Reverse(to - from));
    let mut cuts: Vec<f64> = Vec::new();
    for (from, to) in quiet {
        let at = (from + to) as f64 * STEP / 2.0;
        let before = cuts.iter().copied().filter(|c| *c < at).fold(0.0, f64::max);
        let after = cuts.iter().copied().filter(|c| *c > at).fold(r.duration, f64::min);
        if at - before >= song && after - at >= song {
            cuts.push(at);
        }
    }
    from_cuts(cuts, r.duration)
}

fn interval(r: &Recording, seconds: f64, around: f64) -> Vec<Found> {
    let around = around.min(seconds / 4.0);
    let mut cuts = Vec::new();
    let mut at = seconds;
    // What is left over is only a part of its own if it is long enough.
    while r.duration - at >= (seconds / 2.0).max(SHORTEST) && cuts.len() <= MOST {
        cuts.push(quietest(r.levels, at, around));
        at += seconds;
    }
    from_cuts(cuts, r.duration)
}

/// The middle of the quietest third of a second near a moment, the nearest one if there are several.
fn quietest(levels: &[u8], at: f64, around: f64) -> f64 {
    let index = |t: f64| ((t / STEP).round() as usize).min(levels.len());
    let (from, to) = (index((at - around).max(0.0)), index(at + around));
    if around < STEP || to < from + 3 {
        return at;
    }
    let best = levels[from..to]
        .windows(3)
        .enumerate()
        .map(|(i, w)| {
            let middle = (from + i) as f64 * STEP + 1.5 * STEP;
            (w.iter().map(|v| u32::from(*v)).sum::<u32>(), middle)
        })
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| (a.1 - at).abs().total_cmp(&(b.1 - at).abs())));
    best.map_or(at, |(_, middle)| middle)
}

/// Artist and title of a part, from its name if it has one. `number`: its place, from 1.
pub fn named(name: Option<&str>, number: usize, artist: &str, title: &str) -> (String, String) {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let Some(name) = name else {
        return (artist.to_owned(), format!("{title} {number}").trim().to_owned());
    };
    let name = &name[number_in_front(name, Some(number))..];
    crate::song::split(name, artist)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(duration: f64) -> Recording<'static> {
        Recording { duration, ..Recording::default() }
    }

    fn times(found: &[Found]) -> Vec<(f64, f64)> {
        found.iter().map(|p| (p.start, p.end)).collect()
    }

    /// Loudness and seconds of each piece.
    fn curve(pieces: &[(f64, f64)]) -> Vec<u8> {
        let piece = |(lufs, seconds): &(f64, f64)| vec![value(*lufs); (seconds / STEP) as usize];
        pieces.iter().flat_map(piece).collect()
    }

    #[test]
    fn times_are_read_in_the_ways_that_people_write_them() {
        for (text, seconds, name) in [
            ("0:00 Intro", 0.0, "Intro"),
            ("[03:05] Band - Song", 185.0, "Band - Song"),
            ("(1:02:03) Song", 3723.0, "Song"),
            ("1. 0:00 Song", 0.0, "Song"),
            ("01 3:05 Song", 185.0, "Song"),
            ("#4 | 3:05 | Song", 185.0, "Song"),
            ("03:05 - Song", 185.0, "Song"),
            ("0:00 - 3:45 Song", 0.0, "Song"),
            ("[0:00 - 3:45] Song", 0.0, "Song"),
            ("▶ 3:05 Song", 185.0, "Song"),
            ("Song 3:05", 185.0, "Song"),
            ("Band - Song (3:05)", 185.0, "Band - Song"),
            ("2. Song [1:03:05]", 3785.0, "2. Song"),
            ("Song – 3:05", 185.0, "Song"),
            ("75:30 Song", 4530.0, "Song"),
            ("120:00 Song", 7200.0, "Song"),
            ("0:00 4:33", 0.0, ""),
            ("3:05 Canción (en vivo)", 185.0, "Canción (en vivo)"),
        ] {
            assert_eq!(line(text), Some((seconds, name.to_owned())), "{text}");
        }
        for text in [
            "Recorded at 20:30 in the evening",
            "https://example.com/watch",
            "Follow us",
            "",
            "3:75 Song",
            "Song 1999",
            "Doors: 8:30pm",
            "1:5 Song",
            "Psalm23:10",
        ] {
            assert_eq!(line(text), None, "{text}");
        }
    }

    #[test]
    fn a_description_gives_its_list() {
        let description = "My favourite album!\n\nTracklist:\n0:03 Band - One\n3:10 Two\n\n\
             7:00 Three\n\nFollow us: https://example.com";
        let r = Recording { description, ..of(600.0) };
        let (method, found) = detect(&r, &Method::Auto).unwrap();
        assert_eq!(method, Method::Tracklist { text: None });
        assert_eq!(times(&found), [(0.0, 190.0), (190.0, 420.0), (420.0, 600.0)]);
        assert_eq!(found[0].name.as_deref(), Some("Band - One"));
        assert!(found.iter().all(|p| p.wanted));
    }

    #[test]
    fn a_list_that_cannot_be_right_says_which_line() {
        let pasted = |text: &str| {
            let method = Method::Tracklist { text: Some(text.into()) };
            detect(&of(600.0), &method).map(|(_, found)| found.len())
        };
        assert_eq!(pasted("0:00 One\n2:00 Two\n1:00 Three"), Err(Problem::Order(3)));
        assert_eq!(pasted("0:00 One\n\n10:00 Two"), Err(Problem::After(3)));
        assert_eq!(pasted("0:00 One\n1:00 Two\n1:03 Three"), Err(Problem::Short(2)));
        assert_eq!(pasted("0:00 One\n9:58 Two"), Err(Problem::Short(2)));
        assert_eq!(pasted("0:00 One"), Err(Problem::Few));
        assert_eq!(pasted("nothing"), Err(Problem::Few));
        assert_eq!(pasted("0:00 One\n1:00 Two"), Ok(2));
        let long: String = (0..400).map(|i| format!("{}:{:02} x\n", i / 6, i % 6 * 10)).collect();
        let method = Method::Tracklist { text: Some(long) };
        assert_eq!(detect(&of(9000.0), &method), Err(Problem::Many));
    }

    #[test]
    fn what_comes_before_the_first_name_is_not_wanted() {
        let chapter = |start, title: &str| Chapter { start, title: title.into() };
        let chapters = [chapter(30.0, "One"), chapter(100.0, "Two"), chapter(102.0, "Blip")];
        let r = Recording { chapters: &chapters, ..of(200.0) };
        let (method, found) = detect(&r, &Method::Auto).unwrap();
        assert_eq!(method, Method::Chapters);
        assert_eq!(times(&found), [(0.0, 30.0), (30.0, 100.0), (100.0, 200.0)]);
        assert_eq!((found[0].wanted, found[0].name.as_deref()), (false, None));
        assert_eq!((found[2].wanted, found[2].name.as_deref()), (true, Some("Two")));
        // One over everything says nothing.
        let r = Recording { chapters: &chapters[..1], ..of(200.0) };
        assert_eq!(detect(&r, &Method::Chapters), Err(Problem::Few));
    }

    #[test]
    fn silence_cuts_in_its_middle() {
        let levels = curve(&[
            (-90.0, 3.0), // at the beginning, which cuts nothing
            (-14.0, 97.0),
            (-80.0, 2.0),
            (-14.0, 98.0),
            (-80.0, 1.0), // too short
            (-14.0, 99.0),
            (-60.0, 4.0),
            (-14.0, 96.0),
            (-90.0, 5.0),
        ]);
        let duration = levels.len() as f64 * STEP;
        let r = Recording { levels: &levels, loudness: Some(-14.0), ..of(duration) };
        let (method, found) = detect(&r, &Method::Auto).unwrap();
        assert_eq!(method, SILENCE);
        assert_eq!(times(&found), [(0.0, 101.0), (101.0, 302.0), (302.0, 405.0)]);
        // A song that is longer than that leaves only the longest silence.
        let method = Method::Silence { threshold: -35.0, length: 1.5, song: 103.0 };
        assert_eq!(detect(&r, &method).unwrap().1.len(), 2);
        // Nothing is silent enough, or it is all the same.
        let method = Method::Silence { threshold: -60.0, length: 3.0, song: 10.0 };
        assert_eq!(detect(&r, &method), Err(Problem::Few));
        let r = Recording { loudness: None, ..r };
        assert_eq!(detect(&r, &Method::Auto), Err(Problem::Few));
    }

    #[test]
    fn one_long_part_between_silences_is_doubtful() {
        let part = |end| Found { start: 0.0, end, name: None, wanted: true };
        assert!(is_clear(&SILENCE, &[part(1200.0)]));
        assert!(!is_clear(&SILENCE, &[part(1201.0)]));
        assert!(is_clear(&Method::Chapters, &[part(5000.0)]));
    }

    #[test]
    fn intervals_leave_no_crumbs() {
        let every = |seconds, around| Method::Interval { seconds, around };
        let get = |duration, method| detect(&of(duration), &method).map(|f| times(&f.1));
        let ends = |t: &[(f64, f64)]| t.iter().map(|p| p.1).collect::<Vec<_>>();
        assert_eq!(ends(&get(250.0, every(100.0, 0.0)).unwrap()), [100.0, 200.0, 250.0]);
        assert_eq!(ends(&get(249.0, every(100.0, 0.0)).unwrap()), [100.0, 249.0]);
        assert_eq!(get(100.0, every(100.0, 0.0)), Err(Problem::Few));
        assert_eq!(get(14_400.0, every(10.0, 0.0)), Err(Problem::Many));

        let levels = curve(&[(-14.0, 95.0), (-70.0, 1.0), (-14.0, 104.0)]);
        let r = Recording { levels: &levels, ..of(200.0) };
        let cut = |around| detect(&r, &every(100.0, around)).unwrap().1[0].end;
        assert!((95.0..=96.0).contains(&cut(10.0)), "{}", cut(10.0));
        assert_eq!(cut(0.0), 100.0);
        // Without anything quieter, it stays near.
        assert!((cut(2.0) - 100.0).abs() < 0.1);
    }

    #[test]
    fn parts_get_their_names() {
        let get = |name: Option<&str>, number| {
            let (artist, title) = named(name, number, "Band", "Album");
            format!("{artist}/{title}")
        };
        for (name, number, expected) in [
            (None, 3, "Band/Album 3"),
            (Some("Song"), 1, "Band/Song"),
            (Some("Other - Song"), 1, "Other/Song"),
            (Some("01. Song"), 5, "Band/Song"),
            (Some("2) Other - Song"), 5, "Other/Song"),
            (Some("#3 Song"), 5, "Band/Song"),
            (Some("4 - Song"), 4, "Band/Song"),
            (Some("22 - Song"), 4, "22/Song"),
            (Some("99 Luftballons"), 4, "Band/99 Luftballons"),
            (Some("7.5 Minutes"), 7, "Band/7.5 Minutes"),
            (Some("1999"), 1, "Band/1999"),
            (Some("12"), 12, "Band/12"),
        ] {
            assert_eq!(get(name, number), expected, "{name:?}");
        }
    }

    #[test]
    fn numbers_have_limits() {
        let silence = |threshold, length, song| Method::Silence { threshold, length, song };
        assert!(SILENCE.is_valid());
        assert!(!silence(-61.0, 1.0, 60.0).is_valid());
        assert!(!silence(f64::NAN, 1.0, 60.0).is_valid());
        assert!(!silence(-35.0, 0.2, 60.0).is_valid());
        assert!(!silence(-35.0, 1.0, 4.0).is_valid());
        assert!(!Method::Interval { seconds: 9.0, around: 0.0 }.is_valid());
        assert!(!Method::Interval { seconds: 60.0, around: 31.0 }.is_valid());
    }

    #[test]
    fn levels_keep_half_a_decibel() {
        for lufs in [-100.0, -70.5, -23.0, 0.0] {
            assert_eq!(level(value(lufs)), lufs);
        }
        assert_eq!((value(-200.0), value(50.0)), (0, 255));
    }
}
