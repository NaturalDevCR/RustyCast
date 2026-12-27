//! Searches songs in YouTube Music, as its page does for somebody without an account. yt-dlp can
//! search there too, but gives neither the artist nor the duration.

use serde_json::{Value, json};

use crate::failure::Failure;
use crate::link::{Kind, Link, Source};
use crate::process::Cancelled;
use crate::song::Song;
use crate::web::{Sites, post_json};

/// Limits a search to songs of the catalogue, without videos.
const SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";
const VERSION: &str = "1.20261201.01.00";

/// At most 20 songs, the best first.
pub fn search(sites: &Sites, words: &str, cancelled: Cancelled) -> Result<Vec<Song>, Failure> {
    let origin = &sites.youtube_music;
    // Without a language, that of the country of the server is used, also for the names.
    let client =
        json!({ "clientName": "WEB_REMIX", "clientVersion": VERSION, "hl": "en", "gl": "US" });
    let body = json!({ "context": { "client": client }, "query": words, "params": SONGS });
    let url = format!("{origin}/youtubei/v1/search?prettyPrint=false");
    let headers = vec![("origin", origin.clone())];
    let answer = post_json("YouTube Music", url, headers, body, cancelled)?;
    let mut songs = Vec::new();
    collect(&answer, &mut songs);
    Ok(songs)
}

/// The answer has many levels that change now and then, so the rows are looked for anywhere.
fn collect(value: &Value, songs: &mut Vec<Song>) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                if name == "musicResponsiveListItemRenderer" {
                    songs.extend(song(value));
                } else {
                    collect(value, songs);
                }
            }
        }
        Value::Array(values) => values.iter().for_each(|v| collect(v, songs)),
        _ => {}
    }
}

fn runs(row: &Value, column: usize) -> &[Value] {
    let column = &row["flexColumns"][column]["musicResponsiveListItemFlexColumnRenderer"];
    column["text"]["runs"].as_array().map_or(&[], Vec::as_slice)
}

fn text(run: &Value) -> &str {
    run["text"].as_str().unwrap_or_default()
}

/// `3:07` or `1:02:03`, in seconds.
fn seconds(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0.0, |sum, part| Some(sum * 60.0 + f64::from(part.parse::<u32>().ok()?)))
}

/// One row: the title, and then artists, album and duration with dots between them.
fn song(row: &Value) -> Option<Song> {
    let id = row["playlistItemData"]["videoId"].as_str()?;
    let link = Link { source: Source::Youtube, kind: Kind::Track, id: id.into() };
    let title: String = runs(row, 0).iter().map(text).collect();
    let mut parts: Vec<Vec<&Value>> = vec![Vec::new()];
    for run in runs(row, 1) {
        if text(run).trim() == "•" {
            parts.push(Vec::new());
        } else {
            parts.last_mut().expect("never empty").push(run);
        }
    }
    let whole = |part: &[&Value]| part.iter().map(|r| text(r)).collect::<String>();
    // Some searches put the kind of the result first.
    if parts.first().is_some_and(|p| whole(p) == "Song") {
        parts.remove(0);
    }
    let page = |run: &Value| {
        let endpoint = &run["navigationEndpoint"]["browseEndpoint"];
        let configs = &endpoint["browseEndpointContextSupportedConfigs"];
        configs["browseEndpointContextMusicConfig"]["pageType"].as_str().unwrap_or("").to_owned()
    };
    let artist = parts.first().map(|p| whole(p)).unwrap_or_default();
    let rest = parts.get(1..).unwrap_or_default();
    let album = rest.iter().find(|p| p.iter().any(|r| page(r) == "MUSIC_PAGE_TYPE_ALBUM"));
    let duration = rest.iter().find_map(|p| seconds(whole(p).trim()));
    let pictures = &row["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"];
    let artwork = pictures.as_array().and_then(|p| p.last()?["url"].as_str()).map(larger);
    if title.trim().is_empty() || artist.trim().is_empty() {
        return None;
    }
    Some(Song {
        source: Source::Youtube,
        url: link.url(),
        id: link.id,
        title: title.trim().into(),
        artist: artist.trim().into(),
        album: album.map(|p| whole(p).trim().to_owned()).unwrap_or_default(),
        genre: String::new(),
        year: None,
        duration,
        artwork,
        exact: true,
        parts: 0,
    })
}

/// The same picture in the size of a cover: the address ends with how large it is.
fn larger(url: &str) -> String {
    match url.rsplit_once("=w") {
        Some((address, _)) => format!("{address}=w1200-h1200-l90-rj"),
        None => url.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_the_answer_become_songs() {
        let link = |text: &str, page: &str| {
            json!({ "text": text, "navigationEndpoint": { "browseEndpoint": {
                "browseEndpointContextSupportedConfigs": {
                    "browseEndpointContextMusicConfig": { "pageType": page } } } } })
        };
        let plain = |text: &str| json!({ "text": text });
        let column = |runs: Vec<Value>| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } });
        let row = |id: &str, title: &str, second: Vec<Value>| {
            json!({ "musicResponsiveListItemRenderer": {
                "playlistItemData": { "videoId": id },
                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                    { "url": "https://lh3.googleusercontent.com/a=w60-h60-l90-rj" },
                    { "url": "https://lh3.googleusercontent.com/a=w120-h120-l90-rj" } ] } } },
                "flexColumns": [column(vec![plain(title)]), column(second)] } })
        };
        let artist = "MUSIC_PAGE_TYPE_ARTIST";
        let album = "MUSIC_PAGE_TYPE_ALBUM";
        let answer = json!({ "contents": [{ "deep": [
            row("4D7u5KF7SP8", "Get Lucky", vec![
                link("Daft Punk", artist), plain(" & "), plain("Pharrell Williams"), plain(" • "),
                link("Random Access Memories", album), plain(" • "), plain("6:10")]),
            row("aaaaaaaaaaa", "Long", vec![
                plain("Song"), plain(" • "), plain("Somebody"), plain(" • "), plain("1:00:01")]),
            row("bbbbbbbbbbb", "Nobody", vec![]),
        ] }] });
        let mut songs = Vec::new();
        collect(&answer, &mut songs);
        let [lucky, long] = &songs[..] else { panic!("{songs:?}") };
        assert_eq!(lucky.url, "https://www.youtube.com/watch?v=4D7u5KF7SP8");
        assert_eq!(
            (&lucky.artist[..], &lucky.album[..]),
            ("Daft Punk & Pharrell Williams", "Random Access Memories")
        );
        assert_eq!(lucky.duration, Some(370.0));
        let artwork = "https://lh3.googleusercontent.com/a=w1200-h1200-l90-rj";
        assert_eq!(lucky.artwork.as_deref(), Some(artwork));
        assert_eq!(
            (&long.artist[..], &long.album[..], long.duration),
            ("Somebody", "", Some(3601.0))
        );
    }
}
