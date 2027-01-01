use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use rustycast_media::{
    Anchor, DOUBTFUL_BPM, DOUBTFUL_KEY, Grid, MusicalKey, RHYTHM_VERSION, Rhythm,
};
use rustycast_scheduler::{Candidate, Mix, artist_keys, title_key};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::db::{Json, Result, found, unique};
use crate::folders::{belongs, members, usable};
use crate::moods::{TrackMood, add_moods, has_mood};
use crate::{Store, StoreError, now};
use rustycast_cues::{Section, Structure};

/// Condition for tracks that can go on air.
pub(crate) const PLAYABLE: &str =
    "t.missing_since IS NULL AND t.trashed_at IS NULL AND t.analysis != 'failed'";

/// How long track `t` plays.
pub(crate) const SECONDS: &str = "(coalesce(t.cue_out, t.auto_cue_out, t.duration)
     - coalesce(t.cue_in, t.auto_cue_in, 0))";

/// The values that count.
pub(crate) const BPM: &str = "coalesce(t.bpm, t.tag_bpm, t.auto_bpm)";
pub(crate) const ENERGY: &str = "coalesce(t.energy, t.auto_energy)";
pub(crate) const KEY: &str = "coalesce(t.music_key, t.tag_key, t.auto_key)";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisState {
    Pending,
    Done,
    /// The file cannot be played. `error` says why.
    Failed,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Track {
    pub id: i64,
    /// Relative to the media folder, with `/` between folders.
    pub path: String,
    pub size: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<i32>,
    /// Editorial note for people managing the library. Files and the public page do not carry it.
    pub comment: String,
    pub has_artwork: bool,
    pub added_at: i64,
    /// The file has disappeared from the disk.
    pub missing: bool,
    pub trashed_at: Option<i64>,
    pub analysis: AnalysisState,
    /// Saved results remain done even in standard mode. Null when ineligible.
    pub deep: Option<crate::DeepState>,
    pub error: Option<String>,
    pub duration: Option<f64>,
    pub lufs: Option<f32>,
    pub true_peak: Option<f32>,
    /// Cue points found by the analysis, in seconds.
    pub auto: CuePoints,
    /// Cue points set by hand. They take precedence.
    pub manual: CuePoints,
    /// Correction on top of the automatic gain.
    pub gain_db: f32,
    pub tempo: Tempo,
    pub key: TrackKey,
    pub energy: TrackEnergy,
    pub moods: Vec<TrackMood>,
    /// How many listeners and people with an account like it.
    pub likes: i64,
    pub dislikes: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// Corrected by hand.
    Manual,
    /// From the tags of the file.
    Tag,
    Analysis,
}

/// Beats per minute.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema)]
pub struct Tempo {
    /// The one that counts: `manual`, else `tag`, else `auto`.
    pub value: Option<f64>,
    pub source: Option<ValueSource>,
    pub manual: Option<f64>,
    pub tag: Option<f64>,
    pub auto: Option<f64>,
    /// `value` was detected without much confidence.
    pub doubtful: bool,
}

/// Musical key in Camelot notation, for example `8A` for A minor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema)]
pub struct TrackKey {
    /// The one that counts: `manual`, else `tag`, else `auto`.
    #[schema(value_type = Option<String>)]
    pub value: Option<MusicalKey>,
    pub source: Option<ValueSource>,
    #[schema(value_type = Option<String>)]
    pub manual: Option<MusicalKey>,
    #[schema(value_type = Option<String>)]
    pub tag: Option<MusicalKey>,
    #[schema(value_type = Option<String>)]
    pub auto: Option<MusicalKey>,
    /// `value` was detected without much confidence.
    pub doubtful: bool,
}

/// How energetic a song is, from 1 (very calm) to 10.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct TrackEnergy {
    /// The one that counts: `manual`, else `auto`.
    pub value: Option<f32>,
    pub manual: Option<f32>,
    pub auto: Option<f32>,
    /// The first 20 seconds. A correction by hand moves both ends as well.
    pub start: Option<f32>,
    /// The last 20 seconds before the song dies away.
    pub end: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct CuePoints {
    pub cue_in: Option<f64>,
    pub cue_out: Option<f64>,
    /// Where the next track comes in.
    pub mix_at: Option<f64>,
}

impl Track {
    /// The cue points to play with.
    pub fn cue(&self) -> CuePoints {
        CuePoints {
            cue_in: self.manual.cue_in.or(self.auto.cue_in),
            cue_out: self.manual.cue_out.or(self.auto.cue_out),
            mix_at: self.manual.mix_at.or(self.auto.mix_at),
        }
    }
}

fn resolve<T>(
    manual: Option<T>,
    tag: Option<T>,
    auto: Option<T>,
) -> (Option<T>, Option<ValueSource>) {
    let from = |value: Option<T>, source| value.map(|v| (v, source));
    from(manual, ValueSource::Manual)
        .or_else(|| from(tag, ValueSource::Tag))
        .or_else(|| from(auto, ValueSource::Analysis))
        .unzip()
}

fn tempo(r: &Row) -> rusqlite::Result<Tempo> {
    let (manual, tag, auto) = (r.get("bpm")?, r.get("tag_bpm")?, r.get("auto_bpm")?);
    let (value, source) = resolve(manual, tag, auto);
    let doubtful =
        source == Some(ValueSource::Analysis) && r.get::<_, f32>("bpm_confidence")? < DOUBTFUL_BPM;
    Ok(Tempo { value, source, manual, tag, auto, doubtful })
}

fn musical_key(r: &Row) -> rusqlite::Result<TrackKey> {
    let read = |column: &str| -> rusqlite::Result<Option<MusicalKey>> {
        Ok(r.get::<_, Option<i64>>(column)?.and_then(MusicalKey::from_index))
    };
    let (manual, tag, auto) = (read("music_key")?, read("tag_key")?, read("auto_key")?);
    let (value, source) = resolve(manual, tag, auto);
    let doubtful =
        source == Some(ValueSource::Analysis) && r.get::<_, f32>("key_confidence")? < DOUBTFUL_KEY;
    Ok(TrackKey { value, source, manual, tag, auto, doubtful })
}

/// Of a row with the columns of `track`.
fn energy(r: &Row) -> rusqlite::Result<TrackEnergy> {
    let manual: Option<f32> = r.get("energy")?;
    let auto: Option<f32> = r.get("auto_energy")?;
    let edge = |column: &str| -> rusqlite::Result<Option<f32>> {
        let found: Option<f32> = r.get(column)?;
        Ok(match (manual, auto, found) {
            (Some(manual), Some(auto), Some(found)) => {
                let moved = (found + manual - auto).clamp(1.0, 10.0);
                Some((moved * 10.0).round() / 10.0)
            }
            _ => manual.or(found),
        })
    };
    Ok(TrackEnergy {
        value: manual.or(auto),
        manual,
        auto,
        start: edge("auto_energy_start")?,
        end: edge("auto_energy_end")?,
    })
}

fn reliable_tempo(tempo: &Tempo) -> bool {
    !tempo.doubtful
        && tempo.value.zip(tempo.auto).is_some_and(|(value, found)| {
            [0.5, 1.0, 2.0].iter().any(|octave| (value / (found * octave) - 1.0).abs() < 0.01)
        })
}

pub(crate) fn separation_tags(r: &Row) -> rusqlite::Result<rustycast_scheduler::Tags> {
    Ok(rustycast_scheduler::Tags::new(r.get_ref("album")?.as_str()?, r.get_ref("genre")?.as_str()?))
}

/// What `mix` needs.
pub(crate) fn mix_columns(with_structure: bool) -> String {
    let structure = if with_structure {
        "(SELECT coalesce(edited,data) FROM track_structure WHERE track=t.id AND t.analysis='done')"
    } else {
        "NULL"
    };
    format!(
        "t.id AS mix_track, {BPM} AS mix_bpm, {KEY} AS mix_key,
         t.energy, t.auto_energy, t.auto_energy_start, t.auto_energy_end,
         t.album, t.genre, t.bpm, t.tag_bpm, t.auto_bpm, t.bpm_confidence,
         coalesce(t.mix_at,t.auto_mix_at) - coalesce(t.cue_in,t.auto_cue_in,0.0) AS mix_point,
         coalesce(t.cue_in,t.auto_cue_in,0.0) AS start_at, t.cue_in IS NOT NULL AS manual_start,
         coalesce(t.cue_out,t.auto_cue_out,t.duration) AS end_at,
         t.mix_at IS NULL AND t.cue_out IS NULL AND t.auto_mix_at IS NOT NULL AS automatic_exit,
         {structure} AS structure,
         EXISTS(SELECT 1 FROM track_rhythm WHERE track=t.id AND length(grid) >= 8) AS has_grid"
    )
}

pub(crate) fn mix(r: &Row) -> rusqlite::Result<Mix> {
    Ok(mix_and_entries(r)?.0)
}

fn mix_and_entries(r: &Row) -> rusqlite::Result<(Mix, Arc<[Section]>)> {
    let TrackEnergy { start, end, value, manual, auto } = energy(r)?;
    let mut structure =
        r.get::<_, Option<Json<Structure>>>("structure")?.map(|v| v.0).unwrap_or_default();
    let from: f32 = r.get("start_at")?;
    let until: Option<f32> = r.get("end_at")?;
    let vocal_in = structure.vocal_in(from);
    let vocal_tail = until.and_then(|end| {
        structure.vocals.iter().rev().find(|v| v[0] < end).map(|v| (end - v[1]).max(0.))
    });
    let mix_point: Option<f32> = r.get("mix_point")?;
    let overlap = mix_point.zip(until).map(|(point, end)| (end - from - point).max(0.));
    let exit_at = mix_point.map(|p| from + p).or_else(|| until.map(|end| (end - 2.).max(from)));
    // The analyzer clamps a full-level ending to a 300 ms overlap. A longer
    // tail alone is insufficient evidence for a fade: check the measured fall.
    let automatic = r.get::<_, bool>("automatic_exit")?;
    let dry_end = automatic && overlap.is_some_and(|v| (0.28..=0.32).contains(&v));
    let fading_end = automatic
        && overlap.is_some_and(|v| v >= 1.5)
        && exit_at.zip(until).is_some_and(|(at, end)| {
            let before = structure.profile((at - 2.).max(from));
            let tail = structure.profile((end - 0.5).max(at));
            before.zip(tail).is_some_and(|(a, b)| a.level - b.level > 0.18 && b.level < 0.65)
        });
    structure.add_pickups(from);
    if r.get::<_, bool>("manual_start")? {
        structure.sections.clear();
    }
    if let Some((manual, auto)) = manual.zip(auto) {
        for profile in &mut structure.profiles {
            profile.energy = (profile.energy + manual - auto).clamp(1., 10.);
        }
        for point in &mut structure.sections {
            if let Some(profile) = &mut point.profile {
                profile.energy = (profile.energy + manual - auto).clamp(1., 10.);
            }
            point.energy = (point.energy + manual - auto).clamp(1., 10.);
        }
    }
    let tempo = tempo(r)?;
    Ok((
        Mix {
            track: r.get("mix_track")?,
            dry_end,
            fading_end,
            beat_start: reliable_tempo(&tempo)
                && structure.bars.iter().any(|&t| (t - from).abs() < 0.09)
                && structure.evidence.is_some_and(|e| e.bar >= 0.55)
                && structure.profile(from).is_some_and(|p| p.bass >= 0.25 && p.rhythm >= 0.4),
            evidence: structure.evidence,
            opening: structure.profile(from),
            exit: exit_at.and_then(|at| structure.profile(at)),
            overlap,
            start: from,
            vocal_in,
            first_line: structure.first_line(from),
            vocal_tail,
            continuous: false,
            reliable_beats: reliable_tempo(&tempo) && r.get("has_grid")?,
            energy: value,
            mix_at: mix_point,
            bpm: r.get("mix_bpm")?,
            key: r.get("mix_key")?,
            energy_start: start,
            energy_end: end,
        },
        structure.sections.into(),
    ))
}

pub(crate) fn columns() -> String {
    format!("t.*, {} AS deep", crate::deep::state())
}

/// Without moods and ratings, which `add_moods` fills in.
pub(crate) fn track(r: &Row) -> rusqlite::Result<Track> {
    let analysis: String = r.get("analysis")?;
    Ok(Track {
        id: r.get("id")?,
        path: r.get("path")?,
        size: r.get("size")?,
        title: r.get("title")?,
        artist: r.get("artist")?,
        album: r.get("album")?,
        genre: r.get("genre")?,
        year: r.get("year")?,
        comment: r.get("comment")?,
        has_artwork: r.get("has_artwork")?,
        added_at: r.get("added_at")?,
        missing: r.get::<_, Option<i64>>("missing_since")?.is_some(),
        trashed_at: r.get("trashed_at")?,
        deep: match r.get::<_, Option<String>>("deep")?.as_deref() {
            Some("done") => Some(crate::DeepState::Done),
            Some("queued") => Some(crate::DeepState::Queued),
            Some("eligible") => Some(crate::DeepState::Eligible),
            Some("excluded") => Some(crate::DeepState::Excluded),
            _ => None,
        },
        analysis: match analysis.as_str() {
            "done" => AnalysisState::Done,
            "failed" => AnalysisState::Failed,
            _ => AnalysisState::Pending,
        },
        error: r.get("error")?,
        duration: r.get("duration")?,
        lufs: r.get("lufs")?,
        true_peak: r.get("true_peak")?,
        auto: CuePoints {
            cue_in: r.get("auto_cue_in")?,
            cue_out: r.get("auto_cue_out")?,
            mix_at: r.get("auto_mix_at")?,
        },
        manual: CuePoints {
            cue_in: r.get("cue_in")?,
            cue_out: r.get("cue_out")?,
            mix_at: r.get("mix_at")?,
        },
        gain_db: r.get("gain_db")?,
        tempo: tempo(r)?,
        key: musical_key(r)?,
        energy: energy(r)?,
        moods: Vec::new(),
        likes: 0,
        dislikes: 0,
    })
}

/// What the scanner knows about a file.
#[derive(Clone, Debug, Default)]
pub struct FileInfo {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<i32>,
    pub has_artwork: bool,
    /// Tempo from the tags.
    pub bpm: Option<f64>,
    /// Key from the tags.
    pub key: Option<MusicalKey>,
}

/// What the database knows about a file.
#[derive(Clone, Debug)]
pub struct KnownFile {
    pub id: i64,
    pub size: i64,
    pub mtime: i64,
    pub missing: bool,
    pub content_hash: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct AnalysisResult {
    pub duration: f64,
    pub lufs: Option<f32>,
    pub true_peak: f32,
    pub cue: CuePoints,
    pub waveform: Vec<u8>,
    pub fingerprint: Vec<u32>,
    pub content_hash: Vec<u8>,
    pub rhythm: Rhythm,
    /// Tempo that the file says.
    pub tag_bpm: Option<f64>,
    /// Key that the file says.
    pub tag_key: Option<MusicalKey>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackSort {
    #[default]
    Title,
    Artist,
    Album,
    Path,
    Added,
    Duration,
    Tempo,
    Key,
    Energy,
    /// Likes minus dislikes.
    Rating,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackFilter {
    #[default]
    All,
    /// Not in any playlist.
    Unassigned,
    /// Missing files and files that cannot be played.
    Problems,
    /// Somebody likes them.
    Liked,
    /// Somebody does not like them.
    Disliked,
    DeepDone,
    DeepRunning,
    DeepQueued,
    DeepEligible,
    DeepExcluded,
    Trash,
}

#[derive(Clone, Debug, Default, Deserialize, IntoParams)]
#[serde(default)]
#[into_params(parameter_in = Query)]
pub struct TrackQuery {
    /// Words, or beginnings of words, from title, artist, album, genre or file name.
    pub search: String,
    /// Only this folder and its subfolders.
    pub folder: Option<String>,
    /// Leave out subfolders.
    pub direct: bool,
    /// Only tracks of this playlist.
    pub playlist: Option<i64>,
    /// Only tracks from folders that this station may use.
    pub station: Option<i64>,
    /// Only tracks from folders that one of these stations may use.
    #[serde(skip)]
    #[param(ignore)]
    pub visible_to: Option<Vec<i64>>,
    /// Lowest tempo. Tracks without one are left out.
    pub bpm_min: Option<f64>,
    /// Highest tempo.
    pub bpm_max: Option<f64>,
    /// Only tracks in this key, for example `8A`.
    pub key: Option<String>,
    /// With `key`: also the keys that mix well with it.
    pub compatible: bool,
    /// Only tracks with this mood.
    pub mood: Option<i64>,
    /// Populated from the worker pool, never supplied by clients.
    #[serde(skip)]
    #[param(ignore)]
    pub deep_running: Vec<i64>,
    pub filter: TrackFilter,
    pub sort: TrackSort,
    pub descending: bool,
    /// At most 500.
    pub limit: Option<u32>,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema)]
pub struct PlaylistEntry {
    pub track: i64,
    /// Chance to be chosen in a weighted playlist.
    pub weight: u32,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Folder {
    pub path: String,
    /// Tracks directly inside.
    pub tracks: i64,
    /// How long they last together, as far as it is known.
    pub seconds: f64,
    /// The only stations that may use this folder and those inside. Without a value, the folder has
    /// no limit of its own.
    pub stations: Option<Vec<i64>>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DuplicateGroup {
    /// The files are identical, not just the recording.
    pub exact: bool,
    pub similarity: f32,
    /// The suggested one to keep comes first.
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct LibraryStats {
    pub tracks: i64,
    pub seconds: f64,
    pub bytes: i64,
    pub pending: i64,
    pub failed: i64,
    pub missing: i64,
    pub trashed: i64,
    /// Playable tracks awaiting updated musical analysis.
    pub rhythm_pending: i64,
}

fn fingerprint(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// What the detector found, and what the file says.
fn write_rhythm(
    t: &rusqlite::Transaction,
    id: i64,
    tag_bpm: Option<f64>,
    tag_key: Option<MusicalKey>,
    r: &Rhythm,
) -> Result<()> {
    found(t.execute(
        "UPDATE track SET auto_bpm = ?2, bpm_confidence = ?3, auto_key = ?4, key_confidence = ?5,
         rhythm = ?6, tag_bpm = ?7, tag_key = ?8, auto_energy = ?9, auto_energy_start = ?10,
         auto_energy_end = ?11 WHERE id = ?1",
        params![
            id,
            r.bpm,
            r.bpm_confidence,
            r.key.map(MusicalKey::index),
            r.key_confidence,
            RHYTHM_VERSION,
            tag_bpm,
            tag_key.map(MusicalKey::index),
            r.energy.map(|e| e.whole),
            r.energy.map(|e| e.start),
            r.energy.map(|e| e.end)
        ],
    )?)?;
    // Reanalysis of the same file keeps both user corrections and model output.
    t.execute("DELETE FROM track_structure WHERE track=?1 AND identity IS NOT (SELECT content_hash FROM track WHERE id=?1)",[id])?;
    let edited:bool=t.query_row(
        "INSERT INTO track_structure (track,data,identity) VALUES (?1,?2,(SELECT content_hash FROM track WHERE id=?1))
         ON CONFLICT(track) DO UPDATE SET data=excluded.data RETURNING marks!='[]' OR model IS NOT NULL",
        params![id, Json(&r.structure)],|r|r.get(0))?;
    if edited {
        crate::guidance::rebuild(t, id)?;
    }
    let points = r.grid.anchors().iter().flat_map(|a| [a.time, a.bpm]);
    let grid: Vec<u8> = points.flat_map(f32::to_le_bytes).collect();
    t.execute(
        "INSERT OR REPLACE INTO track_rhythm VALUES (?1, ?2, ?3)",
        params![id, grid, r.bar_confidence],
    )?;
    Ok(())
}

/// Where the beats of a song are.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackBeats {
    pub grid: Grid,
    /// Whether the first beat of every bar is known.
    pub bars: bool,
}

/// Turns what somebody typed into a query that FTS5 accepts.
fn fts_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

pub(crate) fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

impl Store {
    /// Every file that is not in the trash.
    pub fn known_files(&self) -> Result<HashMap<String, KnownFile>> {
        self.read(|c| {
            let mut s = c.prepare(
                "SELECT path, id, size, mtime, missing_since IS NOT NULL, content_hash
                 FROM track WHERE trashed_at IS NULL",
            )?;
            let rows = s.query_map([], |r| {
                let file = KnownFile {
                    id: r.get(1)?,
                    size: r.get(2)?,
                    mtime: r.get(3)?,
                    missing: r.get(4)?,
                    content_hash: r.get(5)?,
                };
                Ok((r.get(0)?, file))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Adds a file, or updates it after a change on disk. A changed file is analyzed again.
    pub fn save_file(&self, f: &FileInfo) -> Result<i64> {
        self.write(|t| {
            Ok(t.prepare_cached(
                "INSERT INTO track (path, folder, size, mtime, title, artist, album, genre, year,
                                    has_artwork, added_at, tag_bpm, tag_key)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT (path) DO UPDATE SET
                    size = ?3, mtime = ?4, title = ?5, artist = ?6, album = ?7, genre = ?8, year = ?9,
                    has_artwork = ?10, tag_bpm = ?12, tag_key = ?13, missing_since = NULL,
                    analysis = 'pending', error = NULL, content_hash = NULL
                 RETURNING id",
            )?
            .query_row(
                params![
                    f.path,
                    folder_of(&f.path),
                    f.size,
                    f.mtime,
                    f.title,
                    f.artist,
                    f.album,
                    f.genre,
                    f.year,
                    f.has_artwork,
                    now(),
                    f.bpm,
                    f.key.map(MusicalKey::index)
                ],
                |r| r.get(0),
            )?)
        })
    }

    /// Updates tags without asking for a new analysis, because the audio is the same.
    pub fn save_tags(&self, id: i64, f: &FileInfo, content_hash: &[u8]) -> Result<()> {
        self.write(|t| {
            t.execute("UPDATE track_structure SET identity=?2 WHERE track=?1", params![id,content_hash])?;
            found(t.execute(
                "UPDATE track SET size = ?2, mtime = ?3, title = ?4, artist = ?5, album = ?6, genre = ?7,
                 year = ?8, has_artwork = ?9, content_hash = ?10, tag_bpm = ?11, tag_key = ?12
                 WHERE id = ?1",
                params![
                    id,
                    f.size,
                    f.mtime,
                    f.title,
                    f.artist,
                    f.album,
                    f.genre,
                    f.year,
                    f.has_artwork,
                    content_hash,
                    f.bpm,
                    f.key.map(MusicalKey::index)
                ],
            )?)
        })
    }

    /// The same file under another name. Keeps the track and everything that refers to it.
    pub fn move_track(&self, id: i64, path: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE track SET path = ?2, folder = ?3, missing_since = NULL WHERE id = ?1",
                params![id, path, folder_of(path)],
            )
            .map_err(unique("this file name"))
            .and_then(found)
        })
    }

    /// Follows a folder that was renamed on disk.
    pub fn move_folder(&self, from: &str, to: &str) -> Result<()> {
        self.write(|t| {
            // Left over from an earlier folder with this name.
            t.execute(
                "DELETE FROM folder_access WHERE folder = ?1
                 OR substr(folder, 1, length(?1) + 1) = ?1 || '/'",
                [to],
            )?;
            for (table, column) in [
                ("track", "path"),
                ("track", "folder"),
                ("playlist_folder", "folder"),
                ("folder_access", "folder"),
                ("download_batch", "folder"),
                ("watch", "folder"),
                ("split", "folder"),
                ("split", "target"),
            ] {
                t.execute(
                    &format!(
                        "UPDATE {table} SET {column} = ?2 || substr({column}, length(?1) + 1)
                         WHERE {column} = ?1 OR substr({column}, 1, length(?1) + 1) = ?1 || '/'"
                    ),
                    [from, to],
                )
                .map_err(unique("this folder"))?;
            }
            crate::rules::move_folder(t, from, to)
        })
    }

    /// Tracks and the paths where they were looked for. Those with another path by now stay.
    pub fn mark_missing(&self, tracks: &[(i64, &str)]) -> Result<()> {
        self.write(|t| {
            let mut s = t.prepare(
                "UPDATE track SET missing_since = ?3
                 WHERE id = ?1 AND path = ?2 AND missing_since IS NULL",
            )?;
            for (id, path) in tracks {
                s.execute(params![id, path, now()])?;
            }
            Ok(())
        })
    }

    pub fn mark_present(&self, ids: &[i64]) -> Result<()> {
        self.write(|t| {
            let mut s = t.prepare("UPDATE track SET missing_since = NULL WHERE id = ?1")?;
            for id in ids {
                s.execute([*id])?;
            }
            Ok(())
        })
    }

    /// The next track without analysis, the newest first, so that uploads are ready soon.
    pub fn next_unanalyzed(&self, except: &[i64]) -> Result<Option<(i64, String)>> {
        self.next_where("analysis = 'pending'", except)
    }

    /// The next track that an older detector has analyzed, or none.
    pub fn next_without_rhythm(&self, except: &[i64]) -> Result<Option<(i64, String)>> {
        self.next_where(&format!("analysis = 'done' AND rhythm < {RHYTHM_VERSION}"), except)
    }

    fn next_where(&self, condition: &str, except: &[i64]) -> Result<Option<(i64, String)>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT id, path FROM track
                 WHERE {condition} AND missing_since IS NULL AND trashed_at IS NULL
                 ORDER BY id DESC LIMIT ?1"
            ))?;
            let mut rows = s.query([except.len() as i64 + 1])?;
            while let Some(r) = rows.next()? {
                let id = r.get(0)?;
                if !except.contains(&id) {
                    return Ok(Some((id, r.get(1)?)));
                }
            }
            Ok(None)
        })
    }

    /// Adds what an older analysis did not look for. Nothing else changes. If the track no longer has
    /// this path, the file may be another one: `NotFound`, and the track waits for its turn as before.
    pub fn save_rhythm(
        &self,
        id: i64,
        path: &str,
        tag_bpm: Option<f64>,
        tag_key: Option<MusicalKey>,
        rhythm: &Rhythm,
    ) -> Result<()> {
        self.write(|t| {
            let same = "SELECT 1 FROM track WHERE id = ?1 AND path = ?2";
            if !t.prepare(same)?.exists(params![id, path])? {
                return Err(StoreError::NotFound);
            }
            write_rhythm(t, id, tag_bpm, tag_key, rhythm)
        })
    }

    /// Corrects tempo, key and energy by hand. `None` returns to the value of the file or the
    /// analysis.
    pub fn set_rhythm(
        &self,
        id: i64,
        bpm: Option<f64>,
        key: Option<MusicalKey>,
        energy: Option<f32>,
    ) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE track SET bpm = ?2, music_key = ?3, energy = ?4 WHERE id = ?1",
                params![id, bpm, key.map(MusicalKey::index), energy],
            )?)
        })
    }

    /// Saves what was found in the file at `path`. If the track no longer has this path, the file may
    /// be another one: `NotFound`, and the track waits for its turn as before.
    pub fn save_analysis(&self, id: i64, path: &str, a: &AnalysisResult) -> Result<()> {
        let print: Vec<u8> = a.fingerprint.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.write(|t| {
            found(t.execute(
                "UPDATE track SET analysis = 'done', error = NULL, duration = ?2, lufs = ?3, true_peak = ?4,
                 auto_cue_in = ?5, auto_cue_out = ?6, auto_mix_at = ?7, content_hash = ?8
                 WHERE id = ?1 AND path = ?9",
                params![
                    id,
                    a.duration,
                    a.lufs,
                    a.true_peak,
                    a.cue.cue_in,
                    a.cue.cue_out,
                    a.cue.mix_at,
                    a.content_hash,
                    path
                ],
            )?)?;
            t.execute("INSERT OR REPLACE INTO track_data VALUES (?1, ?2, ?3)", params![id, a.waveform, print])?;
            write_rhythm(t, id, a.tag_bpm, a.tag_key, &a.rhythm)?;
            t.execute("DELETE FROM duplicate WHERE (a = ?1 OR b = ?1) AND NOT dismissed", [id])?;
            Ok(())
        })
    }

    /// Takes a track out of circulation until its file changes or it is analyzed again. Does
    /// nothing if it no longer has the path that was tried.
    pub fn mark_failed(&self, id: i64, path: &str, error: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE track SET analysis = 'failed', error = ?3 WHERE id = ?1 AND path = ?2",
                params![id, path, error],
            )?;
            Ok(())
        })
    }

    pub fn reanalyze(&self, ids: &[i64]) -> Result<()> {
        self.write(|t| {
            let mut s =
                t.prepare("UPDATE track SET analysis = 'pending', error = NULL WHERE id = ?1")?;
            for id in ids {
                s.execute([*id])?;
            }
            Ok(())
        })
    }

    pub fn track(&self, id: i64) -> Result<Track> {
        self.read(|c| {
            let mut found = c
                .prepare_cached(&format!("SELECT {} FROM track t WHERE t.id = ?1", columns()))?
                .query_row([id], track)
                .optional()?
                .ok_or(StoreError::NotFound)?;
            add_moods(c, std::slice::from_mut(&mut found))?;
            Ok(found)
        })
    }

    pub fn track_by_path(&self, path: &str) -> Result<Option<Track>> {
        self.read(|c| {
            let mut found = c
                .prepare_cached(&format!("SELECT {} FROM track t WHERE t.path = ?1", columns()))?
                .query_row([path], track)
                .optional()?;
            add_moods(c, found.as_mut_slice())?;
            Ok(found)
        })
    }

    pub fn structure(&self, id: i64) -> Result<Structure> {
        self.read(|c|{
            let data = c.prepare_cached("SELECT coalesce(s.edited,s.data) FROM track_structure s JOIN track t ON s.track=t.id WHERE t.id=?1 AND t.analysis='done'")?
                .query_row([id],|r|r.get::<_,Json<Structure>>(0)).optional()?;
            Ok(data.map(|v|v.0).unwrap_or_default())
        })
    }

    pub fn waveform(&self, id: i64) -> Result<Vec<u8>> {
        self.read(|c| {
            c.query_row("SELECT waveform FROM track_data WHERE track = ?1", [id], |r| r.get(0))
                .optional()?
                .ok_or(StoreError::NotFound)
        })
    }

    pub fn set_cue(&self, id: i64, cue: &CuePoints, gain_db: f32) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE track SET cue_in = ?2, cue_out = ?3, mix_at = ?4, gain_db = ?5 WHERE id = ?1",
                params![id, cue.cue_in, cue.cue_out, cue.mix_at, gain_db],
            )?)
        })
    }

    /// Saves an editorial comment in the library without touching the audio file.
    pub fn set_comment(&self, id: i64, comment: &str) -> Result<()> {
        self.write(|t| {
            found(t.execute("UPDATE track SET comment = ?2 WHERE id = ?1", params![id, comment])?)
        })
    }

    /// Saves many editorial comments in one transaction. Without `overwrite`, tracks that already
    /// have a non-empty comment keep theirs.
    pub fn import_comments(&self, updates: &[(i64, String)], overwrite: bool) -> Result<usize> {
        self.write(|t| {
            let sql = if overwrite {
                "UPDATE track SET comment = ?2 WHERE id = ?1 AND trashed_at IS NULL AND comment != ?2"
            } else {
                "UPDATE track SET comment = ?2 WHERE id = ?1 AND trashed_at IS NULL AND comment = ''"
            };
            let mut s = t.prepare(sql)?;
            let mut changed = 0;
            for (id, comment) in updates {
                changed += s.execute(params![id, comment])?;
            }
            Ok(changed)
        })
    }

    /// Returns a page and the total number of matches.
    pub fn tracks(&self, q: &TrackQuery) -> Result<(Vec<Track>, i64)> {
        let mut args: Vec<Value> = vec![q.playlist.map_or(Value::Null, Value::Integer)];
        let mut from = "track t".to_owned();
        let mut conditions = vec![
            match q.filter {
                TrackFilter::Trash => "t.trashed_at IS NOT NULL",
                _ => "t.trashed_at IS NULL",
            }
            .to_owned(),
        ];
        if matches!(
            q.filter,
            TrackFilter::DeepRunning | TrackFilter::DeepQueued | TrackFilter::DeepEligible
        ) {
            args.push(Value::Text(serde_json::to_string(&q.deep_running)?));
            let op = if q.filter == TrackFilter::DeepRunning { "IN" } else { "NOT IN" };
            conditions.push(format!("t.id {op} (SELECT value FROM json_each(?{}))", args.len()));
        }
        match q.filter {
            TrackFilter::Unassigned => conditions
                .push(format!("NOT EXISTS (SELECT 1 FROM playlist p WHERE {})", belongs())),
            TrackFilter::Problems => {
                conditions.push("(t.missing_since IS NOT NULL OR t.analysis = 'failed')".into())
            }
            TrackFilter::Liked | TrackFilter::Disliked => conditions.push(format!(
                "EXISTS (SELECT 1 FROM rating r WHERE r.track = t.id AND r.likes = {})",
                (q.filter == TrackFilter::Liked) as u8
            )),
            TrackFilter::DeepDone => conditions.push(crate::deep::filter("done")),
            TrackFilter::DeepQueued => conditions.push(crate::deep::filter("queued")),
            TrackFilter::DeepEligible => conditions.push(crate::deep::filter("eligible")),
            TrackFilter::DeepExcluded => conditions.push(crate::deep::filter("excluded")),
            TrackFilter::All | TrackFilter::Trash | TrackFilter::DeepRunning => {}
        }
        if q.playlist.is_some() {
            from = format!("({}) m JOIN track t ON t.id = m.id", members());
        }
        if let Some(station) = q.station {
            args.push(Value::Integer(station));
            conditions.push(usable(&format!("= ?{}", args.len())));
        }
        if let Some(stations) = &q.visible_to {
            args.push(Value::Text(serde_json::to_string(stations)?));
            conditions.push(usable(&format!("IN (SELECT value FROM json_each(?{}))", args.len())));
        }
        if let Some(query) = fts_query(&q.search) {
            args.push(Value::Text(query));
            conditions.push(format!(
                "t.id IN (SELECT rowid FROM track_search WHERE track_search MATCH ?{})",
                args.len()
            ));
        }
        if let Some(folder) = &q.folder {
            args.push(Value::Text(folder.clone()));
            let n = args.len();
            conditions.push(match (q.direct, folder.is_empty()) {
                (true, _) => format!("t.folder = ?{n}"),
                (false, true) => format!("?{n} = ''"),
                (false, false) => {
                    format!(
                        "(t.folder = ?{n} OR substr(t.folder, 1, length(?{n}) + 1) = ?{n} || '/')"
                    )
                }
            });
        }
        for (limit, sign) in [(q.bpm_min, ">="), (q.bpm_max, "<=")] {
            if let Some(limit) = limit {
                args.push(Value::Real(limit));
                conditions.push(format!("{BPM} {sign} ?{}", args.len()));
            }
        }
        if let Some(text) = &q.key {
            let keys: Vec<String> = match MusicalKey::parse(text) {
                Some(key) if q.compatible => {
                    key.compatible().iter().map(|k| k.index().to_string()).collect()
                }
                Some(key) => vec![key.index().to_string()],
                None => Vec::new(),
            };
            conditions.push(format!("{KEY} IN ({})", keys.join(", ")));
        }
        if let Some(mood) = q.mood {
            args.push(Value::Integer(mood));
            conditions.push(format!(
                "EXISTS (SELECT 1 FROM mood m WHERE m.id = ?{} AND {})",
                args.len(),
                has_mood()
            ));
        }
        let direction = if q.descending { "DESC" } else { "ASC" };
        let order = match q.sort {
            // A playlist has an order of its own.
            TrackSort::Title if q.playlist.is_some() => format!("m.position, t.path {direction}"),
            TrackSort::Title => format!("t.title COLLATE NOCASE {direction}"),
            TrackSort::Artist => format!("t.artist COLLATE NOCASE {direction}, t.album, t.path"),
            TrackSort::Album => format!("t.album COLLATE NOCASE {direction}, t.path"),
            TrackSort::Path => format!("t.path COLLATE NOCASE {direction}"),
            TrackSort::Added => format!("t.added_at {direction}, t.id {direction}"),
            TrackSort::Duration => format!("t.duration {direction}"),
            TrackSort::Tempo => format!("{BPM} IS NULL, {BPM} {direction}, t.title COLLATE NOCASE"),
            TrackSort::Key => format!("{KEY} IS NULL, {KEY} {direction}, t.title COLLATE NOCASE"),
            TrackSort::Energy => {
                format!("{ENERGY} IS NULL, {ENERGY} {direction}, t.title COLLATE NOCASE")
            }
            // Among equals, those that more people rated say more.
            TrackSort::Rating => format!(
                "(SELECT coalesce(sum(2 * likes - 1), 0) FROM rating r WHERE r.track = t.id) {direction},
                 (SELECT count(*) FROM rating r WHERE r.track = t.id) DESC, t.title COLLATE NOCASE"
            ),
        };
        let conditions = conditions.join(" AND ");
        self.read(|c| {
            // `?1 IS ?1` keeps the parameter in use when there is no playlist.
            let total = c
                .prepare_cached(&format!(
                    "SELECT count(*) FROM {from} WHERE ?1 IS ?1 AND {conditions}"
                ))?
                .query_row(params_from_iter(&args), |r| r.get(0))?;
            let mut page: Vec<Track> = c
                .prepare_cached(&format!(
                    "SELECT {} FROM {from} WHERE ?1 IS ?1 AND {conditions}
                     ORDER BY {order}, t.id LIMIT {} OFFSET {}",
                    columns(),
                    q.limit.unwrap_or(100).clamp(1, 500),
                    q.offset
                ))?
                .query_map(params_from_iter(&args), track)?
                .collect::<rusqlite::Result<_>>()?;
            add_moods(c, &mut page)?;
            Ok((page, total))
        })
    }

    /// Folders with tracks, and how many are directly inside.
    pub fn track_folders(&self) -> Result<HashMap<String, (i64, f64)>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT folder, count(*), total(duration) FROM track WHERE trashed_at IS NULL
                 GROUP BY folder",
            )?;
            let rows = s.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Tracks in a folder and in those inside.
    pub fn tracks_inside(&self, folder: &str) -> Result<Vec<i64>> {
        self.read(|c| {
            let mut s = c.prepare(
                "SELECT id FROM track WHERE trashed_at IS NULL
                 AND (folder = ?1 OR substr(folder, 1, length(?1) + 1) = ?1 || '/')",
            )?;
            Ok(s.query_map([folder], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn library_stats(&self) -> Result<LibraryStats> {
        self.read(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT count(*) FILTER (WHERE trashed_at IS NULL),
                        coalesce(sum(duration) FILTER (WHERE trashed_at IS NULL), 0.0),
                        coalesce(sum(size) FILTER (WHERE trashed_at IS NULL), 0),
                        count(*) FILTER (WHERE trashed_at IS NULL AND missing_since IS NULL AND analysis = 'pending'),
                        count(*) FILTER (WHERE trashed_at IS NULL AND missing_since IS NULL AND analysis = 'failed'),
                        count(*) FILTER (WHERE trashed_at IS NULL AND missing_since IS NOT NULL),
                        count(*) FILTER (WHERE trashed_at IS NOT NULL),
                        count(*) FILTER (WHERE trashed_at IS NULL AND missing_since IS NULL
                                         AND analysis = 'done' AND rhythm < {RHYTHM_VERSION})
                     FROM track"),
                [],
                |r| {
                    Ok(LibraryStats {
                        tracks: r.get(0)?,
                        seconds: r.get(1)?,
                        bytes: r.get(2)?,
                        pending: r.get(3)?,
                        failed: r.get(4)?,
                        missing: r.get(5)?,
                        trashed: r.get(6)?,
                        rhythm_pending: r.get(7)?,
                    })
                },
            )?)
        })
    }

    /// Marks a track as deleted. `path` is its new place in the trash.
    pub fn trash_track(&self, id: i64, path: &str) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE track SET trashed_at = ?2, path = ?3 WHERE id = ?1",
                params![id, now(), path],
            )?)
        })
    }

    pub fn restore_track(&self, id: i64, path: &str) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE track SET trashed_at = NULL, missing_since = NULL, path = ?2, folder = ?3 WHERE id = ?1",
                params![id, path, folder_of(path)],
            )
            .map_err(unique("this file name"))
            .and_then(found)
        })
    }

    pub fn forget_track(&self, id: i64) -> Result<()> {
        self.write(|t| found(t.execute("DELETE FROM track WHERE id = ?1", [id])?))
    }

    pub fn trashed_before(&self, time: i64) -> Result<Vec<(i64, String)>> {
        self.read(|c| {
            let mut s = c.prepare("SELECT id, path FROM track WHERE trashed_at < ?1")?;
            Ok(s.query_map([time], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Hands over all fingerprints, one at a time.
    pub fn each_fingerprint(&self, mut f: impl FnMut(i64, Vec<u32>)) -> Result<()> {
        self.read(|c| {
            let mut s = c.prepare("SELECT track, fingerprint FROM track_data")?;
            let mut rows = s.query([])?;
            while let Some(r) = rows.next()? {
                f(r.get(0)?, fingerprint(r.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?));
            }
            Ok(())
        })
    }

    pub fn fingerprint(&self, track: i64) -> Result<Vec<u32>> {
        self.read(|c| {
            c.query_row("SELECT fingerprint FROM track_data WHERE track = ?1", [track], |r| {
                Ok(fingerprint(r.get_ref(0)?.as_blob()?))
            })
            .optional()?
            .ok_or(StoreError::NotFound)
        })
    }

    /// Links `id` to files with the same content and to the given similar recordings.
    pub fn save_duplicates(&self, id: i64, similar: &[(i64, f32)]) -> Result<bool> {
        self.write(|t| {
            let mut n = 0;
            for (other, similarity) in similar.iter().filter(|s| s.0 != id) {
                n += t.execute(
                    "INSERT OR IGNORE INTO duplicate (a, b, similarity, exact)
                     SELECT min(?1, ?2), max(?1, ?2), ?3, 0
                     WHERE EXISTS (SELECT 1 FROM track WHERE id = ?2 AND trashed_at IS NULL)",
                    params![id, other, similarity],
                )?;
            }
            n += t.execute(
                "INSERT INTO duplicate (a, b, similarity, exact)
                 SELECT min(t.id, o.id), max(t.id, o.id), 1, 1 FROM track t
                 JOIN track o ON o.content_hash = t.content_hash AND o.id != t.id AND o.trashed_at IS NULL
                 WHERE t.id = ?1
                 ON CONFLICT (a, b) DO UPDATE SET exact = 1, similarity = 1",
                [id],
            )?;
            Ok(n > 0)
        })
    }

    pub fn duplicates(&self) -> Result<Vec<DuplicateGroup>> {
        let pairs: Vec<(i64, i64, f32, bool)> = self.read(|c| {
            let mut s = c.prepare(
                "SELECT d.a, d.b, d.similarity, d.exact FROM duplicate d
                 JOIN track a ON a.id = d.a JOIN track b ON b.id = d.b
                 WHERE NOT d.dismissed AND a.trashed_at IS NULL AND b.trashed_at IS NULL
                 AND a.missing_since IS NULL AND b.missing_since IS NULL ORDER BY d.a",
            )?;
            let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        // Join pairs that share a track.
        let mut groups: Vec<(Vec<i64>, f32, bool)> = Vec::new();
        for (a, b, similarity, exact) in pairs {
            let (joined, rest) =
                groups.into_iter().partition::<Vec<_>, _>(|g| g.0.contains(&a) || g.0.contains(&b));
            groups = rest;
            let mut group = (vec![a, b], similarity, exact);
            for g in joined {
                group.0.extend(g.0);
                group.1 = group.1.min(g.1);
                group.2 &= g.2;
            }
            group.0.sort_unstable();
            group.0.dedup();
            groups.push(group);
        }
        groups
            .into_iter()
            .map(|(ids, similarity, exact)| {
                let mut tracks =
                    ids.iter().map(|id| self.track(*id)).collect::<Result<Vec<_>>>()?;
                let quality = |t: &Track| {
                    let lossless = ["flac", "wav", "aiff", "aif"]
                        .iter()
                        .any(|e| t.path.to_ascii_lowercase().ends_with(&format!(".{e}")));
                    let rate = t.size as f64 / t.duration.unwrap_or(1.0).max(1.0);
                    (lossless, rate as i64, -t.added_at)
                };
                tracks.sort_by_key(|t| std::cmp::Reverse(quality(t)));
                Ok(DuplicateGroup { exact, similarity, tracks })
            })
            .collect()
    }

    /// These tracks are different after all.
    pub fn dismiss_duplicates(&self, ids: &[i64]) -> Result<()> {
        self.write(|t| {
            let mut s = t.prepare("UPDATE duplicate SET dismissed = 1 WHERE a = ?1 AND b = ?2")?;
            for a in ids {
                for b in ids {
                    s.execute([a, b])?;
                }
            }
            Ok(())
        })
    }

    /// Tracks that were added to a playlist one by one, in order.
    pub fn playlist_entries(&self, playlist: i64) -> Result<Vec<PlaylistEntry>> {
        self.read(|c| {
            let mut s = c.prepare_cached(
                "SELECT track, weight FROM playlist_track
                 WHERE playlist = (SELECT coalesce(source, id) FROM playlist WHERE id = ?1)
                 ORDER BY position",
            )?;
            let rows = s.query_map([playlist], |r| {
                Ok(PlaylistEntry { track: r.get(0)?, weight: r.get(1)? })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// The beats of a song, if they can be relied on.
    pub fn beats(&self, track: &Track) -> Result<Option<TrackBeats>> {
        if !reliable_tempo(&track.tempo) {
            return Ok(None);
        }
        self.read(|c| {
            let sql = "SELECT grid, bar_confidence FROM track_rhythm WHERE track = ?1";
            let row = c
                .prepare_cached(sql)?
                .query_row([track.id], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, f32>(1)?)));
            Ok(row.optional()?.and_then(|(bytes, confidence)| decode_beats(&bytes, confidence)))
        })
    }

    /// Load only the requested reliable tracks once, even across shared playlists.
    pub fn beat_library(&self, ids: &[i64]) -> Result<HashMap<i64, BeatData>> {
        self.read(|c| {
            let mut statement = c.prepare_cached(
                "SELECT t.id, r.grid, r.bar_confidence, coalesce(t.cue_out,t.auto_cue_out),
                        t.mix_at, coalesce(t.mix_at,t.auto_mix_at), coalesce(s.edited,s.data)
                 FROM json_each(?1) ids JOIN track t ON t.id=ids.value
                 JOIN track_rhythm r ON r.track=t.id
                 LEFT JOIN track_structure s ON s.track=t.id AND t.analysis='done'",
            )?;
            let mut data = HashMap::new();
            let mut rows = statement.query([Json(ids)])?;
            while let Some(r) = rows.next()? {
                let Some(beats) = decode_beats(&r.get::<_, Vec<u8>>(1)?, r.get(2)?) else {
                    continue;
                };
                let structure =
                    r.get::<_, Option<Json<Structure>>>(6)?.map(|s| s.0).unwrap_or_default();
                data.insert(
                    r.get(0)?,
                    BeatData {
                        beats,
                        end: r.get(3)?,
                        manual: r.get(4)?,
                        mix_at: r.get(5)?,
                        profiles: structure.profiles.into(),
                        phrases: structure.phrases,
                    },
                );
            }
            Ok(data)
        })
    }

    /// Playable tracks of a playlist, in order.
    pub fn candidates(&self, playlist: i64) -> Result<Vec<Candidate>> {
        self.candidates_with_entries(playlist, true)
    }

    /// Avoid reading and decoding the section maps for stations using original starts.
    pub fn candidates_with_entries(
        &self,
        playlist: i64,
        with_structure: bool,
    ) -> Result<Vec<Candidate>> {
        self.personalized_candidates(playlist, with_structure, false)
    }

    pub fn personalized_candidates(
        &self,
        playlist: i64,
        with_structure: bool,
        learn: bool,
    ) -> Result<Vec<Candidate>> {
        let learn = learn && with_structure;
        let examples = if learn {
            "(SELECT data FROM track_structure WHERE track=t.id AND marks!='[]')"
        } else {
            "NULL"
        };
        let corrections = if learn {
            "(SELECT marks FROM track_structure WHERE track=t.id AND marks!='[]')"
        } else {
            "NULL"
        };
        let mut calibration = crate::guidance::Calibration::default();
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT t.id, t.artist, t.title, m.weight,
                    coalesce(t.cue_out, t.auto_cue_out, t.duration, 180.0) - coalesce(t.cue_in, t.auto_cue_in, 0.0),
                    {}, {examples} AS example, {corrections} AS corrections
                 FROM ({}) m JOIN track t ON t.id = m.id WHERE {PLAYABLE}
                 ORDER BY m.position, t.path",
                mix_columns(with_structure),
                members()
            ))?;
            let rows = s.query_map([playlist], |r| {
                let (mix,entries)=mix_and_entries(r)?;
                let manual:Option<f32>=r.get("energy")?;
                if learn {
                    let raw=r.get::<_,Option<Json<Structure>>>("example")?.map(|v|v.0).unwrap_or_default();
                    let marks=r.get::<_,Option<Json<Vec<rustycast_cues::Mark>>>>("corrections")?.map(|v|v.0).unwrap_or_default();
                    calibration.observe(r.get("auto_energy")?,manual,&marks,&raw.sections);
                }
                Ok((Candidate {
                    entries,
                    tags: separation_tags(r)?,
                    id: r.get(0)?,
                    artists: artist_keys(r.get_ref(1)?.as_str()?),
                    title: Arc::from(title_key(r.get_ref(2)?.as_str()?)),
                    weight: r.get(3)?,
                    seconds: r.get(4)?,
                    mix,
                },manual.is_some()))
            })?;
            let rows=rows.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.into_iter().map(|(mut track,manual)|{
                if learn {calibration.adjust(&mut track,manual);}
                track
            }).collect())
        })
    }

    /// Tracks that guests may request from a station.
    pub fn requestable(
        &self,
        station: i64,
        search: &str,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<Track>, i64)> {
        let query = fts_query(search);
        let sql = format!(
            "FROM track t WHERE {PLAYABLE} AND t.duration IS NOT NULL
             AND (?2 IS NULL OR t.id IN (SELECT rowid FROM track_search WHERE track_search MATCH ?2))
             AND EXISTS (
                SELECT 1 FROM playlist p WHERE p.station = ?1 AND p.enabled
                AND json_extract(p.settings, '$.requestable') AND NOT json_extract(p.settings, '$.jingle')
                AND {})",
            belongs()
        );
        self.read(|c| {
            let total = c
                .prepare_cached(&format!("SELECT count(*) {sql}"))?
                .query_row(params![station, query], |r| r.get(0))?;
            let mut page: Vec<Track> = c
                .prepare_cached(&format!(
                    "SELECT {} {sql} ORDER BY t.artist COLLATE NOCASE, t.title COLLATE NOCASE LIMIT ?3 OFFSET ?4",columns()
                ))?
                .query_map(params![station, query, limit.min(100), offset], track)?
                .collect::<rusqlite::Result<_>>()?;
            add_moods(c, &mut page)?;
            Ok((page, total))
        })
    }

    pub fn is_requestable(&self, station: i64, track: i64) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM playlist p JOIN track t ON t.id = ?2
                     WHERE p.station = ?1 AND p.enabled AND {PLAYABLE} AND t.duration IS NOT NULL
                     AND json_extract(p.settings, '$.requestable')
                     AND NOT json_extract(p.settings, '$.jingle') AND {})",
                    belongs()
                ),
                [station, track],
                |r| r.get(0),
            )?)
        })
    }
}

#[derive(Debug)]
pub struct BeatData {
    pub beats: TrackBeats,
    pub end: Option<f64>,
    pub manual: Option<f64>,
    pub mix_at: Option<f64>,
    pub profiles: Arc<[rustycast_cues::Profile]>,
    pub phrases: Vec<f32>,
}

fn decode_beats(bytes: &[u8], confidence: f32) -> Option<TrackBeats> {
    let number = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let anchors = bytes
        .chunks_exact(8)
        .map(|b| Anchor { time: number(&b[..4]), bpm: number(&b[4..]) })
        .collect::<Vec<_>>();
    let valid = |a: &Anchor| a.time.is_finite() && (20.0..=400.0).contains(&a.bpm);
    (!anchors.is_empty() && anchors.iter().all(valid))
        .then(|| TrackBeats { grid: Grid::new(anchors), bars: confidence > 0.0 })
}
