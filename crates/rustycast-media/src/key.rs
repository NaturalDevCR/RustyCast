//! Musical keys in the notation of DJs: a number from 1 to 12 and a letter, A for minor and B for
//! major. Neighbours on this wheel sound good together.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Twice the number, counted from 0, plus one for major. This sorts as 1A, 1B, 2A and so on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct MusicalKey(u8);

impl MusicalKey {
    /// `pitch` counts semitones from C.
    pub fn new(pitch: u8, major: bool) -> Self {
        // A minor key shares its number with the major key three semitones above, and each number
        // is a fifth above the one before.
        let relative = pitch as u32 % 12 + if major { 0 } else { 3 };
        Self(((relative * 7 + 7) % 12) as u8 * 2 + major as u8)
    }

    pub fn index(self) -> u8 {
        self.0
    }

    pub fn from_index(index: i64) -> Option<Self> {
        (0..24).contains(&index).then_some(Self(index as u8))
    }

    /// The keys that mix well with this one, itself first.
    pub fn compatible(self) -> [Self; 4] {
        let (number, letter) = (self.0 / 2, self.0 % 2);
        let at = |number: u8, letter: u8| Self(number % 12 * 2 + letter);
        [self, at(number + 11, letter), at(number + 1, letter), at(number, 1 - letter)]
    }

    /// Understands `8A`, Open Key (`1m`) and names (`Am`, `G# minor`).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.len() < text.len() {
            let number: u8 = text[..text.len() - rest.len()].parse().ok()?;
            // Open Key begins at C major and A minor, which are number 8 here.
            let (first, major) = match rest {
                "A" | "a" => (0, false),
                "B" | "b" => (0, true),
                "m" | "M" => (7, false),
                "d" | "D" => (7, true),
                _ => return None,
            };
            return (1..=12)
                .contains(&number)
                .then(|| Self((number - 1 + first) % 12 * 2 + major as u8));
        }
        let mut chars = text.chars();
        let note = match chars.next()?.to_ascii_uppercase() {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };
        let rest = chars.as_str();
        let (shift, mode) = if let Some(mode) = rest.strip_prefix(['#', '♯']) {
            (1, mode)
        } else if let Some(mode) = rest.strip_prefix(['b', '♭']) {
            (11, mode)
        } else {
            (0, rest)
        };
        let major = match mode.trim() {
            "" | "M" => true,
            "m" => false,
            long => match long.to_lowercase().as_str() {
                "maj" | "major" => true,
                "min" | "minor" => false,
                _ => return None,
            },
        };
        Some(Self::new((note + shift) % 12, major))
    }
}

impl fmt::Display for MusicalKey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", self.0 / 2 + 1, if self.0 % 2 == 1 { 'B' } else { 'A' })
    }
}

impl From<MusicalKey> for String {
    fn from(key: MusicalKey) -> Self {
        key.to_string()
    }
}

impl TryFrom<String> for MusicalKey {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or("not a musical key")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> MusicalKey {
        MusicalKey::parse(text).unwrap_or_else(|| panic!("{text} is a key"))
    }

    #[test]
    fn the_wheel_is_complete() {
        // From 1 to 12, minor and major.
        let names = [
            "Abm", "B", "Ebm", "F#", "Bbm", "Db", "Fm", "Ab", "Cm", "Eb", "Gm", "Bb", "Dm", "F",
            "Am", "C", "Em", "G", "Bm", "D", "F#m", "A", "Dbm", "E",
        ];
        for (i, name) in names.iter().enumerate() {
            let code = format!("{}{}", i / 2 + 1, if i % 2 == 0 { 'A' } else { 'B' });
            assert_eq!(key(name).to_string(), code, "{name}");
            assert_eq!(key(&code), key(name));
            assert_eq!(key(name).index() as usize, i);
            assert_eq!(MusicalKey::from_index(i as i64), Some(key(name)));
        }
        assert_eq!((MusicalKey::from_index(-1), MusicalKey::from_index(24)), (None, None));
    }

    #[test]
    fn programs_write_keys_in_many_ways() {
        for text in ["8A", "08A", "8a", " 8A ", "1m", "Am", "A minor", "Amin", "a minor", "A Min"] {
            assert_eq!(key(text).to_string(), "8A", "{text}");
        }
        for text in ["8B", "1d", "C", "C major", "Cmaj", "CM"] {
            assert_eq!(key(text).to_string(), "8B", "{text}");
        }
        for text in ["G#m", "G♯m", "Abm", "A♭m", "A♭ minor"] {
            assert_eq!(key(text).to_string(), "1A", "{text}");
        }
        for text in ["", "0A", "13A", "8", "8C", "H", "o", "Do", "Amx", "999A", "♭"] {
            assert_eq!(MusicalKey::parse(text), None, "{text}");
        }
    }

    #[test]
    fn neighbours_on_the_wheel_are_compatible() {
        let codes = |text: &str| key(text).compatible().map(|k| k.to_string());
        assert_eq!(codes("8A"), ["8A", "7A", "9A", "8B"]);
        assert_eq!(codes("12B"), ["12B", "11B", "1B", "12A"]);
        assert_eq!(codes("1A"), ["1A", "12A", "2A", "1B"]);
    }
}
