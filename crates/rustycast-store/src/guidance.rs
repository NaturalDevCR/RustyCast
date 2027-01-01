//! Keep listener edits and optional model results independent of the raw measurements.
use crate::{
    Store, StoreError,
    db::{Json, Result, found},
};
use rusqlite::{OptionalExtension, Transaction, params};
use rustycast_cues::{Deep, Mark, SectionKind, Structure};

pub(crate) fn rebuild(t: &Transaction, id: i64) -> Result<()> {
    let mut data = t.query_row(
        "SELECT data,marks,model,active FROM track_structure WHERE track=?1",
        [id],
        |r| {
            let mut map = r.get::<_, Json<Structure>>(0)?.0;
            map.marks = r.get::<_, Json<Vec<Mark>>>(1)?.0;
            if let Some(model) = r.get::<_, Option<Json<Deep>>>(2)? {
                map.cached = true;
                map.separator = Some(model.0.separator);
                if r.get(3)? {
                    map.apply_deep(&model.0);
                }
            }
            Ok(map)
        },
    )?;
    data.apply_marks();
    let custom = (!data.marks.is_empty() || data.cached).then_some(Json(&data));
    t.execute("UPDATE track_structure SET edited=?2 WHERE track=?1", params![id, custom])?;
    Ok(())
}

impl Store {
    pub fn mark_sections(&self, id: i64, marks: &[Mark]) -> Result<()> {
        self.write(|t|{
            found(t.execute("UPDATE track_structure SET marks=?2 WHERE track=?1 AND EXISTS(SELECT 1 FROM track WHERE id=?1 AND analysis='done')",params![id,Json(marks)])?)?;
            rebuild(t,id)
        })
    }

    pub fn audio_identity(&self, id: i64) -> Result<Vec<u8>> {
        self.read(|c| c.query_row("SELECT content_hash FROM track WHERE id=?1 AND analysis='done' AND content_hash IS NOT NULL",[id],|r|r.get(0)).optional()?.ok_or(StoreError::NotFound))
    }

    pub fn clear_stem_cache(&self) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE track_structure SET model=json_remove(model,'$.stem_digest')
                WHERE json_extract(model,'$.stem_digest') IS NOT NULL",
                [],
            )?;
            Ok(())
        })
    }

    /// Only the current recording and its active analysis can supply an outro.
    pub fn stem_identity(&self, id: i64) -> Result<Option<(Vec<u8>, String)>> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT t.content_hash, json_extract(s.model,'$.stem_digest')
             FROM track t JOIN track_structure s ON s.track=t.id
             WHERE t.id=?1 AND t.analysis='done' AND s.active AND t.content_hash IS NOT NULL
             AND json_extract(s.model,'$.stem_digest') IS NOT NULL",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
    }

    pub fn use_model(
        &self,
        id: i64,
        hash: &[u8],
        active: bool,
        model: Option<&Deep>,
    ) -> Result<()> {
        self.write(|t|{
            found(t.execute("UPDATE track_structure SET active=?3, model=coalesce(?4,model)
                WHERE track=?1 AND EXISTS(SELECT 1 FROM track WHERE id=?1 AND content_hash=?2 AND analysis='done')
                AND (NOT ?3 OR coalesce(?4,model) IS NOT NULL)",params![id,hash,active,model.map(Json)])?)?;
            // A manual selection can also complete or cancel a paused queue entry.
            t.execute("DELETE FROM deep_queue WHERE track=?1", [id])?;
            rebuild(t,id)
        })
    }
}

/// Learn only within a playlist, once per track and category. No personal
/// information or audio is stored. Removing a correction also removes its vote.
#[derive(Default)]
pub(crate) struct Calibration {
    energy: [(f32, u32); 3],
    entries: [(i32, u32); 4],
}
fn band(energy: f32) -> usize {
    if energy < 4. {
        0
    } else if energy < 7. {
        1
    } else {
        2
    }
}
fn group(k: Option<SectionKind>) -> usize {
    match k {
        Some(SectionKind::Verse | SectionKind::Chorus | SectionKind::PreChorus) => 0,
        Some(SectionKind::Rhythm | SectionKind::Drop) => 1,
        Some(_) => 2,
        None => 3,
    }
}
impl Calibration {
    pub fn observe(
        &mut self,
        energy: Option<f32>,
        manual: Option<f32>,
        marks: &[Mark],
        raw: &[rustycast_cues::Section],
    ) {
        if let Some((auto, given)) = energy.zip(manual) {
            let (total, n) = &mut self.energy[band(auto)];
            *total += (given - auto).clamp(-2., 2.);
            *n += 1;
        }
        let mut votes = [0_i32; 4];
        for m in marks {
            let near = raw.iter().find(|s| (s.time - m.time).abs() < 0.75).map(|s| s.kind);
            if m.kind.is_some() {
                votes[group(m.kind)] += 1;
            }
            if near.is_some() && near != m.kind {
                votes[group(near)] -= 1;
            }
        }
        for (v, (sum, n)) in votes.into_iter().zip(&mut self.entries) {
            if v != 0 {
                *sum += v.signum();
                *n += 1;
            }
        }
    }
    pub fn adjust(&self, c: &mut rustycast_scheduler::Candidate, manual: bool) {
        if let Some(e) = c.mix.energy.filter(|_| !manual) {
            let (sum, n) = self.energy[band(e)];
            if n >= 5 {
                let shift = (sum / (n as f32 + 5.)).clamp(-1., 1.);
                for p in [&mut c.mix.energy, &mut c.mix.energy_start, &mut c.mix.energy_end]
                    .into_iter()
                    .flatten()
                {
                    *p = (*p + shift).clamp(1., 10.);
                }
                for profile in [&mut c.mix.opening, &mut c.mix.exit].into_iter().flatten() {
                    profile.energy = (profile.energy + shift).clamp(1., 10.);
                }
                for point in std::sync::Arc::make_mut(&mut c.entries) {
                    if let Some(profile) = &mut point.profile {
                        profile.energy = (profile.energy + shift).clamp(1., 10.);
                    }
                    point.energy = (point.energy + shift).clamp(1., 10.);
                }
            }
        }
        for point in std::sync::Arc::make_mut(&mut c.entries) {
            let (sum, n) = self.entries[group(Some(point.kind))];
            if !point.manual && n >= 3 && point.confidence >= 0.55 {
                point.confidence = (point.confidence + 0.15 * sum as f32 / n as f32).clamp(0., 1.);
            }
        }
    }
}

impl Store {
    /// Explicit batches can upgrade an older result. Automatic imports never
    /// replace existing analyses. Selected tracks can also repair lost stem files.
    pub fn queue_deep(
        &self,
        tracks: Option<&[i64]>,
        folder: Option<&str>,
        running: &[i64],
        upgrade: bool,
    ) -> Result<usize> {
        self.write(|t| {
            let needs = if !upgrade {
                "s.model IS NULL".to_string()
            } else {
                let selected = tracks.is_some();
                format!("(s.model IS NULL OR coalesce(json_extract(s.model,'$.separator'),'demucs') !=
                   coalesce((SELECT json_extract(value,'$.separator') FROM setting WHERE key='deep'),'demucs')
                   OR ((SELECT json_extract(value,'$.stems') FROM setting WHERE key='deep')=1
                       AND ({selected} OR json_extract(s.model,'$.stem_digest') IS NULL)))")
            };
            let sql = format!("INSERT OR IGNORE INTO deep_queue(track,identity)
                SELECT t.id,t.content_hash FROM track t JOIN track_structure s ON s.track=t.id
                WHERE {needs} AND t.content_hash IS NOT NULL AND t.analysis='done'
                AND t.duration BETWEEN 30 AND 600 AND t.trashed_at IS NULL AND t.missing_since IS NULL
                AND t.id NOT IN (SELECT value FROM json_each(?1)) AND NOT {}",crate::deep::EXCLUDED);
            if let Some(ids) = tracks {
                let mut insert = t.prepare(&format!("{sql} AND t.id=?2"))?;
                let mut count = 0;
                for id in ids {
                    count += insert.execute(params![Json(running),id])?;
                }
                Ok(count)
            } else {
                Ok(t.execute(&format!("{sql} AND (?2 IS NULL OR t.folder=?2 OR substr(t.folder,1,length(?2)+1)=?2||'/') ORDER BY t.id"),params![Json(running),folder])?)
            }
        })
    }

    pub fn deep_pending(&self, running: impl IntoIterator<Item = i64>) -> Result<usize> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM deep_queue WHERE track NOT IN (SELECT value FROM json_each(?1))",
                [Json(running.into_iter().collect::<Vec<_>>())],
                |r| r.get::<_, i64>(0),
            )? as usize)
        })
    }

    /// Recheck eligibility after restarts, library changes or a manual analysis.
    pub fn next_deep(&self, running: &[i64]) -> Result<Option<(i64, bool)>> {
        self.read(|c| {
            Ok(c.query_row(
                &format!("SELECT q.track, EXISTS(
            SELECT 1 FROM track t JOIN track_structure s ON s.track=t.id WHERE t.id=q.track
            AND t.content_hash=q.identity AND t.analysis='done'
            AND t.duration BETWEEN 30 AND 600 AND t.trashed_at IS NULL AND t.missing_since IS NULL AND NOT {})
            FROM deep_queue q WHERE q.track NOT IN (SELECT value FROM json_each(?1)) ORDER BY q.position LIMIT 1",crate::deep::EXCLUDED),
                [Json(running)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
    }

    pub fn clear_deep_waiting(&self, running: &[i64]) -> Result<()> {
        self.write(|t| {
            t.execute(
                "DELETE FROM deep_queue WHERE track NOT IN (SELECT value FROM json_each(?1))",
                [Json(running)],
            )?;
            Ok(())
        })
    }

    pub fn remove_deep(&self, id: Option<i64>) -> Result<()> {
        self.write(|t| {
            if let Some(id) = id {
                t.execute("DELETE FROM deep_queue WHERE track=?1", [id])?;
            } else {
                t.execute("DELETE FROM deep_queue", [])?;
            }
            Ok(())
        })
    }
}
