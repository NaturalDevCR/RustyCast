//! Reads songs, albums and playlists of Spotify from its public pages.
//!
//! The page that other websites show inside theirs has the names of at most 100 songs. How many
//! there are is on the public page of the list. More is not possible without an account.

use serde_json::Value;

use crate::failure::{Failure, FailureKind};
use crate::link::{Kind, Link, Source, is_spotify};
use crate::process::Cancelled;
use crate::song::{LONGEST, Listing, MOST, Song};
use crate::web::{Sites, get_text};

const NAME: &str = "Spotify";
/// How many songs of a list its page shows.
const SHOWN: usize = 100;

pub fn read(sites: &Sites, link: &Link, cancelled: Cancelled) -> Result<Listing, Failure> {
    let (kind, id) = (link.kind.path(), &link.id);
    let html = get_text(NAME, format!("{}/embed/{kind}/{id}", sites.spotify), cancelled)?;
    let entity = entity(&html)?;
    if link.kind == Kind::Track {
        let song = track(id, &entity).ok_or_else(changed)?;
        return Ok(Listing { songs: vec![song], ..Listing::default() });
    }
    let mut listing = list(link.kind, &entity)?;
    // A shorter one is complete.
    if listing.songs.len() + listing.left_out >= 50 {
        let page = get_text(NAME, format!("{}/{kind}/{id}", sites.spotify), cancelled);
        match page {
            Ok(html) => listing.total = count(&html),
            Err(e) if e.kind == FailureKind::Cancelled => return Err(e),
            Err(_) => listing.total = None,
        }
        let read = listing.songs.len() + listing.left_out;
        listing.cut = listing.total.map_or(read >= SHOWN, |total| total > read);
    }
    listing.songs.truncate(MOST);
    Ok(listing)
}

fn changed() -> Failure {
    Failure::new(FailureKind::Outdated, "the page of Spotify has changed")
}

fn missing() -> Failure {
    Failure::new(FailureKind::Unavailable, "Spotify does not show this to everybody")
}

/// What the page is about.
fn entity(html: &str) -> Result<Value, Failure> {
    let data = html
        .split_once("<script id=\"__NEXT_DATA__\"")
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .ok_or_else(changed)?;
    let data: Value = serde_json::from_str(data.0).map_err(|_| changed())?;
    let page = &data["props"]["pageProps"];
    if page["status"].as_u64().is_some_and(|status| status >= 400) {
        return Err(missing());
    }
    match &page["state"]["data"]["entity"] {
        Value::Null => Err(changed()),
        entity => Ok(entity.clone()),
    }
}

/// Some names have spaces that no keyboard writes.
fn text(value: &Value) -> String {
    let text = value.as_str().unwrap_or_default();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn seconds(value: &Value) -> Option<f64> {
    value.as_f64().filter(|ms| *ms > 0.0).map(|ms| ms / 1000.0)
}

fn song(id: &str, title: String, artist: String, duration: Option<f64>) -> Option<Song> {
    if !is_spotify(id) || title.is_empty() {
        return None;
    }
    let link = Link { source: Source::Spotify, kind: Kind::Track, id: id.into() };
    Some(Song {
        source: Source::Spotify,
        id: id.into(),
        url: link.url(),
        title,
        artist,
        album: String::new(),
        genre: String::new(),
        year: None,
        duration,
        artwork: None,
        exact: true,
        parts: 0,
    })
}

fn track(id: &str, entity: &Value) -> Option<Song> {
    let artists = entity["artists"].as_array()?;
    let artists: Vec<String> = artists.iter().map(|a| text(&a["name"])).collect();
    let title =
        [&entity["title"], &entity["name"]].map(text).into_iter().find(|t| !t.is_empty())?;
    let mut song = song(id, title, artists.join(", "), seconds(&entity["duration"]))?;
    let released = entity["releaseDate"]["isoString"].as_str().unwrap_or_default();
    song.year = released.get(..4).and_then(|y| y.parse().ok());
    song.artwork = largest(&entity["visualIdentity"]["image"]);
    Some(song)
}

fn largest(pictures: &Value) -> Option<String> {
    let pictures = pictures.as_array()?.iter();
    let largest = pictures.max_by_key(|p| p["maxHeight"].as_u64().unwrap_or(0))?;
    largest["url"].as_str().map(str::to_owned)
}

fn list(kind: Kind, entity: &Value) -> Result<Listing, Failure> {
    let title = [&entity["title"], &entity["name"]].map(text);
    let title = title.into_iter().find(|t| !t.is_empty()).unwrap_or_default();
    let rows = entity["trackList"].as_array().ok_or_else(changed)?;
    let mut listing = Listing { title, total: Some(rows.len()), ..Listing::default() };
    for row in rows {
        // Episodes and files of the owner of the list are no songs of Spotify.
        let id = row["uri"].as_str().and_then(|uri| uri.strip_prefix("spotify:track:"));
        let duration = seconds(&row["duration"]);
        let song =
            id.and_then(|id| song(id, text(&row["title"]), text(&row["subtitle"]), duration));
        match song {
            Some(mut song) if duration.is_none_or(|d| d <= LONGEST) => {
                if kind == Kind::Album {
                    song.album.clone_from(&listing.title);
                }
                listing.songs.push(song);
            }
            _ => listing.left_out += 1,
        }
    }
    if listing.songs.is_empty() && !rows.is_empty() {
        return Err(changed());
    }
    Ok(listing)
}

/// How many songs the public page says that a list has.
fn count(html: &str) -> Option<usize> {
    let (_, rest) = html.split_once("name=\"music:song_count\" content=\"")?;
    rest.split_once('"')?.0.parse().ok()
}

/// What a list does not tell about a song: cover and year.
pub fn complete(sites: &Sites, song: &Song, cancelled: Cancelled) -> Result<Song, Failure> {
    let html = get_text(NAME, format!("{}/embed/track/{}", sites.spotify, song.id), cancelled)?;
    let full = track(&song.id, &entity(&html)?).ok_or_else(changed)?;
    let album = if full.album.is_empty() { song.album.clone() } else { full.album.clone() };
    Ok(Song { album, ..full })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn page(entity: Value) -> String {
        let data =
            json!({ "props": { "pageProps": { "state": { "data": { "entity": entity } } } } });
        format!(
            "<html><script id=\"__NEXT_DATA__\" type=\"application/json\">{data}</script></html>"
        )
    }

    #[test]
    fn odd_pages_are_told_apart_from_songs() {
        for data in ["[]", "\"x\"", r#"{"props":{"pageProps":{"state":"x"}}}"#] {
            let html = format!("<script id=\"__NEXT_DATA__\" type=\"x\">{data}</script>");
            assert_eq!(entity(&html).unwrap_err().kind, FailureKind::Outdated, "{data}");
        }
    }

    #[test]
    fn the_page_of_a_song_is_read() {
        let html = page(json!({
            "title": "Numb / Encore",
            "artists": [{ "name": "JAŸ-Z" }, { "name": "Linkin Park" }],
            "releaseDate": { "isoString": "2004-11-30T00:00:00Z" },
            "duration": 205733,
            "visualIdentity": { "image": [
                { "url": "https://i.scdn.co/small", "maxHeight": 64 },
                { "url": "https://i.scdn.co/large", "maxHeight": 640 },
            ] },
        }));
        let song = track("5sNESr6pQfIhL3krM8CtZn", &entity(&html).unwrap()).unwrap();
        assert_eq!((&song.title[..], &song.artist[..]), ("Numb / Encore", "JAŸ-Z, Linkin Park"));
        assert_eq!((song.year, song.duration), (Some(2004), Some(205.733)));
        assert_eq!(song.artwork.as_deref(), Some("https://i.scdn.co/large"));
        assert_eq!(song.url, "https://open.spotify.com/track/5sNESr6pQfIhL3krM8CtZn");
    }

    #[test]
    fn the_page_of_an_album_is_read() {
        let html = page(json!({
            "name": "Album",
            "trackList": [
                { "uri": "spotify:track:4fUKE8EULjQdHF4zb0M8FO", "title": "One",
                  "subtitle": "Band,\u{a0}Guest", "duration": 122893 },
                { "uri": "spotify:local:x", "title": "File", "subtitle": "", "duration": 1 },
            ],
        }));
        let l = list(Kind::Album, &entity(&html).unwrap()).unwrap();
        assert_eq!((&l.title[..], l.left_out, l.total), ("Album", 1, Some(2)));
        assert_eq!((&l.songs[0].artist[..], &l.songs[0].album[..]), ("Band, Guest", "Album"));
    }

    #[test]
    fn a_page_that_means_something_else_is_no_empty_list() {
        for html in [String::new(), page(Value::Null), page(json!({ "title": "x" }))] {
            let read = entity(&html).and_then(|e| list(Kind::Playlist, &e));
            assert_eq!(read.unwrap_err().kind, FailureKind::Outdated, "{html}");
        }
        let gone =
            "<script id=\"__NEXT_DATA__\">{\"props\":{\"pageProps\":{\"status\":404}}}</script>";
        assert_eq!(entity(gone).unwrap_err().kind, FailureKind::Unavailable);
        assert_eq!(count("<meta name=\"music:song_count\" content=\"340\"/>"), Some(340));
        assert_eq!(count("<meta>"), None);
    }
}
