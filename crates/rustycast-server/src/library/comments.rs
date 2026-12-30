use std::collections::{HashMap, HashSet};

use rustycast_store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::{ApiError, ApiResult};

pub const MAX_COMMENT_CHARS: usize = 2000;
const MAX_IMPORT_ROWS: usize = 10_000;

/// Normalizes line endings, trims outer whitespace and checks length and control characters.
pub fn clean_comment(raw: &str) -> ApiResult<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(ApiError::invalid("this text cannot contain control characters"));
    }
    if trimmed.chars().count() > MAX_COMMENT_CHARS {
        return Err(ApiError::invalid("this text is too long"));
    }
    Ok(trimmed.to_owned())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Folds case, accents, quote variants and whitespace while keeping punctuation and edition notes
/// such as `(Live)` or `(2021 Remaster)`.
fn fold_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        if ('\u{0300}'..='\u{036f}').contains(&c) {
            continue;
        }
        let mapped = match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            '’' | '‘' | '`' | '´' => '\'',
            '“' | '”' | '«' | '»' => '"',
            '–' | '—' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if mapped == ' ' {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(mapped);
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentImportAction {
    /// Track has no comment yet; the imported comment will be saved.
    Create,
    /// Track already had a different comment and `overwrite` is enabled.
    Overwrite,
    /// Track already has a different comment and is kept because `overwrite` is disabled.
    Protected,
    /// Track already has this exact comment.
    Unchanged,
    /// Row failed ID, artist, title or comment validation.
    Invalid,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CommentImportRow {
    /// 1-based data row number in the CSV, excluding the header.
    pub row: usize,
    pub track: Option<i64>,
    pub artist: String,
    pub title: String,
    pub comment: String,
    /// Existing comment in the library when the track matched.
    pub existing_comment: Option<String>,
    pub action: CommentImportAction,
    /// Why the row is `invalid`.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CommentImportReport {
    pub dry_run: bool,
    pub total: usize,
    /// Tracks written (when `dry_run` is false) or that would be written (when `dry_run` is true).
    pub changed: usize,
    pub create: usize,
    pub overwrite: usize,
    pub protected: usize,
    pub unchanged: usize,
    pub invalid: usize,
    pub rows: Vec<CommentImportRow>,
}

#[derive(Clone, Copy)]
struct Columns {
    id: usize,
    artist: usize,
    title: usize,
    comment: usize,
}

fn find_columns(headers: &csv::StringRecord) -> ApiResult<Columns> {
    let mut id = None;
    let mut artist = None;
    let mut title = None;
    let mut comment = None;
    for (i, raw) in headers.iter().enumerate() {
        match fold_text(raw).as_str() {
            "id pista" | "id_pista" | "track_id" | "track" | "id" if id.is_none() => id = Some(i),
            "artista" | "artist" if artist.is_none() => artist = Some(i),
            "titulo" | "title" | "cancion" if title.is_none() => title = Some(i),
            "comentario" | "comentario editorial" | "justificacion" | "comment"
                if comment.is_none() =>
            {
                comment = Some(i);
            }
            _ => {}
        }
    }
    match (id, artist, title, comment) {
        (Some(id), Some(artist), Some(title), Some(comment)) => {
            Ok(Columns { id, artist, title, comment })
        }
        _ => {
            Err(ApiError::invalid("the CSV needs columns for track ID, artist, title and comment"))
        }
    }
}

struct ParsedRow {
    row: usize,
    id: Option<i64>,
    artist: String,
    title: String,
    raw_comment: String,
}

/// Validates and previews or imports editorial comments from a CSV file.
pub fn import_comments_csv(
    store: &Store,
    csv_text: &str,
    visible_stations: Option<&[i64]>,
    dry_run: bool,
    overwrite: bool,
    skip_invalid: bool,
) -> ApiResult<CommentImportReport> {
    let csv_text = csv_text.strip_prefix('\u{feff}').unwrap_or(csv_text);
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(csv_text.as_bytes());
    let headers = reader
        .headers()
        .map_err(|e| ApiError::invalid(format!("the CSV could not be read: {e}")))?
        .clone();
    let cols = find_columns(&headers)?;

    let mut parsed = Vec::new();
    let mut id_counts: HashMap<i64, usize> = HashMap::new();
    for (index, record) in reader.records().enumerate() {
        let record =
            record.map_err(|e| ApiError::invalid(format!("the CSV could not be read: {e}")))?;
        if record.iter().all(|field| field.trim().is_empty()) {
            continue;
        }
        if parsed.len() >= MAX_IMPORT_ROWS {
            return Err(ApiError::invalid("at most 10000 entries at once"));
        }
        let get = |col: usize| record.get(col).unwrap_or_default();
        let id = get(cols.id).trim().parse::<i64>().ok().filter(|&n| n > 0);
        if let Some(id) = id {
            *id_counts.entry(id).or_insert(0) += 1;
        }
        parsed.push(ParsedRow {
            row: index + 1,
            id,
            artist: one_line(get(cols.artist)),
            title: one_line(get(cols.title)),
            raw_comment: get(cols.comment).to_owned(),
        });
    }
    if parsed.is_empty() {
        return Err(ApiError::invalid("the CSV contains no tracks"));
    }

    let unique_ids: Vec<i64> = id_counts.keys().copied().collect();
    let hidden: HashSet<i64> = match visible_stations {
        Some(stations) => {
            store.unusable_tracks(&unique_ids, stations, false)?.into_iter().collect()
        }
        None => HashSet::new(),
    };

    let mut rows = Vec::with_capacity(parsed.len());
    let (mut create, mut overwrite_count, mut protected, mut unchanged, mut invalid) =
        (0, 0, 0, 0, 0);

    for item in parsed {
        let cleaned = clean_comment(&item.raw_comment);
        let preview_comment = match &cleaned {
            Ok(text) => text.clone(),
            Err(_) => one_line(&item.raw_comment).chars().take(200).collect(),
        };
        let invalid_row = |problem: String| CommentImportRow {
            row: item.row,
            track: item.id,
            artist: item.artist.clone(),
            title: item.title.clone(),
            comment: preview_comment.clone(),
            existing_comment: None,
            action: CommentImportAction::Invalid,
            problem: Some(problem),
        };

        let Some(id) = item.id else {
            invalid += 1;
            rows.push(invalid_row("invalid track ID".into()));
            continue;
        };
        if id_counts.get(&id).copied().unwrap_or(0) > 1 {
            invalid += 1;
            rows.push(invalid_row("duplicate track ID in the CSV".into()));
            continue;
        }
        let comment = match cleaned {
            Ok(text) if text.is_empty() => {
                invalid += 1;
                rows.push(invalid_row("a comment is needed".into()));
                continue;
            }
            Ok(text) => text,
            Err(e) => {
                invalid += 1;
                rows.push(invalid_row(e.message));
                continue;
            }
        };
        if hidden.contains(&id) {
            invalid += 1;
            rows.push(invalid_row("not found".into()));
            continue;
        }
        let track = match store.track(id) {
            Ok(track) if track.trashed_at.is_none() => track,
            Ok(_) | Err(StoreError::NotFound) => {
                invalid += 1;
                rows.push(invalid_row("not found".into()));
                continue;
            }
            Err(e) => return Err(e.into()),
        };

        let artist_ok = fold_text(&item.artist) == fold_text(&track.artist);
        let title_ok = !item.title.is_empty() && fold_text(&item.title) == fold_text(&track.title);
        if !artist_ok || !title_ok {
            invalid += 1;
            let problem = match (artist_ok, title_ok) {
                (false, false) => {
                    format!("artist and title do not match (`{} — {}`)", track.artist, track.title)
                }
                (false, true) => format!("artist does not match (`{}`)", track.artist),
                (true, false) => format!("title does not match (`{}`)", track.title),
                (true, true) => unreachable!(),
            };
            rows.push(invalid_row(problem));
            continue;
        }

        let (action, existing_comment) = if track.comment == comment {
            unchanged += 1;
            (CommentImportAction::Unchanged, Some(track.comment))
        } else if track.comment.is_empty() {
            create += 1;
            (CommentImportAction::Create, None)
        } else if overwrite {
            overwrite_count += 1;
            (CommentImportAction::Overwrite, Some(track.comment))
        } else {
            protected += 1;
            (CommentImportAction::Protected, Some(track.comment))
        };

        rows.push(CommentImportRow {
            row: item.row,
            track: Some(id),
            artist: item.artist,
            title: item.title,
            comment,
            existing_comment,
            action,
            problem: None,
        });
    }

    let changed = if dry_run {
        create + overwrite_count
    } else {
        if invalid > 0 && !skip_invalid {
            return Err(ApiError::conflict("some rows did not pass validation"));
        }
        let updates: Vec<(i64, String)> = rows
            .iter()
            .filter(|r| {
                matches!(r.action, CommentImportAction::Create | CommentImportAction::Overwrite)
            })
            .filter_map(|r| r.track.map(|id| (id, r.comment.clone())))
            .collect();
        if updates.is_empty() { 0 } else { store.import_comments(&updates, overwrite)? }
    };

    Ok(CommentImportReport {
        dry_run,
        total: rows.len(),
        changed,
        create,
        overwrite: overwrite_count,
        protected,
        unchanged,
        invalid,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use rustycast_store::FileInfo;

    use super::*;

    fn test_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("test.db")).unwrap();
        (dir, store)
    }

    fn add_track(store: &Store, id: i64, artist: &str, title: &str) {
        let created = store
            .save_file(&FileInfo {
                path: format!("Songs/{id}.mp3"),
                size: 1000,
                artist: artist.into(),
                title: title.into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(created, id);
    }

    #[test]
    fn spanish_csv_validates_previews_and_protects_existing_comments() {
        let (_dir, store) = test_store();
        add_track(&store, 1, "B.J. Thomas", "Raindrops Keep Fallin' On My Head");
        add_track(&store, 2, "Aretha Franklin", "[You Make Me Feel Like] A Natural Woman [Mono]");
        add_track(&store, 3, "Ce\u{0301}line Dion", "Because You Loved Me");
        store.set_comment(2, "Nota previa escrita a mano.").unwrap();

        let csv = concat!(
            "\u{feff}Código,ID de lista,Lista,Hora,Noches de apertura,ID pista,Artista,Título,Duración,Energía,Comentario,Dato 1,Fuente 1\n",
            "A,121,Piano,19:00–20:00,Lunes,1,B.J. Thomas,Raindrops Keep Fallin’ On My Head,2:51,\"5,1\",El fraseo relajado conserva su optimismo.,GRAMMY,https://example.com\n",
            "B,122,Soul,19:00–20:00,Miércoles,2,Aretha Franklin,[You Make Me Feel Like] A Natural Woman [Mono],2:49,\"4,7\",Aretha transforma la intimidad del piano.,GRAMMY,https://example.com\n",
            "C,123,Pop,20:00–21:00,Viernes,3,Céline Dion,Because You Loved Me,3:27,\"5,0\",Comentario con acento precompuesto.,,",
        );

        let preview = import_comments_csv(&store, csv, None, true, false, false).unwrap();
        assert_eq!(
            (preview.total, preview.create, preview.protected, preview.invalid),
            (3, 2, 1, 0)
        );
        assert_eq!(preview.changed, 2);
        assert_eq!(store.track(1).unwrap().comment, "", "dry_run does not write");

        let applied = import_comments_csv(&store, csv, None, false, false, false).unwrap();
        assert_eq!((applied.changed, applied.protected), (2, 1));
        assert_eq!(store.track(1).unwrap().comment, "El fraseo relajado conserva su optimismo.");
        assert_eq!(store.track(2).unwrap().comment, "Nota previa escrita a mano.");
        assert_eq!(store.track(3).unwrap().comment, "Comentario con acento precompuesto.");

        let again = import_comments_csv(&store, csv, None, false, false, false).unwrap();
        assert_eq!((again.changed, again.unchanged, again.protected), (0, 2, 1));

        let replaced = import_comments_csv(&store, csv, None, false, true, false).unwrap();
        assert_eq!((replaced.changed, replaced.overwrite, replaced.unchanged), (1, 1, 2));
        assert_eq!(store.track(2).unwrap().comment, "Aretha transforma la intimidad del piano.");
    }

    #[test]
    fn mismatches_and_duplicates_stop_writes_unless_skipped() {
        let (_dir, store) = test_store();
        add_track(&store, 1, "Billy Joel", "Vienna");
        add_track(&store, 2, "Eagles", "Our House (2021 Remaster)");

        let mismatch_csv = concat!(
            "ID pista,Artista,Título,Comentario\n",
            "1,Billy Joel,Vienna,Comentario válido.\n",
            "2,Eagles,Our House (Live),Edición equivocada.\n",
        );
        let preview = import_comments_csv(&store, mismatch_csv, None, true, false, false).unwrap();
        assert_eq!((preview.create, preview.invalid), (1, 1));
        assert_eq!(
            preview.rows[1].problem.as_deref(),
            Some("title does not match (`Our House (2021 Remaster)`)")
        );

        let refused = import_comments_csv(&store, mismatch_csv, None, false, false, false);
        assert!(refused.is_err());
        assert_eq!(store.track(1).unwrap().comment, "", "nothing written when validation fails");

        let partial = import_comments_csv(&store, mismatch_csv, None, false, false, true).unwrap();
        assert_eq!((partial.changed, partial.invalid), (1, 1));
        assert_eq!(store.track(1).unwrap().comment, "Comentario válido.");
        assert_eq!(store.track(2).unwrap().comment, "");

        let duplicate_csv = concat!(
            "ID pista,Artista,Título,Comentario\n",
            "2,Eagles,Our House (2021 Remaster),Uno.\n",
            "2,Eagles,Our House (2021 Remaster),Dos.\n",
        );
        let dup = import_comments_csv(&store, duplicate_csv, None, false, false, true).unwrap();
        assert_eq!((dup.changed, dup.invalid), (0, 2));
        assert_eq!(store.track(2).unwrap().comment, "");
    }
}
