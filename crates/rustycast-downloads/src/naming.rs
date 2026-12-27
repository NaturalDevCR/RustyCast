//! Names of files made from what is known about a song, for example `{n} - {artist} - {title}`.

/// How files are named if nobody wants something else.
pub const USUAL: &str = "{artist} - {title}";
/// In characters.
pub const LONGEST: usize = 200;

/// What a name can be made of.
#[derive(Clone, Copy, Debug, Default)]
pub struct Names<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub album: &'a str,
    pub year: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    Number,
    Artist,
    Title,
    Album,
    Year,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Text(String),
    Piece(Piece),
    /// What is in brackets, with them.
    Group(char, Vec<Part>, char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    TooLong,
    /// Files stay in their folder.
    Slash,
    /// There is no such piece.
    Unknown(String),
    /// All names would be the same.
    Same,
}

/// A checked format of names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern(Vec<Part>);

/// Where the bracket ends that was open before `text`. Others of its kind can be inside.
fn end(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        if c == close {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        } else if c == open {
            depth += 1;
        }
    }
    None
}

fn parse(mut rest: &str) -> Result<Vec<Part>, PatternError> {
    let mut parts = Vec::new();
    let mut text = String::new();
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let close = match c {
            '{' => '}',
            '(' => ')',
            '[' => ']',
            _ => c,
        };
        let end = if close == c { None } else { end(after, c, close) };
        let Some(end) = end else {
            if c == '{' {
                return Err(PatternError::Unknown(rest.to_owned()));
            }
            text.push(c);
            rest = after;
            continue;
        };
        let inside = &after[..end];
        rest = &after[end + close.len_utf8()..];
        let part = if c == '{' {
            Part::Piece(match inside {
                "n" => Piece::Number,
                "artist" => Piece::Artist,
                "title" => Piece::Title,
                "album" => Piece::Album,
                "year" => Piece::Year,
                _ => return Err(PatternError::Unknown(format!("{{{inside}}}"))),
            })
        } else {
            let parts = parse(inside)?;
            if !has(&parts, &|_| true) {
                // Like `(Live)`, which is always there.
                text.push(c);
                text.push_str(inside);
                text.push(close);
                continue;
            }
            Part::Group(c, parts, close)
        };
        if !text.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut text)));
        }
        parts.push(part);
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

fn has(parts: &[Part], wanted: &dyn Fn(Piece) -> bool) -> bool {
    parts.iter().any(|part| match part {
        Part::Text(_) => false,
        Part::Piece(piece) => wanted(*piece),
        Part::Group(_, parts, _) => has(parts, wanted),
    })
}

/// `None` if all pieces are empty.
fn write(parts: &[Part], value: &dyn Fn(Piece) -> String) -> Option<String> {
    let is_text = |part: &Part| matches!(part, Part::Text(_));
    let last = parts.iter().rposition(|part| !is_text(part));
    // The second part of each: whether it is only text between pieces.
    let mut out: Vec<(String, bool)> = Vec::new();
    // The text that comes next belongs to something empty.
    let mut skip = false;
    for (i, part) in parts.iter().enumerate() {
        let made = match part {
            Part::Text(text) => {
                if !std::mem::take(&mut skip) {
                    out.push((text.clone(), true));
                }
                continue;
            }
            Part::Piece(piece) => Some(value(*piece)).filter(|text| !text.trim().is_empty()),
            Part::Group(open, parts, close) => {
                write(parts, value).map(|text| format!("{open}{text}{close}"))
            }
        };
        skip = false;
        if let Some(text) = made {
            out.push((text, false));
            continue;
        }
        // Of the texts on both sides of something empty, only one stays: usually the one before.
        let before = out.last().filter(|(_, between)| *between).map(|(text, _)| text.trim());
        let blank = before == Some("") && matches!(part, Part::Group(..));
        if Some(i) == last || blank && parts.get(i + 1).is_some_and(is_text) {
            if before.is_some() {
                out.pop();
            }
        } else {
            skip = before.is_some() || out.is_empty();
        }
    }
    let any = out.iter().any(|(_, between)| !between);
    any.then(|| out.into_iter().map(|(text, _)| text).collect())
}

impl Pattern {
    pub fn new(text: &str) -> Result<Self, PatternError> {
        if text.chars().count() > LONGEST {
            return Err(PatternError::TooLong);
        }
        if text.contains('/') {
            return Err(PatternError::Slash);
        }
        let parts = parse(text)?;
        if !has(&parts, &|piece| matches!(piece, Piece::Number | Piece::Title)) {
            return Err(PatternError::Same);
        }
        Ok(Self(parts))
    }

    /// For one that was checked before it was saved.
    pub fn or_usual(text: &str) -> Self {
        Self::new(text).or_else(|_| Self::new(USUAL)).expect("the usual one is good")
    }

    /// Whether the place of a song matters.
    pub fn is_numbered(&self) -> bool {
        has(&self.0, &|piece| piece == Piece::Number)
    }

    /// The name of a file without its extension, for number `number` of those up to `last`. It can
    /// contain what is not allowed in names, and be empty.
    pub fn name(&self, names: &Names, number: usize, last: usize) -> String {
        let width = last.max(number).to_string().len().max(2);
        let value = |piece| match piece {
            Piece::Number => format!("{number:0width$}"),
            Piece::Artist => names.artist.to_owned(),
            Piece::Title => names.title.to_owned(),
            Piece::Album => names.album.to_owned(),
            Piece::Year => names.year.map(|year| year.to_string()).unwrap_or_default(),
        };
        write(&self.0, &value).unwrap_or_default().trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_pieces_leave_no_trace() {
        let all = Names { artist: "Band", title: "Song", album: "Hits", year: Some(1999) };
        let bare = Names { title: "Song", ..Names::default() };
        for (pattern, full, short) in [
            (USUAL, "Band - Song", "Song"),
            ("{n} - {artist} - {title}", "07 - Band - Song", "07 - Song"),
            ("{title} - {artist}", "Song - Band", "Song"),
            ("{title} ({year})", "Song (1999)", "Song"),
            ("({year}) {title}", "(1999) Song", "Song"),
            ("{title} ({year}) - {artist}", "Song (1999) - Band", "Song"),
            ("{title} - {album} ({year})", "Song - Hits (1999)", "Song"),
            ("{title} [{album}, {year}]", "Song [Hits, 1999]", "Song"),
            ("{n} {title} (Live)", "07 Song (Live)", "07 Song (Live)"),
            ("{n}. {title} :(", "07. Song :(", "07. Song :("),
            ("Radio {artist} {title}", "Radio Band Song", "Radio Song"),
            ("{n} {artist} - {title}", "07 Band - Song", "07 Song"),
            ("{n} {artist} {title}", "07 Band Song", "07 Song"),
            ("({year}) - {title}", "(1999) - Song", "Song"),
            ("{n} - ({year}) - {title}", "07 - (1999) - Song", "07 - Song"),
            ("{n} ({year}) {title}", "07 (1999) Song", "07 Song"),
            ("{n} ({year}){title}", "07 (1999)Song", "07 Song"),
            ("{title}{artist} - {n}", "SongBand - 07", "Song - 07"),
            ("{title} - {artist}{album}", "Song - BandHits", "Song"),
            ("{title} ({album} (deluxe))", "Song (Hits (deluxe))", "Song"),
            ("{title} ({album} ({year}))", "Song (Hits (1999))", "Song"),
            ("{title} - {artist} (Live)", "Song - Band (Live)", "Song (Live)"),
            ("{title} - {artist} mix", "Song - Band mix", "Song mix"),
        ] {
            let pattern = Pattern::new(pattern).unwrap();
            assert_eq!(pattern.name(&all, 7, 12), full, "{pattern:?}");
            assert_eq!(pattern.name(&bare, 7, 12), short, "{pattern:?}");
        }
        let year = Names { title: "Song", year: Some(1999), ..Names::default() };
        let pattern = Pattern::new("{title} [{album}, {year}]").unwrap();
        assert_eq!(pattern.name(&year, 1, 1), "Song [1999]");
        let band = Names { artist: "Band", title: "Song", ..Names::default() };
        for (pattern, name) in [
            ("{title} ({year}) - {artist}", "Song - Band"),
            ("{title} - ({year}) - {artist}", "Song - Band"),
            ("{artist} {album} - {title}", "Band Song"),
        ] {
            assert_eq!(Pattern::new(pattern).unwrap().name(&band, 1, 1), name);
        }
        // As they always were, also with two spaces.
        let odd = Names { artist: "A  B", title: "C  D", ..Names::default() };
        assert_eq!(Pattern::or_usual("").name(&odd, 1, 1), "A  B - C  D");
        assert_eq!(Pattern::or_usual("{title}").name(&Names::default(), 1, 1), "");
    }

    #[test]
    fn numbers_have_the_same_width() {
        let pattern = Pattern::new("{n}").unwrap();
        for (number, last, name) in [(1, 9, "01"), (7, 100, "007"), (100, 100, "100"), (5, 1, "05")]
        {
            assert_eq!(pattern.name(&Names::default(), number, last), name);
        }
        assert!(pattern.is_numbered());
        assert!(Pattern::new("{title} ({n})").unwrap().is_numbered());
        assert!(!Pattern::or_usual(USUAL).is_numbered());
    }

    #[test]
    fn strange_formats_are_refused() {
        let unknown = |text: &str| Err(PatternError::Unknown(text.into()));
        assert_eq!(Pattern::new("{title} {bpm}"), unknown("{bpm}"));
        assert_eq!(Pattern::new("{title} {n:02}"), unknown("{n:02}"));
        assert_eq!(Pattern::new("{title} {n"), unknown("{n"));
        assert_eq!(Pattern::new("{artist}/{title}"), Err(PatternError::Slash));
        assert_eq!(Pattern::new("{artist}"), Err(PatternError::Same));
        assert_eq!(Pattern::new(""), Err(PatternError::Same));
        assert_eq!(Pattern::new(&format!("{{title}}{}", "ñ".repeat(193))).err(), None);
        let long = format!("{{title}}{}", "ñ".repeat(194));
        assert_eq!(Pattern::new(&long), Err(PatternError::TooLong));
    }
}
