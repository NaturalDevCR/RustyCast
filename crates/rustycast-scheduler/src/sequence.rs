//! Compare short sequences within the chosen playlist. Only the first song is committed.
//! The next decision can still honour a new request, a clockwheel step or a schedule change.

use jiff::{SignedDuration, Timestamp};

use crate::time::local;
use crate::{Candidate, Mix, Playlist, Reason, Rules};

const WIDTH: usize = 16;
const SAMPLE: usize = 64;
const MAX_DEPTH: usize = 10;

fn target(rules: &Rules, at: Timestamp) -> Option<f32> {
    if rules.dj.energy.is_empty() {
        return None;
    }
    let time = local(at, &rules.timezone);
    rules.dj.energy.iter().find_map(|curve| {
        let start = curve.window.active_since(time)?;
        let share = time.duration_since(start).as_secs_f64()
            / (60.0 * f64::from(curve.window.duration_minutes()));
        Some(curve.start + (curve.end - curve.start) * share as f32)
    })
}

/// Timed items at :00 may be jingles, in which case the current song plays to its end.
fn hour(rules: &Rules, now: Timestamp) -> Option<(f32, Timestamp)> {
    if !rules.dj.align_hour {
        return None;
    }
    let time = local(now, &rules.timezone);
    let left = 3600.0
        - (f64::from(time.minute()) * 60.0
            + f64::from(time.second())
            + f64::from(time.subsec_nanosecond()) / 1e9);
    let then = now + SignedDuration::from_millis((left * 1000.0).ceil() as i64);
    Some((left as f32, then))
}

fn span(seconds: f32, mix: Mix, rules: &Rules) -> f32 {
    let fade = rules.crossfade;
    let length = seconds.clamp(1.0, 36_000.0);
    if fade <= 0.0 || (rules.dj.entry.mode.adaptive() && mix.dry_end) {
        return length;
    }
    mix.mix_at.unwrap_or(length - fade.min(length / 2.0)).clamp(0.5, length)
}

fn consider_matching(r: &Rules, a: Mix, b: Mix) -> bool {
    r.beat_match
        && r.crossfade > 0.
        && !(r.dj.entry.mode.adaptive() && (a.dry_end || a.smart().direct_beat(b.smart())))
}

fn beat_pair(a: Mix, b: Mix, fade: f32) -> bool {
    let (Some(old), Some(new)) = (a.bpm, b.bpm) else { return false };
    a.reliable_beats
        && b.reliable_beats
        && a.tempo_fits(&b, 0.06)
        && a.key_fits(&b)
        && a.energy_fits(&b)
        && fade * old / 60.0 >= 3.5
        && [0.5, 1.0, 2.0].iter().any(|octave| (old * octave / new - 1.0).abs() <= 0.060001)
}

/// The conditions considered when drawing this song, before later changes in
/// the forecast. A target is a preference, never a claim of an exact match.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, utoipa::ToSchema)]
pub struct Selection {
    pub target: Option<f32>,
    pub energy: Option<f32>,
    pub tempo: bool,
    pub key: bool,
    pub energy_fit: bool,
}

pub(crate) fn selection(r: &Rules, a: Mix, b: Mix, now: Timestamp) -> Selection {
    let beats = consider_matching(r, a, b) && a.reliable_beats && b.reliable_beats;
    let tolerance = r.harmonic.or_else(|| beats.then_some(0.06));
    let pair = tolerance.is_some();
    Selection {
        target: target(r, now).filter(|_| b.energy.is_some()),
        energy: b.energy,
        tempo: pair && tolerance.is_some_and(|t| a.tempo_fits(&b, t)),
        key: pair && a.key_fits(&b),
        energy_fit: pair && a.energy_end.is_some() && b.energy_start.is_some() && a.energy_fits(&b),
    }
}

pub(crate) fn explain(r: &Rules, a: Mix, b: Mix, now: Timestamp) -> Reason {
    cost(r, a, b, target(r, now)).1
}

fn cost(r: &Rules, a: Mix, b: Mix, energy: Option<f32>) -> (u32, Reason) {
    let mut score = if crate::entry::vocal_clash(r, a, b) { 50 } else { 0 };
    if r.dj.entry.mode != crate::EntryMode::Original
        && r.dj.entry.follow_energy
        && a.continuous
        && let Some((exit, opening)) = a.exit.zip(b.opening)
    {
        score += (exit.distance(opening) * 4.).round() as u32;
    }
    let mut reason = Reason::Rotation;
    if let Some(tolerance) = r.harmonic {
        let tempo = a.tempo_fits(&b, tolerance);
        let key = a.key_fits(&b);
        score += if a.energy_fits(&b) { 0 } else { 40 };
        score += if tempo { 0 } else { 20 } + if key { 0 } else { 10 };
        if tempo && key {
            reason = Reason::Harmony;
        } else if tempo && a.energy_end.is_some() && b.energy_start.is_some() && a.energy_fits(&b) {
            reason = Reason::TempoEnergy;
        }
    }
    if consider_matching(r, a, b) {
        let fits = a.reliable_beats
            && b.reliable_beats
            && r.beat_planner
                .as_ref()
                .and_then(|planner| planner.fits(a, b))
                .unwrap_or_else(|| beat_pair(a, b, r.crossfade));
        if fits {
            reason = Reason::Beats;
        } else {
            score += match r.dj.beat_mode {
                rustycast_cues::BeatMode::Conservative => 35,
                rustycast_cues::BeatMode::Smart => 55,
                rustycast_cues::BeatMode::Dj => 120,
            };
        }
    }
    if let Some(goal) = energy {
        score += b.energy.map_or(45, |e| ((e - goal).abs() * 15.0).round() as u32);
        if b.energy.is_some() && reason == Reason::Rotation {
            reason = Reason::EnergyCurve;
        }
    }
    (score, reason)
}

#[derive(Clone, Copy, Default)]
struct Path {
    indices: [usize; MAX_DEPTH],
    previous: Mix,
    starts: [f32; MAX_DEPTH],
    elapsed: f32,
    cost: u32,
}

impl Path {
    fn repeats(&self, depth: usize, p: &Playlist, rules: &Rules, next: &Candidate) -> bool {
        let s = rules.separation;
        self.indices[..depth].iter().enumerate().any(|(i, &idx)| {
            let prev = &p.tracks[idx];
            let gap = self.elapsed - self.starts[i];
            let recent = |minutes: u32| gap < minutes as f32 * 60.0;
            prev.id == next.id
                || (recent(s.artist_minutes)
                    && prev.artists.iter().any(|a| next.artists.contains(a)))
                || (recent(s.title_minutes) && !next.title.is_empty() && prev.title == next.title)
                || (recent(s.album_minutes)
                    && !next.tags.album.is_empty()
                    && prev.tags.album == next.tags.album)
                || (recent(s.genre_minutes)
                    && !next.tags.genre.is_empty()
                    && prev.tags.genre == next.tags.genre)
        })
    }
}

pub(crate) fn shortlist(
    r: &Rules,
    p: &Playlist,
    mut pool: Vec<usize>,
    last: Mix,
    now: Timestamp,
    seed: u64,
    hourly_jingle: impl FnOnce(Timestamp) -> bool,
) -> (Vec<usize>, Reason) {
    if p.jingle || pool.is_empty() {
        return (pool, Reason::Rotation);
    }
    let energy = target(r, now);
    let depth = usize::from(r.dj.lookahead).clamp(1, MAX_DEPTH).min(pool.len());
    let deadline = hour(r, now)
        .filter(|(left, _)| pool.iter().any(|i| p.tracks[*i].seconds * depth as f32 >= *left))
        .map(|(left, at)| (left, hourly_jingle(at)));
    if (!r.dj.entry.avoid_vocals || r.dj.entry.mode == crate::EntryMode::Original)
        && r.harmonic.is_none()
        && !r.beat_match
        && energy.is_none()
        && deadline.is_none()
    {
        return (pool, Reason::Rotation);
    }
    let first = |i: usize| cost(r, last, crate::entry::choose(r, last, &p.tracks[i]).mix, energy);
    let mut scores = vec![0; p.tracks.len()];
    for &i in &pool {
        scores[i] = first(i).0;
    }
    let best = pool.iter().map(|&i| scores[i]).min().unwrap_or_default();
    // Keep every equally good first choice for weighted draws if there is no better sequence.
    let mut choices: Vec<_> = pool.iter().copied().filter(|&i| scores[i] == best).collect();
    let mut reason = first(choices[0]).1;
    if depth == 1 && deadline.is_none() {
        return (choices, reason);
    }

    // A rotating sample bounds CPU even with many thousands of songs.
    let offset = seed as usize % pool.len();
    pool.rotate_left(offset);
    let mut beam = vec![Path::default()];
    let mut finishes = Vec::new();
    let mut differentiated = false;
    for step in 0..depth {
        let mut paths = Vec::new();
        for path in &beam {
            let previous = if step == 0 { last } else { Mix { continuous: true, ..path.previous } };
            let at = now + SignedDuration::from_millis((path.elapsed * 1000.0) as i64);
            let goal = target(r, at);
            let candidates = if step == 0 { &pool[..] } else { &pool[..pool.len().min(SAMPLE)] };
            for &idx in candidates {
                let c = &p.tracks[idx];
                let start = crate::entry::choose(r, previous, c);
                let seconds = c.seconds - start.skip;
                let change =
                    if step == 0 { scores[idx] } else { cost(r, previous, start.mix, goal).0 };
                if step == 0 && deadline.is_none() && change > best {
                    continue;
                }
                if path.repeats(step, p, r, c) {
                    continue;
                }
                let mut next = *path;
                next.indices[step] = idx;
                next.previous = if r.beat_planner.is_some() { start.mix } else { c.mix };
                next.starts[step] = path.elapsed;
                next.cost += change;
                next.elapsed += span(seconds, start.mix, r);
                if let Some((left, jingle)) = deadline {
                    let end = if jingle { path.elapsed + seconds } else { next.elapsed };
                    let error = end - left;
                    if error >= 0.0 {
                        finishes.push((error, next.cost, next.indices[0]));
                        continue;
                    }
                }
                // The first pass still checks every song for an exact finish or a
                // matching transition, but keeps only a bounded set of starting points.
                if step != 0 || paths.len() < WIDTH || change == best && paths.len() < SAMPLE {
                    paths.push(next);
                }
            }
        }
        if paths.is_empty() {
            break;
        }
        paths.sort_by_key(|path| path.cost);
        if step > 0 && paths.first().map(|p| p.cost) != paths.last().map(|p| p.cost) {
            differentiated = true;
        }
        paths.truncate(WIDTH);
        beam = paths;
    }
    if let Some(&(error, score, _)) =
        finishes.iter().min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
    {
        choices = finishes
            .into_iter()
            .filter(|(e, s, _)| *e == error && *s == score)
            .map(|x| x.2)
            .collect();
        reason = Reason::Timing;
    } else if let Some(path) = beam.first()
        && path.elapsed > 0.0
        && choices.len() > 1
        && differentiated
    {
        choices = beam.iter().take_while(|x| x.cost == path.cost).map(|x| x.indices[0]).collect();
        reason = Reason::Sequence;
    }
    choices.sort_unstable();
    choices.dedup();
    (choices, reason)
}
