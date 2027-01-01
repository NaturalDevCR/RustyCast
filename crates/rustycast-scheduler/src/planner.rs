use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use jiff::civil::DateTime;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::rules::{Candidate, Mix, Order, Playlist, PlaylistKind, Rules, StepContent};
use crate::time::{active_since, latest_slot, local};

/// An hourly item that could not start on time is left out after this delay.
const HOURLY_TOLERANCE: SignedDuration = SignedDuration::from_mins(15);
/// Interruptions only happen right at the start, not when a rule is edited later.
const INTERRUPT_TOLERANCE: SignedDuration = SignedDuration::from_mins(2);

/// Why a track was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Source {
    /// Put into the queue by hand.
    Queue {
        item: i64,
    },
    Request {
        request: i64,
    },
    Emergency {
        playlist: i64,
    },
    Rotation {
        playlist: i64,
    },
    Scheduled {
        playlist: i64,
    },
    /// Every so many songs or minutes.
    Interval {
        playlist: i64,
    },
    Hourly {
        playlist: i64,
    },
    /// A playlist somebody switched to.
    Manual {
        playlist: i64,
    },
    Clockwheel {
        clockwheel: i64,
        playlist: i64,
    },
}

impl Source {
    pub fn playlist(&self) -> Option<i64> {
        match *self {
            Source::Queue { .. } | Source::Request { .. } => None,
            Source::Emergency { playlist }
            | Source::Rotation { playlist }
            | Source::Scheduled { playlist }
            | Source::Interval { playlist }
            | Source::Hourly { playlist }
            | Source::Manual { playlist }
            | Source::Clockwheel { playlist, .. } => Some(playlist),
        }
    }
}

/// Which anti-repetition rules had to be ignored to find anything at all.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Relaxed {
    #[default]
    Nothing,
    AlbumOrGenre,
    Artist,
    ArtistAndTitle,
    Everything,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = ChoiceReason)]
pub enum Reason {
    #[default]
    Rotation,
    Order,
    Queue,
    Request,
    TempoEnergy,
    Harmony,
    Beats,
    EnergyCurve,
    Timing,
    Sequence,
    Emergency,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decision {
    pub selection: crate::Selection,
    pub mix: Mix,
    pub entry: Option<rustycast_cues::Section>,
    pub reason: Reason,
    pub track: i64,
    pub source: Source,
    pub relaxed: Relaxed,
    pub jingle: bool,
    pub seconds: f32,
}

/// A track that was asked for: a queue entry or a request.
#[derive(Clone, Debug)]
pub struct Pick {
    /// Identifier of the queue entry or request.
    pub id: i64,
    pub track: TrackFacts,
}

#[derive(Clone, Debug, Default)]
pub struct TrackFacts {
    pub tags: crate::Tags,
    pub id: i64,
    pub artists: Arc<[String]>,
    pub title: Arc<str>,
    pub seconds: f32,
    pub mix: Mix,
}

/// What people have asked for, in order.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub queue: VecDeque<Pick>,
    /// Approved requests only.
    pub requests: VecDeque<Pick>,
}

#[derive(Clone, Debug)]
pub struct Played {
    pub tags: crate::Tags,
    pub at: Timestamp,
    pub track: i64,
    pub artists: Arc<[String]>,
    pub title: Arc<str>,
}

#[derive(Clone, Copy, Debug)]
pub struct Forecast {
    pub at: Timestamp,
    pub decision: Decision,
}

/// The part of the planner that survives a restart.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    random: u64,
    since: Timestamp,
    /// Playlist that somebody switched to, and until when.
    #[serde(default)]
    pub manual: Option<(i64, Option<Timestamp>)>,
    /// Leaves out the playlists of other moods.
    #[serde(default)]
    pub mood: Option<String>,
    /// Tracks of each shuffled playlist that have played in this round.
    #[serde(default)]
    rounds: BTreeMap<i64, HashSet<i64>>,
    /// Last track of each playlist.
    #[serde(default)]
    positions: BTreeMap<i64, (usize, i64)>,
    #[serde(default)]
    songs_since: BTreeMap<i64, u32>,
    #[serde(default)]
    last_played: BTreeMap<i64, Timestamp>,
    /// Hourly slots already served, in local time.
    #[serde(default)]
    slots: BTreeMap<i64, DateTime>,
    /// Step and number of tracks played in it, for each clockwheel.
    #[serde(default)]
    wheels: BTreeMap<i64, (usize, u32)>,
    #[serde(default)]
    songs_since_request: u32,
    /// Of the last song, for the choice of the next one.
    #[serde(default)]
    last_mix: Mix,
    /// Interruptions already carried out: the start time, for each playlist or clockwheel.
    #[serde(default)]
    interruptions: BTreeMap<String, DateTime>,
}

#[derive(Clone, Debug)]
pub struct Planner {
    pub state: State,
    recent: VecDeque<Played>,
    current: Option<Source>,
    ratings: Arc<HashMap<i64, (u32, u32)>>,
}

#[derive(Default)]
struct Blocked<'a> {
    tracks: HashSet<i64>,
    artists: HashMap<&'a str, Timestamp>,
    titles: HashSet<&'a str>,
    albums: HashSet<&'a str>,
    genres: HashSet<&'a str>,
}

impl Blocked<'_> {
    /// The most recent appearance of anyone on the track within the separation window.
    fn last_artist(&self, c: &Candidate) -> Option<Timestamp> {
        c.artists.iter().filter_map(|a| self.artists.get(a.as_str())).copied().max()
    }

    fn allows(&self, c: &Candidate, relaxed: Relaxed) -> bool {
        (relaxed >= Relaxed::Everything || !self.tracks.contains(&c.id))
            && (relaxed >= Relaxed::ArtistAndTitle || !self.titles.contains(&*c.title))
            && (relaxed >= Relaxed::Artist || self.last_artist(c).is_none())
            && (relaxed >= Relaxed::AlbumOrGenre
                || (!self.albums.contains(&*c.tags.album) && !self.genres.contains(&*c.tags.genre)))
    }
}

const LEVELS: [Relaxed; 5] = [
    Relaxed::Nothing,
    Relaxed::AlbumOrGenre,
    Relaxed::Artist,
    Relaxed::ArtistAndTitle,
    Relaxed::Everything,
];

/// What is scheduled at the moment.
enum Program<'a> {
    Playlist(&'a Playlist),
    Clockwheel(&'a crate::Clockwheel),
}

impl State {
    pub fn new(seed: u64, now: Timestamp) -> Self {
        Self {
            random: seed,
            since: now,
            manual: None,
            mood: None,
            rounds: BTreeMap::new(),
            positions: BTreeMap::new(),
            songs_since: BTreeMap::new(),
            last_played: BTreeMap::new(),
            slots: BTreeMap::new(),
            wheels: BTreeMap::new(),
            songs_since_request: u32::MAX / 2,
            last_mix: Mix::default(),
            interruptions: BTreeMap::new(),
        }
    }

    /// A number from 0 to `n - 1` (SplitMix64).
    fn random(&mut self, n: u64) -> u64 {
        self.random = self.random.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n.max(1)
    }

    fn choose_weighted(&mut self, weights: &[u64]) -> Option<usize> {
        let total: u64 = weights.iter().sum();
        if total == 0 {
            return None;
        }
        let mut n = self.random(total);
        weights.iter().position(|w| match n.checked_sub(*w) {
            Some(rest) => {
                n = rest;
                false
            }
            None => true,
        })
    }
}

impl Planner {
    /// `recent` must be sorted, oldest first. Jingles do not belong in it.
    pub fn new(state: State, recent: impl IntoIterator<Item = Played>) -> Self {
        let mut state = state;
        state.last_mix.continuous = false;
        Self { state, recent: recent.into_iter().collect(), current: None, ratings: Arc::default() }
    }

    pub fn set_ratings(&mut self, ratings: HashMap<i64, (u32, u32)>) {
        self.ratings = Arc::new(ratings);
    }

    /// After a restart, intervals should not count the time during which nothing was running.
    pub fn restarted(&mut self, now: Timestamp) {
        self.state.last_mix.continuous = false;
        self.state.since = now;
    }

    /// Keeps a track from being chosen as if it had just been played.
    pub fn veto(&mut self, track: i64, now: Timestamp) {
        let nothing: Arc<str> = "".into();
        self.recent.push_back(Played {
            tags: crate::Tags::default(),
            at: now,
            track,
            artists: Arc::default(),
            title: nothing,
        });
    }

    pub fn is_closed(rules: &Rules, now: Timestamp) -> bool {
        !rules.closed.is_empty()
            && active_since(&rules.closed, local(now, &rules.timezone)).is_some()
    }

    /// Checks a request against anti-repetition. Returns the rule that forbids it.
    pub fn conflict(&self, rules: &Rules, track: &TrackFacts, now: Timestamp) -> Option<Relaxed> {
        let blocked = self.blocked(rules, now);
        let candidate = Candidate {
            entries: Arc::default(),
            tags: track.tags.clone(),
            id: track.id,
            artists: track.artists.clone(),
            title: track.title.clone(),
            weight: 1,
            seconds: 0.0,
            mix: track.mix,
        };
        // The level that would be necessary names the strictest rule that is violated.
        LEVELS
            .into_iter()
            .find(|l| blocked.allows(&candidate, *l))
            .filter(|l| *l != Relaxed::Nothing)
    }

    /// True when something wants to cut off the current track. Reports each occasion once.
    pub fn interrupts(&mut self, rules: &Rules, now: Timestamp) -> bool {
        let time = local(now, &rules.timezone);
        for p in &rules.playlists {
            if !p.interrupt || p.tracks.is_empty() || !self.suits_mood(p) {
                continue;
            }
            if let Some(slot) = self.hourly_due(p, now, time)
                && time.duration_since(slot) < INTERRUPT_TOLERANCE
                && self.state.interruptions.insert(format!("h{}", p.id), slot) != Some(slot)
            {
                return true;
            }
        }
        if self.active_manual(rules, now).is_some() {
            return false;
        }
        let (key, interrupt, windows) = match self.program(rules, time) {
            Some(Program::Playlist(p)) => (format!("p{}", p.id), p.interrupt, &p.windows),
            Some(Program::Clockwheel(w)) => (format!("w{}", w.id), w.interrupt, &w.windows),
            None => return false,
        };
        match active_since(windows, time) {
            Some(start) if interrupt && !windows.is_empty() => {
                time.duration_since(start) < INTERRUPT_TOLERANCE
                    && self.state.interruptions.insert(key, start) != Some(start)
            }
            _ => false,
        }
    }

    /// Chooses the next track and records the consequences. What is taken from `inputs` is removed
    /// from it. `None` means silence.
    pub fn next(&mut self, rules: &Rules, inputs: &mut Inputs, now: Timestamp) -> Option<Decision> {
        if Self::is_closed(rules, now) {
            return None;
        }
        let time = local(now, &rules.timezone);
        self.forget(rules, now);
        let decision = self
            .hourly(rules, now, time)
            .or_else(|| self.interval(rules, now, time))
            .or_else(|| self.queued(inputs, now))
            .or_else(|| self.requested(rules, inputs, now, time))
            .or_else(|| self.manual(rules, now))
            .or_else(|| self.scheduled(rules, inputs, now, time))
            .or_else(|| self.rotation(rules, now, time))
            .or_else(|| {
                // Something of another mood is better than silence.
                let mood = self.state.mood.take()?;
                let decision = self
                    .scheduled(rules, inputs, now, time)
                    .or_else(|| self.rotation(rules, now, time));
                self.state.mood = Some(mood);
                decision
            })
            .or_else(|| {
                let playlist = rules.dj.emergency_playlist?;
                let p = rules.playlists.iter().find(|p| p.id == playlist && !p.jingle)?;
                self.play_from(rules, p, Source::Emergency { playlist }, now)
            })?;
        self.current = Some(decision.source);
        Some(decision)
    }

    /// Choose for the expected start of playback. Jingles wait for the outgoing track to
    /// finish, so recheck the program at that time without advancing the rotation twice.
    pub fn next_at(
        &mut self,
        rules: &Rules,
        inputs: &mut Inputs,
        mix: Timestamp,
        end: Timestamp,
    ) -> Option<Forecast> {
        self.state.last_mix.overlap = Some(end.duration_since(mix).as_secs_f64().max(0.) as f32);
        if mix == end {
            self.state.last_mix.continuous = false;
        }
        // A jingle due at the hour cannot mix in. Do not put a full song in the few
        // seconds between the ordinary mix point and the on-time end.
        if rules.dj.align_hour
            && mix < end
            && !Self::is_closed(rules, mix)
            && self.hourly_jingle(rules, end)
        {
            return self.next(rules, inputs, end).map(|decision| Forecast { at: end, decision });
        }
        let before = (mix < end && rules.playlists.iter().any(|p| p.jingle)).then(|| self.clone());
        let decision = self.next(rules, inputs, mix)?;
        if decision.jingle
            && let Some(before) = before
        {
            // A jingle always comes from a playlist, so the inputs are still untouched.
            *self = before;
            let decision = self.next(rules, inputs, end)?;
            return Some(Forecast { at: end, decision });
        }
        Some(Forecast { at: mix, decision })
    }

    fn suits_mood(&self, p: &Playlist) -> bool {
        self.state.mood.as_ref().is_none_or(|mood| {
            p.moods.is_empty() || p.moods.iter().any(|m| crate::same_mood(m, mood))
        })
    }

    /// Whether there is anything in a clockwheel for the mood.
    fn wheel_suits_mood(&self, rules: &Rules, wheel: &crate::Clockwheel) -> bool {
        let mut lists = wheel.steps.iter().filter_map(|s| match s.content {
            StepContent::Playlist { playlist } => rules.playlists.iter().find(|p| p.id == playlist),
            StepContent::Requests => None,
        });
        match lists.next() {
            Some(first) => self.suits_mood(first) || lists.any(|p| self.suits_mood(p)),
            None => true,
        }
    }

    fn forget(&mut self, rules: &Rules, now: Timestamp) {
        let s = &rules.separation;
        let longest = s.longest();
        let limit = SignedDuration::from_mins(longest as i64);
        while self.recent.front().is_some_and(|p| now.duration_since(p.at) > limit) {
            self.recent.pop_front();
        }
    }

    fn blocked(&self, rules: &Rules, now: Timestamp) -> Blocked<'_> {
        let mut blocked = Blocked::default();
        for p in &self.recent {
            let minutes = now.duration_since(p.at).as_secs() / 60;
            if minutes < rules.separation.track_minutes as i64 {
                blocked.tracks.insert(p.track);
            }
            if minutes < rules.separation.artist_minutes as i64 {
                for artist in p.artists.iter() {
                    blocked.artists.insert(artist, p.at);
                }
            }
            if minutes < rules.separation.album_minutes as i64 && !p.tags.album.is_empty() {
                blocked.albums.insert(&p.tags.album);
            }
            if minutes < rules.separation.genre_minutes as i64 && !p.tags.genre.is_empty() {
                blocked.genres.insert(&p.tags.genre);
            }
            if minutes < rules.separation.title_minutes as i64 && !p.title.is_empty() {
                blocked.titles.insert(&p.title);
            }
        }
        blocked
    }

    /// Finds a track in one playlist without changing anything but the random generator.
    fn draw(
        &mut self,
        rules: &Rules,
        p: &Playlist,
        now: Timestamp,
        relaxed: Relaxed,
    ) -> Option<(usize, Reason)> {
        let count = p.tracks.len();
        if count == 0 {
            return None;
        }
        if p.order == Order::Sequential {
            return Some((
                match self.state.positions.get(&p.id) {
                    None => 0,
                    Some(&(index, id)) => {
                        // The list may have been edited in the meantime.
                        let at = |i: usize| p.tracks.get(i).is_some_and(|c| c.id == id);
                        let index = if at(index) {
                            Some(index)
                        } else {
                            p.tracks.iter().position(|c| c.id == id)
                        };
                        match index {
                            Some(i) => (i + 1) % count,
                            None => self.state.positions[&p.id].0 % count,
                        }
                    }
                },
                Reason::Order,
            ));
        }
        let blocked = if p.jingle { Blocked::default() } else { self.blocked(rules, now) };
        let mut allowed: Vec<usize> =
            (0..count).filter(|i| blocked.allows(&p.tracks[*i], relaxed)).collect();
        // Even without any anti-repetition, nothing plays twice in a row.
        if let Some((_, last)) = self.state.positions.get(&p.id)
            && relaxed < Relaxed::Everything
        {
            allowed.retain(|i| p.tracks[*i].id != *last);
        }
        // Too little music for the rules. Then at least what was heard longest ago comes back.
        if relaxed == Relaxed::Everything && !p.jingle {
            let heard: HashMap<i64, Timestamp> =
                self.recent.iter().map(|r| (r.track, r.at)).collect();
            allowed.sort_by_key(|i| heard.get(&p.tracks[*i].id));
            allowed.truncate(allowed.len().div_ceil(2));
        }
        if p.order == Order::Shuffled
            && let Some(round) = self.state.rounds.get(&p.id)
        {
            let fresh = |i: &usize| !round.contains(&p.tracks[*i].id);
            if allowed.iter().any(fresh) {
                allowed.retain(fresh);
            }
        }
        // When no artist clears the window, keep the longest gap. Weights and mixing break ties.
        if relaxed >= Relaxed::Artist && !blocked.artists.is_empty() {
            let last = |i: &usize| blocked.last_artist(&p.tracks[*i]);
            if let Some(oldest) = allowed.iter().map(last).min() {
                allowed.retain(|i| last(i) == oldest);
            }
        }
        let (pool, reason) = crate::sequence::shortlist(
            rules,
            p,
            allowed,
            self.state.last_mix,
            now,
            self.state.random,
            |at| self.hourly_jingle(rules, at),
        );
        if pool.is_empty() {
            return None;
        }
        let voting = rules.dj.use_votes && !p.jingle && !self.ratings.is_empty();
        let index = if p.order == Order::Weighted || voting {
            let weights: Vec<u64> = pool
                .iter()
                .map(|i| {
                    let c = &p.tracks[*i];
                    let weight = if p.order == Order::Weighted { c.weight as u64 } else { 1 };
                    if !voting {
                        return weight;
                    }
                    if let Some(&(likes, total)) = self.ratings.get(&c.id)
                        && total >= rules.dj.minimum_votes
                        && total > 0
                    {
                        // A 15% nudge in either direction, never a veto.
                        return weight * (85 + 30 * likes as u64 / total as u64);
                    }
                    weight * 100
                })
                .collect();
            self.state.choose_weighted(&weights)?
        } else {
            self.state.random(pool.len() as u64) as usize
        };
        let selected = pool[index];
        let reason = match reason {
            Reason::Timing | Reason::Sequence => reason,
            _ if p.jingle => Reason::Rotation,
            _ => crate::sequence::explain(
                rules,
                self.state.last_mix,
                crate::entry::choose(rules, self.state.last_mix, &p.tracks[selected]).mix,
                now,
            ),
        };
        Some((selected, reason))
    }

    /// Records that a track of a playlist is going to play.
    fn take(
        &mut self,
        p: &Playlist,
        rules: &Rules,
        choice: (usize, Reason),
        source: Source,
        relaxed: Relaxed,
        now: Timestamp,
    ) -> Decision {
        let (index, reason) = choice;
        let reason =
            if matches!(source, Source::Emergency { .. }) { Reason::Emergency } else { reason };
        let c = &p.tracks[index];
        self.state.positions.insert(p.id, (index, c.id));
        if p.order == Order::Shuffled {
            let round = self.state.rounds.entry(p.id).or_default();
            round.insert(c.id);
            if p.tracks.iter().all(|t| round.contains(&t.id)) {
                round.clear();
            }
        }
        self.state.last_played.insert(p.id, now);
        self.state.songs_since.insert(p.id, 0);
        let start = if p.jingle {
            crate::entry::Start::default()
        } else {
            crate::entry::choose(rules, self.state.last_mix, c)
        };
        let selection = if p.jingle || p.order == Order::Sequential {
            crate::Selection::default()
        } else {
            crate::sequence::selection(rules, self.state.last_mix, start.mix, now)
        };
        let facts = TrackFacts {
            tags: c.tags.clone(),
            id: c.id,
            artists: c.artists.clone(),
            title: c.title.clone(),
            seconds: c.seconds - start.skip,
            mix: start.mix,
        };
        if p.jingle {
            // Preserve the musical context, but beats cannot line up across a jingle.
            self.state.last_mix.reliable_beats = false;
            self.state.last_mix.continuous = false;
        } else {
            self.count_song(&facts, now);
        }
        Decision {
            selection,
            mix: start.mix,
            entry: start.section,
            reason,
            track: c.id,
            source,
            relaxed,
            jingle: p.jingle,
            seconds: facts.seconds,
        }
    }

    fn count_song(&mut self, track: &TrackFacts, now: Timestamp) {
        for songs in self.state.songs_since.values_mut() {
            *songs = songs.saturating_add(1);
        }
        self.state.songs_since_request = self.state.songs_since_request.saturating_add(1);
        self.state.last_mix = Mix { track: track.id, ..track.mix };
        self.state.last_mix.continuous = true;
        self.recent.push_back(Played {
            at: now,
            tags: track.tags.clone(),
            track: track.id,
            artists: track.artists.clone(),
            title: track.title.clone(),
        });
    }

    /// Takes a track from one playlist, whatever it takes.
    fn play_from(
        &mut self,
        rules: &Rules,
        p: &Playlist,
        source: Source,
        now: Timestamp,
    ) -> Option<Decision> {
        LEVELS.into_iter().find_map(|relaxed| {
            let index = self.draw(rules, p, now, relaxed)?;
            let relaxed =
                if p.jingle || p.order == Order::Sequential { Relaxed::Nothing } else { relaxed };
            Some(self.take(p, rules, index, source, relaxed, now))
        })
    }

    fn hourly_due(&self, p: &Playlist, now: Timestamp, time: DateTime) -> Option<DateTime> {
        let PlaylistKind::Hourly { minute } = p.kind else { return None };
        active_since(&p.windows, time)?;
        let slot = latest_slot(minute, time);
        let late = time.duration_since(slot);
        // Comparing local times keeps an hour that is repeated in autumn from playing twice.
        let served = self.state.slots.get(&p.id).is_some_and(|s| *s >= slot);
        let missed = now.duration_since(self.state.since) < late;
        (late < HOURLY_TOLERANCE && !served && !missed).then_some(slot)
    }

    fn hourly_item<'a>(
        &self,
        rules: &'a Rules,
        now: Timestamp,
        time: DateTime,
    ) -> Option<(DateTime, &'a Playlist)> {
        rules
            .playlists
            .iter()
            .filter(|p| !p.tracks.is_empty() && self.suits_mood(p))
            .filter_map(|p| Some((self.hourly_due(p, now, time)?, p)))
            .min_by_key(|(slot, p)| (*slot, p.id))
    }

    fn hourly_jingle(&self, rules: &Rules, at: Timestamp) -> bool {
        self.hourly_item(rules, at, local(at, &rules.timezone)).is_some_and(|(_, p)| p.jingle)
    }

    fn hourly(&mut self, rules: &Rules, now: Timestamp, time: DateTime) -> Option<Decision> {
        let (slot, p) = self.hourly_item(rules, now, time)?;
        self.state.slots.insert(p.id, slot);
        self.play_from(rules, p, Source::Hourly { playlist: p.id }, now)
    }

    fn interval(&mut self, rules: &Rules, now: Timestamp, time: DateTime) -> Option<Decision> {
        let p = rules.playlists.iter().find(|p| {
            let due = match p.kind {
                PlaylistKind::EverySongs { songs } => {
                    self.state.songs_since.get(&p.id).is_some_and(|n| *n >= songs.max(1))
                }
                PlaylistKind::EveryMinutes { minutes } => {
                    let last = self.state.last_played.get(&p.id).copied();
                    let last = last.map_or(self.state.since, |t| t.max(self.state.since));
                    now.duration_since(last) >= SignedDuration::from_mins(minutes.max(1) as i64)
                }
                _ => false,
            };
            due && !p.tracks.is_empty()
                && self.suits_mood(p)
                && active_since(&p.windows, time).is_some()
        });
        // Playlists seen for the first time begin to count now.
        for p in &rules.playlists {
            if matches!(p.kind, PlaylistKind::EverySongs { .. }) {
                self.state.songs_since.entry(p.id).or_insert(0);
            }
        }
        let p = p?;
        self.play_from(rules, p, Source::Interval { playlist: p.id }, now)
    }

    fn queued(&mut self, inputs: &mut Inputs, now: Timestamp) -> Option<Decision> {
        let pick = inputs.queue.pop_front()?;
        self.count_song(&pick.track, now);
        Some(Decision {
            selection: crate::Selection::default(),
            mix: pick.track.mix,
            entry: None,
            track: pick.track.id,
            reason: Reason::Queue,
            source: Source::Queue { item: pick.id },
            relaxed: Relaxed::Nothing,
            jingle: false,
            seconds: pick.track.seconds,
        })
    }

    fn requested(
        &mut self,
        rules: &Rules,
        inputs: &mut Inputs,
        now: Timestamp,
        time: DateTime,
    ) -> Option<Decision> {
        if inputs.requests.is_empty()
            || active_since(&rules.request_windows, time).is_none()
            || self.state.songs_since_request < rules.songs_between_requests
        {
            return None;
        }
        // A clockwheel with its own place for requests decides when they play.
        if self.active_manual(rules, now).is_none()
            && let Some(Program::Clockwheel(wheel)) = self.program(rules, time)
            && wheel.steps.iter().any(|s| s.content == StepContent::Requests)
        {
            return None;
        }
        self.take_request(inputs, now)
    }

    fn take_request(&mut self, inputs: &mut Inputs, now: Timestamp) -> Option<Decision> {
        let pick = inputs.requests.pop_front()?;
        self.count_song(&pick.track, now);
        self.state.songs_since_request = 0;
        Some(Decision {
            selection: crate::Selection::default(),
            mix: pick.track.mix,
            entry: None,
            track: pick.track.id,
            reason: Reason::Request,
            source: Source::Request { request: pick.id },
            relaxed: Relaxed::Nothing,
            jingle: false,
            seconds: pick.track.seconds,
        })
    }

    fn active_manual<'a>(&self, rules: &'a Rules, now: Timestamp) -> Option<&'a Playlist> {
        let (id, until) = self.state.manual?;
        (until.is_none_or(|t| now < t))
            .then(|| rules.playlists.iter().find(|p| p.id == id))
            .flatten()
    }

    fn manual(&mut self, rules: &Rules, now: Timestamp) -> Option<Decision> {
        let Some(p) = self.active_manual(rules, now) else {
            self.state.manual = None;
            return None;
        };
        self.play_from(rules, p, Source::Manual { playlist: p.id }, now)
    }

    fn program<'a>(&self, rules: &'a Rules, time: DateTime) -> Option<Program<'a>> {
        let playlists = rules
            .playlists
            .iter()
            .filter(|p| p.kind == PlaylistKind::Scheduled && !p.tracks.is_empty())
            .filter(|p| self.suits_mood(p))
            .filter_map(|p| {
                Some((p.priority, active_since(&p.windows, time)?, Program::Playlist(p)))
            });
        let wheels = rules.clockwheels.iter().filter(|w| !w.steps.is_empty());
        let wheels = wheels.filter(|w| self.wheel_suits_mood(rules, w)).filter_map(|w| {
            Some((w.priority, active_since(&w.windows, time)?, Program::Clockwheel(w)))
        });
        // With equal priority, the one that started last is the more specific one.
        playlists.chain(wheels).max_by_key(|(priority, since, _)| (*priority, *since)).map(|p| p.2)
    }

    fn scheduled(
        &mut self,
        rules: &Rules,
        inputs: &mut Inputs,
        now: Timestamp,
        time: DateTime,
    ) -> Option<Decision> {
        let wheel = match self.program(rules, time)? {
            Program::Playlist(p) => {
                return self.play_from(rules, p, Source::Scheduled { playlist: p.id }, now);
            }
            Program::Clockwheel(wheel) => wheel,
        };
        let (mut step, mut done) = self.state.wheels.get(&wheel.id).copied().unwrap_or_default();
        for _ in 0..=wheel.steps.len() {
            let current = match wheel.steps.get(step) {
                Some(s) if done < s.count => s,
                _ => {
                    (step, done) = ((step + 1) % wheel.steps.len(), 0);
                    &wheel.steps[step]
                }
            };
            let decision = match current.content {
                StepContent::Requests if active_since(&rules.request_windows, time).is_none() => {
                    None
                }
                StepContent::Requests => self.take_request(inputs, now),
                StepContent::Playlist { playlist } => {
                    let list = rules.playlists.iter().find(|p| p.id == playlist);
                    list.filter(|p| self.suits_mood(p)).and_then(|p| {
                        let source = Source::Clockwheel { clockwheel: wheel.id, playlist };
                        self.play_from(rules, p, source, now)
                    })
                }
            };
            if decision.is_some() {
                self.state.wheels.insert(wheel.id, (step, done + 1));
                return decision;
            }
            done = u32::MAX;
        }
        None
    }

    fn rotation(&mut self, rules: &Rules, now: Timestamp, time: DateTime) -> Option<Decision> {
        let mut playlists: Vec<(&Playlist, u64)> = rules
            .playlists
            .iter()
            .filter(|p| !p.tracks.is_empty() && self.suits_mood(p))
            .filter(|p| active_since(&p.windows, time).is_some())
            .filter_map(|p| match p.kind {
                PlaylistKind::Rotation { weight } => Some((p, weight.max(1) as u64)),
                _ => None,
            })
            .collect();
        // A weighted order in which the playlists are asked. Another playlist is preferable to
        // breaking a rule.
        let mut order = Vec::with_capacity(playlists.len());
        while !playlists.is_empty() {
            let weights: Vec<u64> = playlists.iter().map(|p| p.1).collect();
            let i = self.state.choose_weighted(&weights)?;
            order.push(playlists.swap_remove(i).0);
        }
        // A playlist with a single track must not repeat it while there are others.
        let last = self.recent.back().map(|p| p.track);
        order.sort_by_key(|p| p.tracks.iter().all(|c| Some(c.id) == last));
        for relaxed in LEVELS {
            for &p in &order {
                if let Some(index) = self.draw(rules, p, now, relaxed) {
                    let shown = if p.jingle || p.order == Order::Sequential {
                        Relaxed::Nothing
                    } else {
                        relaxed
                    };
                    return Some(self.take(
                        p,
                        rules,
                        index,
                        Source::Rotation { playlist: p.id },
                        shown,
                        now,
                    ));
                }
            }
        }
        None
    }

    pub fn current(&self) -> Option<Source> {
        self.current
    }
}
