use std::fs::{self, File};
use std::path::Path;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::mp4::{AtomData, AtomIdent, Mp4File};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, TagExt};
use serde::{Deserialize, Serialize};

use crate::MusicalKey;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub bpm: Option<f64>,
    pub key: Option<MusicalKey>,
    /// As declared by the file; not always exact.
    pub duration_secs: Option<f64>,
    pub has_artwork: bool,
}

/// Fields left at `None` stay as they are; an empty text removes the field.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TagEdit {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub year: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Artwork {
    pub mime: &'static str,
    pub data: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum TagError {
    #[error("cannot access the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot read the tags: {0}")]
    Read(String),
    #[error("cannot write the tags: {0}")]
    Write(String),
    #[error("the picture must be a JPEG, PNG or WebP image")]
    NotAnImage,
}

fn clean(value: Option<&str>) -> Option<String> {
    // Line breaks and other control characters would corrupt stream metadata and playlists.
    let text: String = value?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Identifies the picture formats that browsers display, by content rather than by declared type.
fn image_type(data: &[u8]) -> Option<(&'static str, MimeType)> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", MimeType::Jpeg))
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", MimeType::Png))
    } else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some(("image/webp", MimeType::Unknown("image/webp".into())))
    } else {
        None
    }
}

/// The outermost message alone ("failed to parse") does not help anybody.
fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text += &format!(": {cause}");
        source = cause.source();
    }
    text
}

pub(crate) fn open(path: &Path) -> Result<lofty::file::TaggedFile, TagError> {
    Probe::open(path)
        .map_err(|e| TagError::Read(describe(&e)))?
        .options(ParseOptions::new())
        .guess_file_type()?
        .read()
        .map_err(|e| TagError::Read(describe(&e)))
}

fn tempo(bpm: f64) -> Option<f64> {
    (20.0..=300.0).contains(&bpm).then(|| (bpm * 100.0).round() / 100.0)
}

/// The usual tempo field of MP4, `tmpo`, is a number, and lofty's generic tags only carry texts.
fn mp4_tempo(path: &Path) -> Option<f64> {
    let options = ParseOptions::new().read_properties(false);
    let file = Mp4File::read_from(&mut File::open(path).ok()?, options).ok()?;
    let atom = file.ilst()?.get(&AtomIdent::Fourcc(*b"tmpo"))?;
    atom.data().find_map(|data| match data {
        AtomData::SignedInteger(bpm) => Some(f64::from(*bpm)),
        AtomData::UnsignedInteger(bpm) => Some(f64::from(*bpm)),
        _ => None,
    })
}

impl Tags {
    pub fn read(path: &Path) -> Result<Self, TagError> {
        let file = open(path)?;
        let seconds = file.properties().duration().as_secs_f64();
        let mut tags =
            Tags { duration_secs: (seconds > 0.0).then_some(seconds), ..Default::default() };
        let primary = file.primary_tag();
        let others =
            file.tags().iter().filter(|t| Some(t.tag_type()) != primary.map(|p| p.tag_type()));
        for tag in primary.into_iter().chain(others) {
            let text = |key| clean(tag.get_string(key));
            tags.title = tags.title.or_else(|| text(ItemKey::TrackTitle));
            tags.artist = tags.artist.or_else(|| text(ItemKey::TrackArtist));
            tags.album = tags.album.or_else(|| text(ItemKey::AlbumTitle));
            tags.genre = tags.genre.or_else(|| text(ItemKey::Genre));
            tags.year = tags.year.or_else(|| {
                let date = text(ItemKey::RecordingDate).or_else(|| text(ItemKey::Year))?;
                date.get(..4)?.parse().ok()
            });
            tags.bpm = tags.bpm.or_else(|| {
                // MP3 only knows whole numbers. A field with nonsense does not hide the other one.
                [ItemKey::Bpm, ItemKey::IntegerBpm]
                    .into_iter()
                    .find_map(|key| tempo(text(key)?.replace(',', ".").parse().ok()?))
            });
            tags.key = tags.key.or_else(|| MusicalKey::parse(&text(ItemKey::InitialKey)?));
            tags.has_artwork |= tag.pictures().iter().any(|p| image_type(p.data()).is_some());
        }
        if tags.bpm.is_none() && file.file_type() == FileType::Mp4 {
            tags.bpm = mp4_tempo(path).and_then(tempo);
        }
        Ok(tags)
    }

    /// Title and artist from the file name, for files without tags: `Artist - Title.mp3`.
    pub fn guess_from_name(path: &Path) -> (Option<String>, String) {
        let stem =
            path.file_stem().map(|s| s.to_string_lossy().replace('_', " ")).unwrap_or_default();
        // Drop a leading track number, but not numbers that belong to the title ("99 Luftballons").
        let digits = stem.chars().take_while(char::is_ascii_digit).count();
        let rest = stem[digits..].trim_start_matches(['.', '-', ' ', ')']);
        let separator = &stem[digits..stem.len() - rest.len()];
        let numbered = (1..=3).contains(&digits)
            && !rest.is_empty()
            && !separator.is_empty()
            && (stem.starts_with('0') || separator.trim() != "");
        let stem = if numbered { rest.to_owned() } else { stem };
        match stem.split_once(" - ") {
            Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
                (clean(Some(artist)), title.trim().to_owned())
            }
            _ => (None, clean(Some(&stem)).unwrap_or_else(|| "?".into())),
        }
    }

    pub fn artwork(path: &Path) -> Result<Option<Artwork>, TagError> {
        let file = open(path)?;
        let mut pictures: Vec<&Picture> = file.tags().iter().flat_map(|t| t.pictures()).collect();
        pictures.sort_by_key(|p| p.pic_type() != PictureType::CoverFront);
        Ok(pictures.into_iter().find_map(|p| {
            image_type(p.data()).map(|(mime, _)| Artwork { mime, data: p.data().to_vec() })
        }))
    }

    pub fn write(path: &Path, edit: &TagEdit) -> Result<(), TagError> {
        Self::write_numbered(path, edit, None)
    }

    /// Also writes the place of a song in its album, if there is one.
    pub fn write_numbered(
        path: &Path,
        edit: &TagEdit,
        number: Option<u32>,
    ) -> Result<(), TagError> {
        Self::rewrite(path, |tag| {
            if let Some(number) = number {
                tag.set_track(number);
            }
            for (value, key) in [
                (&edit.title, ItemKey::TrackTitle),
                (&edit.artist, ItemKey::TrackArtist),
                (&edit.album, ItemKey::AlbumTitle),
                (&edit.genre, ItemKey::Genre),
                (&edit.year, ItemKey::RecordingDate),
            ] {
                let Some(value) = value else { continue };
                if key == ItemKey::RecordingDate {
                    tag.remove_key(ItemKey::Year);
                }
                tag.remove_key(key);
                if let Some(text) = clean(Some(value)) {
                    tag.insert_text(key, text);
                }
            }
        })
    }

    /// Replaces the front cover, or removes it when `image` is `None`.
    pub fn write_artwork(path: &Path, image: Option<Vec<u8>>) -> Result<(), TagError> {
        let picture = match image {
            None => None,
            Some(data) => {
                let (_, mime) = image_type(&data).ok_or(TagError::NotAnImage)?;
                Some(
                    Picture::unchecked(data)
                        .pic_type(PictureType::CoverFront)
                        .mime_type(mime)
                        .build(),
                )
            }
        };
        Self::rewrite(path, |tag| {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.remove_picture_type(PictureType::Other);
            if let Some(picture) = picture {
                tag.push_picture(picture);
            }
        })
    }

    /// Edits a copy and swaps it in, so that a crash or a full disk cannot damage the original.
    fn rewrite(path: &Path, change: impl FnOnce(&mut Tag)) -> Result<(), TagError> {
        let file = open(path)?;
        let kind = file.primary_tag_type();
        let mut tag = file.primary_tag().cloned().unwrap_or_else(|| {
            // Start from whatever other tag there is, so that nothing gets lost.
            let mut tag = file.first_tag().cloned().unwrap_or_else(|| Tag::new(kind));
            tag.re_map(kind);
            tag
        });
        drop(file);
        change(&mut tag);

        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let temp = path.with_file_name(format!(".rustycast-{}-{name}", std::process::id()));
        let result = (|| {
            fs::copy(path, &temp)?;
            tag.save_to_path(&temp, WriteOptions::default())
                .map_err(|e| TagError::Write(describe(&e)))?;
            File::open(&temp)?.sync_all()?;
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}
