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

fn parse(mut rest: &str) -> Result<Vec<Part>, PatternError> {
    let mut parts = Vec::new();
    let mut text = String::new();
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let close = match c {
            '{' => '}',
            '(' => ')',
            '[' => ']',
            _ => {
                text.push(c);
                rest = after;
                continue;
            }
        };
        let Some(end) = after.find(close) else {
            if c == '{' {
                return Err(PatternError::Unknown(rest.to_owned()));
            }
            text.push(c);
            rest = after;
            continue;
        };
        let inside = &after[..end];
        if !text.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut text)));
        }
        parts.push(if c == '{' {
            Part::Piece(match inside {
                "n" => Piece::Number,
                "artist" => Piece::Artist,
                "title" => Piece::Title,
                "album" => Piece::Album,
                "year" => Piece::Year,
                _ => return Err(PatternError::Unknown(format!("{{{inside}}}"))),
            })
        } else {
            Part::Group(c, parse(inside)?, close)
        });
        rest = &after[end + close.len_utf8()..];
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

/// `None` if there are pieces and all of them are empty.
fn write(parts: &[Part], value: &dyn Fn(Piece) -> String) -> Option<String> {
    // The second part of each: whether it is only text between pieces.
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut any = false;
    // An empty piece takes the text after it along.
    let mut skip = false;
    // The last thing was left out.
    let mut gone = false;
    for part in parts {
        let made = match part {
            Part::Text(text) => {
                gone = skip;
                if !std::mem::take(&mut skip) {
                    out.push((text.clone(), true));
                }
                continue;
            }
            Part::Piece(piece) => {
                let text = value(*piece);
                skip = text.trim().is_empty();
                (!skip).then_some(text)
            }
            Part::Group(open, parts, close) => {
                skip = false;
                write(parts, value).map(|text| format!("{open}{text}{close}"))
            }
        };
        gone = made.is_none();
        match made {
            Some(text) => {
                any = true;
                out.push((text, false));
            }
            // Or two spaces would follow each other.
            None if out
                .last()
                .is_some_and(|(text, between)| *between && text.trim().is_empty()) =>
            {
                out.pop();
            }
            None => {}
        }
    }
    if gone && out.last().is_some_and(|(_, between)| *between) {
        out.pop();
    }
    let only_text = !has(parts, &|_| true);
    (any || only_text).then(|| out.into_iter().map(|(text, _)| text).collect())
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
        ] {
            let pattern = Pattern::new(pattern).unwrap();
            assert_eq!(pattern.name(&all, 7, 12), full);
            assert_eq!(pattern.name(&bare, 7, 12), short);
        }
        let year = Names { title: "Song", year: Some(1999), ..Names::default() };
        let pattern = Pattern::new("{title} [{album}, {year}]").unwrap();
        assert_eq!(pattern.name(&year, 1, 1), "Song [1999]");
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
