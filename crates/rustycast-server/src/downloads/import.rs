//! Puts a finished song into the library.

use std::path::Path;

use rustycast_downloads::ToolError;
use rustycast_downloads::failure::Failure;
use rustycast_downloads::song::Song;
use rustycast_media::{TagEdit, Tags};

use super::song::{internal, not_stored};
use crate::app::{App, lock};
use crate::error::{ApiError, ApiResult};
use crate::library;

pub(super) fn failed(e: ApiError) -> Failure {
    if e.code == "disk_full" { ToolError::DiskFull.into() } else { internal(e.message) }
}

/// The picture as a cover: the pictures of videos are wide, with the cover in the middle.
pub(super) fn square(data: &[u8]) -> ApiResult<Vec<u8>> {
    library::prepare_cover(data, true)
}

/// A download arrives also when there is nothing to name it after.
fn song_file(name: &str, extension: &str) -> String {
    library::made_name(name, extension).unwrap_or_else(|| format!("audio.{extension}"))
}

/// Writes the names into `song.<extension>` and moves it to its folder. Gives the new track.
/// `name`: of the file, without its extension.
pub(super) fn import(
    app: &App,
    batch: i64,
    song: &Song,
    folder: &Path,
    extension: &str,
    cover: Option<Vec<u8>>,
    name: &str,
) -> Result<i64, Failure> {
    let file = folder.join(format!("song.{extension}"));
    let some = |text: &str| Some(text.to_owned());
    let edit = TagEdit {
        title: some(&song.title),
        artist: some(&song.artist),
        album: some(&song.album),
        genre: some(&song.genre),
        year: song.year.map(|y| y.to_string()),
    };
    Tags::write(&file, &edit).map_err(internal)?;
    if let Some(cover) = cover
        && let Err(e) = Tags::write_artwork(&file, Some(cover))
    {
        tracing::warn!("a song without its cover: {e}");
    }
    let name = song_file(name, extension);
    let track = {
        let _files = lock(&app.files);
        // Somebody can have given the folder another name since the download began.
        let batch = app.store.download_batch(batch).map_err(not_stored)?;
        let media = &app.config.media_dir;
        let target = library::free_name(media, &batch.folder, &name);
        library::move_file(&file, &media.join(&target)).map_err(|e| failed(e.into()))?;
        library::import(app, &target).map_err(not_stored)?
    };
    app.analyze.notify();
    app.library_changed();
    Ok(track)
}

/// Adds tracks to a playlist of a station, unless something has changed since somebody chose it.
pub(crate) fn add_to_playlist(app: &App, playlist: Option<i64>, tracks: &[i64]) {
    let Some(id) = playlist else { return };
    let add = || {
        let playlist = app.store.playlist(id)?;
        if playlist.source.is_none() {
            let unusable = app.store.unusable_tracks(tracks, &[playlist.station], false)?;
            let usable: Vec<i64> =
                tracks.iter().copied().filter(|t| !unusable.contains(t)).collect();
            app.store.add_playlist_tracks(id, &usable)?;
            app.library_changed();
        }
        Ok::<_, rustycast_store::StoreError>(())
    };
    if let Err(e) = add() {
        tracing::warn!(playlist = id, "a song was not added to its playlist: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_arrives_whatever_it_is_called() {
        assert_eq!(song_file("Band - Song", "mp3"), "Band - Song.mp3");
        assert_eq!(song_file(".38 Special", "mp3"), "38 Special.mp3");
        // Nothing to name it after.
        for name in ["", "...", " . "] {
            assert_eq!(song_file(name, "mp3"), "audio.mp3", "{name:?}");
        }
    }
}
