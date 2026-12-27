//! Finds the songs of catalogues without sound, like Spotify, on YouTube.

use std::collections::HashSet;

use rustycast_downloads::failure::{Failure, FailureKind};
use rustycast_downloads::link::Source;
use rustycast_downloads::matching::{Match, choose};
use rustycast_downloads::process::Cancelled;
use rustycast_downloads::song::Song;
use rustycast_downloads::tools::Toolbox;
use rustycast_downloads::{deezer, spotify, ytdlp, ytmusic};

use super::queue::breathe;
use super::song::with_account;
use crate::app::App;

/// How many videos are compared.
const VIDEOS: usize = 8;

pub(super) enum Found {
    /// Certainly this.
    Song(Box<Song>),
    /// Somebody has to say which one.
    Several(Vec<Song>),
    /// Nothing is certain, and YouTube Music did not answer. YouTube itself did.
    Unsure(Failure),
}

/// What a list did not tell. Without it, the song is good all the same.
pub(super) fn complete(app: &App, song: Song, cancelled: Cancelled) -> Result<Song, Failure> {
    let sites = &app.config.sites;
    let full = match song.source {
        _ if song.year.is_some() => return Ok(song),
        Source::Spotify => spotify::complete(sites, &song, cancelled),
        Source::Deezer => deezer::complete(sites, &song, cancelled),
        _ => return Ok(song),
    };
    match full {
        Err(e) if e.kind == FailureKind::Cancelled => Err(e),
        Err(e) => {
            tracing::info!("a song without all of its details: {e}");
            Ok(song)
        }
        full => full,
    }
}

/// Looks among the songs of YouTube Music, and among videos if none of them is certain. `last`: there
/// is no other attempt after this one.
pub(super) fn find(
    app: &App,
    tools: &Toolbox,
    wanted: &Song,
    last: bool,
    cancelled: Cancelled,
) -> Result<Found, Failure> {
    // More names than the first find less.
    let artist = wanted.artist.split(", ").next().unwrap_or_default();
    let words = format!("{artist} {}", wanted.title);
    let words = words.trim();
    let mut all = Vec::new();
    let music = ytmusic::search(&app.config.sites, words, cancelled);
    let problem = match music {
        Ok(songs) => {
            if let Some(song) = choose(wanted, &songs).safe {
                return Ok(Found::Song(Box::new(song)));
            }
            all.extend(songs);
            None
        }
        Err(e) if e.kind == FailureKind::Cancelled => return Err(e),
        Err(e) => {
            tracing::warn!("YouTube Music: {e}");
            // YouTube itself may go on answering.
            let kind = if e.kind == FailureKind::Blocked { FailureKind::Network } else { e.kind };
            Some(Failure::new(kind, e.message))
        }
    };
    breathe(app, cancelled)?;
    let videos = with_account(app, Source::Youtube, tools, cancelled, &mut |session| {
        ytdlp::search(session, words, VIDEOS)
    })?;
    let known: HashSet<String> = all.iter().map(|s: &Song| s.id.clone()).collect();
    all.extend(videos.songs.into_iter().filter(|v| !known.contains(&v.id)));
    let Match { safe, possible } = choose(wanted, &all);
    match (safe, problem) {
        (Some(song), _) => Ok(Found::Song(Box::new(song))),
        // It could have been certain there, so nobody is asked yet.
        (None, Some(e)) if e.kind == FailureKind::Network && (!last || possible.is_empty()) => {
            Ok(Found::Unsure(e))
        }
        (None, _) if !possible.is_empty() => Ok(Found::Several(possible)),
        (None, Some(e)) => Err(e),
        (None, None) => {
            Err(Failure::new(FailureKind::NoMatch, "nothing on YouTube is certainly this song"))
        }
    }
}
