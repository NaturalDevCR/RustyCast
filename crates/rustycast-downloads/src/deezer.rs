//! Reads songs, albums and playlists of Deezer with its public API.

use serde_json::Value;

use crate::failure::{Failure, FailureKind};
use crate::link::{Kind, Link, Source};
use crate::process::Cancelled;
use crate::song::{LONGEST, Listing, MOST, Song};
use crate::web::{Sites, get_json};

const NAME: &str = "Deezer";
const PAGE: usize = 100;

pub fn read(sites: &Sites, link: &Link, cancelled: Cancelled) -> Result<Listing, Failure> {
    let id = &link.id;
    if link.kind == Kind::Track {
        let answer = ask(sites, &format!("track/{id}"), cancelled)?;
        let song = song(&answer).ok_or_else(changed)?;
        return Ok(Listing { songs: vec![song], ..Listing::default() });
    }
    let path = link.kind.path();
    let about = ask(sites, &format!("{path}/{id}?limit=1"), cancelled)?;
    let total = about["nb_tracks"].as_u64().ok_or_else(changed)? as usize;
    let title = text(&about["title"]);
    let mut listing = Listing { title, total: Some(total), ..Listing::default() };
    let mut read = 0;
    while read < total.min(MOST) {
        let page = format!("{path}/{id}/tracks?limit={PAGE}&index={read}");
        let page = ask(sites, &page, cancelled)?;
        let rows = page["data"].as_array().ok_or_else(changed)?;
        for row in rows {
            match song(row) {
                Some(mut song) if song.duration.is_none_or(|d| d <= LONGEST) => {
                    if link.kind == Kind::Album {
                        song.album.clone_from(&listing.title);
                        song.artwork = cover(&about);
                        song.year = year(&about);
                        song.genre = genre(&about);
                    }
                    listing.songs.push(song);
                }
                _ => listing.left_out += 1,
            }
        }
        read += rows.len();
        // Some are not shown to everybody, so there can be fewer than it says.
        if rows.is_empty() || page["next"].is_null() {
            break;
        }
    }
    listing.songs.truncate(MOST);
    // Fewer than it says are no sign of that: some are not shown to everybody.
    listing.cut = total > MOST && read >= MOST;
    Ok(listing)
}

/// What a list does not tell about a song: all artists, the year and the genre.
pub fn complete(sites: &Sites, wanted: &Song, cancelled: Cancelled) -> Result<Song, Failure> {
    let track = ask(sites, &format!("track/{}", wanted.id), cancelled)?;
    let mut song = song(&track).ok_or_else(changed)?;
    if let Some(album) = track["album"]["id"].as_u64() {
        match ask(sites, &format!("album/{album}?limit=1"), cancelled) {
            Ok(album) => song.genre = genre(&album),
            Err(e) if e.kind == FailureKind::Cancelled => return Err(e),
            // It is a good song without a genre too.
            Err(_) => {}
        }
    }
    Ok(song)
}

fn changed() -> Failure {
    Failure::new(FailureKind::Outdated, "Deezer gave an unusual answer")
}

/// Errors come as good answers.
fn ask(sites: &Sites, path: &str, cancelled: Cancelled) -> Result<Value, Failure> {
    let answer = get_json(NAME, format!("{}/{path}", sites.deezer), cancelled)?;
    let error = &answer["error"];
    if error.is_null() {
        return Ok(answer);
    }
    let kind = match error["code"].as_u64() {
        // Too many requests, or too much to do.
        Some(4) => FailureKind::Blocked,
        Some(700) => FailureKind::Network,
        // Private, or it does not exist.
        Some(200 | 300 | 500 | 800) => FailureKind::Unavailable,
        _ => FailureKind::Outdated,
    };
    let message = error["message"].as_str().unwrap_or("no reason");
    Err(Failure::new(kind, format!("Deezer: {message}")))
}

fn text(value: &Value) -> String {
    let text = value.as_str().unwrap_or_default();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn year(value: &Value) -> Option<i32> {
    let date = value["release_date"].as_str()?;
    date.get(..4)?.parse().ok().filter(|y| *y > 0)
}

fn genre(album: &Value) -> String {
    text(&album["genres"]["data"][0]["name"])
}

fn cover(album: &Value) -> Option<String> {
    let sizes = ["cover_xl", "cover_big", "cover_medium"];
    sizes.iter().find_map(|size| album[size].as_str()).map(str::to_owned)
}

fn song(row: &Value) -> Option<Song> {
    let id = row["id"].as_u64().filter(|id| *id > 0)?.to_string();
    let title = text(&row["title"]);
    if title.is_empty() {
        return None;
    }
    let mut artists: Vec<String> = Vec::new();
    let others = row["contributors"].as_array().map_or(&[][..], Vec::as_slice);
    for artist in std::iter::once(&row["artist"]).chain(others) {
        let name = text(&artist["name"]);
        if !name.is_empty() && !artists.contains(&name) {
            artists.push(name);
        }
    }
    let link = Link { source: Source::Deezer, kind: Kind::Track, id: id.clone() };
    Some(Song {
        source: Source::Deezer,
        id,
        url: link.url(),
        title,
        artist: artists.join(", "),
        album: text(&row["album"]["title"]),
        genre: String::new(),
        year: year(row),
        duration: row["duration"].as_f64().filter(|d| *d > 0.0),
        artwork: cover(&row["album"]),
        exact: true,
        parts: 0,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_song_is_read() {
        let row = json!({
            "id": 3135556, "title": "Harder, Better", "duration": 226,
            "release_date": "2001-03-12", "artist": { "name": "Daft Punk" },
            "contributors": [{ "name": "Daft Punk" }, { "name": "Guest" }],
            "album": { "id": 302127, "title": "Discovery", "cover_xl": "https://x.dzcdn.net/1" },
        });
        let s = song(&row).unwrap();
        assert_eq!((&s.artist[..], &s.album[..]), ("Daft Punk, Guest", "Discovery"));
        assert_eq!((s.year, s.duration), (Some(2001), Some(226.0)));
        assert_eq!(s.url, "https://www.deezer.com/track/3135556");
        assert!(song(&json!({ "id": -5, "title": "A file of somebody" })).is_none());
    }
}
