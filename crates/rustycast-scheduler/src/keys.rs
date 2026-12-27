/// Reduces a name to what matters for comparing: lower case letters and digits, without accents.
pub fn simplify(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        };
        if plain.is_alphanumeric() {
            out.push(plain);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// The main artist: "Shakira feat. Rihanna" and "Shakira" are the same for anti-repetition.
pub fn artist_key(artist: &str) -> String {
    let simple = simplify(artist);
    let words: Vec<&str> = simple.split(' ').collect();
    let guest = words
        .iter()
        .position(|w| matches!(*w, "feat" | "ft" | "featuring" | "con" | "with"))
        .filter(|i| *i > 0);
    let key = words[..guest.unwrap_or(words.len())].join(" ");
    key.strip_prefix("the ").map(str::to_owned).unwrap_or(key)
}

/// The song: "Hallelujah (Live)" and "Hallelujah - Remastered 2011" are the same title.
pub fn title_key(title: &str) -> String {
    let cut = title.find(['(', '[']).filter(|i| *i > 0).unwrap_or(title.len());
    let main = &title[..cut];
    let main = match main.rsplit_once(" - ") {
        Some((song, extra)) if !song.trim().is_empty() => {
            let extra = simplify(extra);
            let version =
                ["remaster", "live", "en vivo", "version", "remix", "edit", "mix", "mono"];
            if version.iter().any(|v| extra.contains(v)) { song } else { main }
        }
        _ => main,
    };
    simplify(main)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_share_a_key() {
        assert_eq!(artist_key("Shakira feat. Rihanna"), "shakira");
        assert_eq!(artist_key("The Beatles"), artist_key("Beatles"));
        assert_eq!(artist_key("Maná"), "mana");
        assert_eq!(artist_key("Con Funk Shun"), "con funk shun");
        assert_eq!(title_key("Hallelujah (Live)"), "hallelujah");
        assert_eq!(title_key("Yesterday - Remastered 2009"), "yesterday");
        assert_eq!(title_key("Rock - Paper"), "rock paper");
        assert_eq!(title_key("(I Can't Get No) Satisfaction"), "i can t get no satisfaction");
        assert_eq!(title_key("宇多田"), "宇多田");
    }
}
