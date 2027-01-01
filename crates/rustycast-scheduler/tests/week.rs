//! Simulates stations over days and checks the rules on the result.

use std::collections::{HashMap, HashSet};

use jiff::civil::{DateTime, date};
use jiff::{SignedDuration, Timestamp, ToSpan, tz::TimeZone};
use rustycast_scheduler::*;

fn window(days: &[u8], from: &str, to: &str) -> Window {
    serde_json::from_value(serde_json::json!({"days": days, "from": from, "to": to})).unwrap()
}

fn playlist(id: i64, kind: PlaylistKind, tracks: usize, artists: usize) -> Playlist {
    let tracks = (0..tracks as i64)
        .map(|i| Candidate {
            entries: Default::default(),
            tags: Tags::default(),
            id: id * 1000 + i,
            artists: artist_keys(&format!("a{}-{}", id, i % artists as i64)),
            title: format!("t{id}-{i}").into(),
            weight: 1,
            seconds: 150.0 + (i * 37 % 120) as f32,
            mix: Mix::default(),
        })
        .collect();
    Playlist {
        id,
        kind,
        order: Order::Shuffled,
        windows: vec![],
        priority: 0,
        interrupt: false,
        jingle: false,
        moods: vec![],
        tracks,
    }
}

fn in_mood(mut p: Playlist, moods: &[&str]) -> Playlist {
    p.moods = moods.iter().map(|m| m.to_string()).collect();
    p
}

fn heard(log: &[(DateTime, Decision)]) -> HashSet<i64> {
    log.iter().filter_map(|(_, d)| d.source.playlist()).collect()
}

fn rules(playlists: Vec<Playlist>) -> Rules {
    Rules {
        timezone: TimeZone::get("America/Costa_Rica").unwrap(),
        closed: vec![],
        separation: Separation {
            track_minutes: 180,
            artist_minutes: 45,
            title_minutes: 60,
            ..Default::default()
        },
        playlists,
        clockwheels: vec![],
        request_windows: vec![],
        songs_between_requests: 0,
        harmonic: None,
        dj: AutoDj::default(),
        crossfade: 0.0,
        beat_match: false,
        beat_planner: None,
    }
}

struct Sim {
    rules: Rules,
    planner: Planner,
    inputs: Inputs,
    now: Timestamp,
    log: Vec<(DateTime, Decision)>,
}

impl Sim {
    fn new(rules: Rules, start: DateTime) -> Self {
        let now = rules.timezone.to_timestamp(start).unwrap();
        let planner = Planner::new(State::new(7, now), []);
        Self { rules, planner, inputs: Inputs::default(), now, log: vec![] }
    }

    fn step(&mut self) {
        match self.planner.next(&self.rules, &mut self.inputs, self.now) {
            Some(d) => {
                self.log.push((self.rules.timezone.to_datetime(self.now), d));
                self.now += SignedDuration::from_secs(d.seconds as i64);
            }
            None => self.now += SignedDuration::from_secs(10),
        }
    }

    fn run(&mut self, hours: i64) -> &[(DateTime, Decision)] {
        let (from, end) = (self.log.len(), self.now + hours.hours());
        while self.now < end {
            self.step();
        }
        &self.log[from..]
    }
}

fn monday() -> DateTime {
    date(2026, 12, 21).at(0, 0, 0, 0)
}

#[test]
fn a_week_follows_all_rules() {
    let mut night = playlist(3, PlaylistKind::Scheduled, 60, 30);
    night.windows = vec![window(&[5, 6], "20:00", "02:00")];
    let mut jingles = playlist(4, PlaylistKind::EverySongs { songs: 5 }, 4, 1);
    jingles.jingle = true;
    let mut hourly = playlist(5, PlaylistKind::Hourly { minute: 0 }, 1, 1);
    hourly.jingle = true;
    let mut r = rules(vec![
        playlist(1, PlaylistKind::Rotation { weight: 3 }, 120, 40),
        playlist(2, PlaylistKind::Rotation { weight: 1 }, 80, 30),
        night,
        jingles,
        hourly,
    ]);
    r.closed = vec![window(&[], "03:00", "07:00")];
    let mut sim = Sim::new(r, monday());
    let log = sim.run(7 * 24).to_vec();
    assert!(log.len() > 1500);

    let mut songs = 0;
    let mut last: HashMap<String, DateTime> = HashMap::new();
    let mut hours = HashSet::new();
    let mut by_playlist: HashMap<i64, u32> = HashMap::new();
    for (time, d) in &log {
        assert!(!(3..7).contains(&time.hour()), "plays at {time} although closed");
        assert_eq!(d.relaxed, Relaxed::Nothing, "{time}");
        let p = d.source.playlist().unwrap();
        *by_playlist.entry(p).or_default() += 1;
        let weekday = time.weekday().to_monday_one_offset();
        let night = (weekday == 5 || weekday == 6) && time.hour() >= 20
            || (weekday == 6 || weekday == 7) && time.hour() < 2;
        match p {
            4 => {
                assert_eq!(songs, 5, "jingle at {time}");
                songs = 0;
            }
            5 => {
                assert!(time.minute() < 6, "hourly item at {time}");
                assert!(hours.insert((time.date(), time.hour())), "twice at {time}");
            }
            _ => {
                assert_eq!(p == 3, night, "playlist {p} at {time}");
                songs += 1;
                let artist = format!("a{p}-{}", d.track % 1000 % if p == 1 { 40 } else { 30 });
                for (key, minutes) in [(format!("{}", d.track), 180), (artist, 45)] {
                    if let Some(before) = last.insert(key.clone(), *time) {
                        let gap = time.duration_since(before).as_mins();
                        assert!(gap >= minutes, "{key} again after {gap} minutes at {time}");
                    }
                }
            }
        }
    }
    // 20 open hours a day, except that Monday's midnight item precedes the start.
    assert!((7 * 20 - 8..=7 * 20).contains(&hours.len()), "{} hourly items", hours.len());
    let ratio = by_playlist[&1] as f64 / by_playlist[&2] as f64;
    assert!((2.5..3.6).contains(&ratio), "weights 3:1 gave {ratio}");
}

#[test]
fn every_track_plays_once_per_round() {
    let mut sim = Sim::new(
        rules(vec![playlist(1, PlaylistKind::Rotation { weight: 1 }, 100, 100)]),
        monday(),
    );
    for _ in 0..3 {
        let from = sim.log.len();
        (0..100).for_each(|_| sim.step());
        let round: HashSet<i64> = sim.log[from..].iter().map(|l| l.1.track).collect();
        assert_eq!(round.len(), 100, "only {} different tracks", round.len());
    }
}

#[test]
fn sequential_order_survives_edits_and_restarts() {
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 5, 1);
    p.order = Order::Sequential;
    let mut sim = Sim::new(rules(vec![p.clone()]), monday());
    (0..7).for_each(|_| sim.step());
    let tracks: Vec<i64> = sim.log.iter().map(|l| l.1.track).collect();
    assert_eq!(tracks, [1000, 1001, 1002, 1003, 1004, 1000, 1001]);

    // Restart from the stored state, with a track inserted at the front.
    let stored = serde_json::to_string(&sim.planner.state).unwrap();
    sim.planner = Planner::new(serde_json::from_str(&stored).unwrap(), []);
    let mut tracks = p.tracks.to_vec();
    tracks.insert(0, Candidate { id: 7, ..tracks[0].clone() });
    sim.rules.playlists[0].tracks = tracks.into();
    sim.step();
    assert_eq!(sim.log.last().unwrap().1.track, 1002);
}

#[test]
fn rules_are_relaxed_in_order_instead_of_falling_silent() {
    // One artist: that rule has to go, but not the others.
    let one_artist = playlist(1, PlaylistKind::Rotation { weight: 1 }, 100, 1);
    let mut sim = Sim::new(rules(vec![one_artist]), monday());
    let log = sim.run(4);
    assert!(log[1..].iter().all(|(_, d)| d.relaxed == Relaxed::Artist));

    let mut sim =
        Sim::new(rules(vec![playlist(1, PlaylistKind::Rotation { weight: 1 }, 1, 1)]), monday());
    let log = sim.run(1);
    assert!(log.len() > 10 && log[1].1.relaxed == Relaxed::Everything);

    let mut sim = Sim::new(rules(vec![]), monday());
    assert!(sim.run(1).is_empty());
}

#[test]
fn a_collaboration_blocks_each_artist_in_both_directions() {
    let mut sim = Sim::new(rules(vec![]), monday());
    for (played, requested) in [
        ("Karol G, Shakira", "Karol G"),
        ("Karol G & Shakira", "Shakira"),
        ("Shakira", "Karol G feat. Shakira"),
    ] {
        let mut queued = pick(1, 10);
        queued.track.artists = artist_keys(played);
        sim.inputs.queue.push_back(queued);
        sim.step();
        let facts = TrackFacts { id: 11, artists: artist_keys(requested), ..Default::default() };
        assert_eq!(sim.planner.conflict(&sim.rules, &facts, sim.now), Some(Relaxed::Artist));
        sim.now += 45.minutes();
        assert_eq!(sim.planner.conflict(&sim.rules, &facts, sim.now), None);
    }
}

#[test]
fn relaxing_artist_separation_favours_the_longest_gap() {
    for order in [Order::Shuffled, Order::Weighted] {
        let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 3, 3);
        p.order = order;
        let tracks = std::sync::Arc::make_mut(&mut p.tracks);
        tracks[0].artists = artist_keys("A & B");
        tracks[1].artists = artist_keys("B");
        tracks[2].artists = artist_keys("A");
        let r = rules(vec![p]);
        let now = r.timezone.to_timestamp(monday()).unwrap();
        let played = |artist, mins| Played {
            tags: Tags::default(),
            at: now - SignedDuration::from_mins(mins),
            track: mins,
            artists: artist_keys(artist),
            title: "".into(),
        };
        for seed in 0..12 {
            let history = [played("B", 35), played("A", 29), played("B", 3)];
            let mut planner = Planner::new(State::new(seed, now), history);
            let d = planner.next(&r, &mut Inputs::default(), now).unwrap();
            assert_eq!((d.track, d.relaxed), (1002, Relaxed::Artist));
        }
    }
}

#[test]
fn little_music_is_not_repeated_at_once() {
    for order in [Order::Shuffled, Order::Weighted] {
        // Two playlists with the same tracks, and one with a single track of them.
        let mut first = playlist(1, PlaylistKind::Rotation { weight: 5 }, 20, 5);
        first.order = order;
        let mut second = first.clone();
        (second.id, second.kind) = (2, PlaylistKind::Rotation { weight: 2 });
        second.tracks = second.tracks[..8].into();
        let mut third = second.clone();
        third.id = 3;
        third.tracks = third.tracks[..1].into();
        let mut sim = Sim::new(rules(vec![first, second, third]), monday());
        let tracks: Vec<i64> = sim.run(48).iter().map(|e| e.1.track).collect();
        assert!(tracks.windows(2).all(|w| w[0] != w[1]));
        let soon = tracks.windows(4).filter(|w| w[..3].contains(&w[3])).count();
        assert!(soon * 10 < tracks.len(), "{soon} of {} repeat too soon", tracks.len());
    }
}

fn pick(id: i64, track: i64) -> Pick {
    let facts = TrackFacts {
        tags: Tags::default(),
        id: track,
        artists: artist_keys(&format!("r{track}")),
        title: "".into(),
        seconds: 200.0,
        mix: Mix::default(),
    };
    Pick { id, track: facts }
}

#[test]
fn queue_requests_and_manual_playlists_have_their_order() {
    let mut r = rules(vec![
        playlist(1, PlaylistKind::Rotation { weight: 1 }, 50, 50),
        playlist(2, PlaylistKind::Manual, 50, 50),
        playlist(3, PlaylistKind::Scheduled, 50, 50),
    ]);
    r.songs_between_requests = 2;
    let mut sim = Sim::new(r, monday());
    sim.inputs.queue.push_back(pick(1, 501));
    sim.inputs.requests.extend([pick(11, 601), pick(12, 602)]);
    let until = sim.now + 20.minutes();
    sim.planner.state.manual = Some((2, Some(until)));
    (0..12).for_each(|_| sim.step());
    let sources: Vec<Source> = sim.log.iter().map(|l| l.1.source).collect();
    assert_eq!(sources[0], Source::Queue { item: 1 });
    assert_eq!(sources[1], Source::Request { request: 11 });
    assert_eq!(sources[2..4], [Source::Manual { playlist: 2 }; 2]);
    assert_eq!(sources[4], Source::Request { request: 12 });
    assert_eq!(*sources.last().unwrap(), Source::Scheduled { playlist: 3 });
    assert_eq!(sim.planner.state.manual, None, "expired");
}

#[test]
fn clockwheels_follow_their_steps_and_skip_empty_ones() {
    let mut promo = playlist(2, PlaylistKind::Manual, 3, 1);
    promo.jingle = true;
    let mut r = rules(vec![
        playlist(1, PlaylistKind::Manual, 90, 90),
        promo,
        playlist(3, PlaylistKind::Manual, 0, 1),
        playlist(4, PlaylistKind::Rotation { weight: 1 }, 30, 30),
    ]);
    let step = |content, count| ClockwheelStep { content, count };
    r.clockwheels = vec![Clockwheel {
        id: 9,
        windows: vec![window(&[], "00:00", "12:00")],
        priority: 0,
        interrupt: false,
        steps: vec![
            step(StepContent::Playlist { playlist: 1 }, 3),
            step(StepContent::Playlist { playlist: 2 }, 1),
            step(StepContent::Playlist { playlist: 3 }, 2),
            step(StepContent::Requests, 1),
        ],
    }];
    let mut sim = Sim::new(r, monday());
    sim.inputs.requests.push_back(pick(5, 700));
    (0..13).for_each(|_| sim.step());
    let short: String = sim
        .log
        .iter()
        .map(|(_, d)| d.source.playlist().map_or('r', |p| char::from_digit(p as u32, 10).unwrap()))
        .collect();
    assert_eq!(short, "1112r11121112");
    let later = monday().checked_add(13.hours()).unwrap();
    sim.now = sim.rules.timezone.to_timestamp(later).unwrap();
    sim.step();
    assert_eq!(sim.log.last().unwrap().1.source, Source::Rotation { playlist: 4 });
}

#[test]
fn clock_changes_neither_repeat_nor_lose_hours() {
    for (day, expected) in [(date(2026, 3, 29), 23), (date(2026, 10, 25), 24)] {
        let mut hourly = playlist(2, PlaylistKind::Hourly { minute: 30 }, 1, 1);
        hourly.jingle = true;
        let mut r =
            rules(vec![playlist(1, PlaylistKind::Rotation { weight: 1 }, 200, 100), hourly]);
        r.timezone = TimeZone::get("Europe/Madrid").unwrap();
        let mut sim = Sim::new(r, day.at(0, 0, 0, 0));
        let hours: Vec<i8> = sim
            .run(26)
            .iter()
            .filter(|(t, d)| d.track == 2000 && t.date() == day)
            .map(|(t, _)| t.hour())
            .collect();
        assert_eq!(hours.len(), expected, "{day}: {hours:?}");
        assert_eq!(hours.iter().collect::<HashSet<_>>().len(), expected);
    }
}

#[test]
fn interruptions_happen_once_and_on_time() {
    let mut news = playlist(2, PlaylistKind::Hourly { minute: 0 }, 1, 1);
    news.interrupt = true;
    let mut show = playlist(3, PlaylistKind::Scheduled, 20, 20);
    (show.interrupt, show.windows) = (true, vec![window(&[], "10:30", "11:00")]);
    let r = rules(vec![playlist(1, PlaylistKind::Rotation { weight: 1 }, 50, 50), news, show]);
    let mut sim = Sim::new(r, date(2026, 12, 21).at(9, 50, 0, 0));
    let mut moments = vec![];
    for _ in 0..90 * 60 {
        if sim.planner.interrupts(&sim.rules, sim.now) {
            moments.push(sim.rules.timezone.to_datetime(sim.now).strftime("%H:%M:%S").to_string());
        }
        sim.now += SignedDuration::from_secs(1);
    }
    assert_eq!(moments, ["10:00:00", "10:30:00", "11:00:00"]);
}

#[test]
fn the_program_is_chosen_for_the_start_of_playback() {
    let day = playlist(1, PlaylistKind::Rotation { weight: 1 }, 2, 2);
    let mut night = playlist(2, PlaylistKind::Scheduled, 2, 2);
    night.windows = vec![window(&[], "20:00", "23:00")];
    let mut sim = Sim::new(rules(vec![day, night]), monday().date().at(19, 59, 57, 0));
    let mut earlier = sim.planner.clone();
    let mix = sim.now + 4.seconds();
    let end = sim.now + 8.seconds();
    let f = sim.planner.next_at(&sim.rules, &mut sim.inputs, mix, end).unwrap();
    assert_eq!(f.at, mix);
    assert_eq!(f.decision.source, Source::Scheduled { playlist: 2 });

    // The fade would start before 20:00. The file ending after it does not change the choice.
    let mix = sim.now + 2.seconds();
    let f = earlier.next_at(&sim.rules, &mut sim.inputs, mix, end).unwrap();
    assert_eq!(f.decision.source, Source::Rotation { playlist: 1 });
}

#[test]
fn jingles_wait_for_the_end_without_consuming_two_places() {
    let mut jingle = playlist(1, PlaylistKind::Scheduled, 2, 1);
    jingle.jingle = true;
    jingle.order = Order::Sequential;
    let mut sim = Sim::new(rules(vec![jingle]), monday());
    for id in [1000, 1001] {
        let end = sim.now + 4.seconds();
        let f = sim.planner.next_at(&sim.rules, &mut sim.inputs, sim.now, end).unwrap();
        assert_eq!((f.at, f.decision.track), (end, id));
        sim.now = end + 2.minutes();
    }
}

#[test]
fn the_forecast_is_what_happens() {
    let mut jingles = playlist(2, PlaylistKind::EveryMinutes { minutes: 15 }, 3, 1);
    jingles.jingle = true;
    let songs = analyzed(playlist(1, PlaylistKind::Rotation { weight: 1 }, 100, 50));
    let r = rules(vec![songs, jingles]);
    let mut sim = Sim::new(Rules { harmonic: Some(0.06), ..r }, monday());
    sim.run(2);
    let (mut planner, mut inputs, mut at) = (sim.planner.clone(), sim.inputs.clone(), sim.now);
    let mut forecast = Vec::new();
    for _ in 0..20 {
        let f = planner.next_at(&sim.rules, &mut inputs, at, at).unwrap();
        forecast.push(f.decision);
        at = f.at + SignedDuration::from_secs(f.decision.seconds as i64);
    }
    let from = sim.log.len();
    (0..20).for_each(|_| sim.step());
    let real: Vec<Decision> = sim.log[from..].iter().map(|l| l.1).collect();
    assert_eq!(forecast, real);
    assert!(real.iter().any(|d| d.jingle));
}

#[test]
fn requests_are_checked_against_repetition() {
    let mut sim =
        Sim::new(rules(vec![playlist(1, PlaylistKind::Rotation { weight: 1 }, 50, 50)]), monday());
    sim.step();
    let c =
        sim.rules.playlists[0].tracks.iter().find(|c| c.id == sim.log[0].1.track).unwrap().clone();
    let facts = |id, artist: &str, title: &str| TrackFacts {
        tags: Tags::default(),
        id,
        artists: artist_keys(artist),
        title: title.into(),
        seconds: 1.0,
        mix: Mix::default(),
    };
    let check = |f: TrackFacts| sim.planner.conflict(&sim.rules, &f, sim.now);
    assert_eq!(check(facts(c.id, &c.artists[0], &c.title)), Some(Relaxed::Everything));
    assert_eq!(check(facts(99, "x", &c.title)), Some(Relaxed::ArtistAndTitle));
    assert_eq!(check(facts(99, &c.artists[0], "x")), Some(Relaxed::Artist));
    assert_eq!(check(facts(99, "x", "y")), None);
    sim.planner.veto(99, sim.now);
    assert_eq!(
        sim.planner.conflict(&sim.rules, &facts(99, "x", "y"), sim.now),
        Some(Relaxed::Everything)
    );
}

#[test]
fn a_mood_leaves_out_the_playlists_of_other_moods() {
    let rotation = PlaylistKind::Rotation { weight: 5 };
    let evening = |id, mood| {
        let mut p = in_mood(playlist(id, PlaylistKind::Scheduled, 40, 20), &[mood]);
        p.windows = vec![window(&[], "18:00", "00:00")];
        p
    };
    let mut jingles = in_mood(playlist(6, PlaylistKind::EverySongs { songs: 3 }, 4, 1), &["Party"]);
    jingles.jingle = true;
    let mut sim = Sim::new(
        rules(vec![
            playlist(1, rotation, 40, 20),
            in_mood(playlist(2, rotation, 40, 20), &["Calm"]),
            in_mood(playlist(3, rotation, 40, 20), &["Party", "Lounge"]),
            evening(4, "Calm"),
            evening(5, "Party"),
            jingles,
        ]),
        monday(),
    );
    assert_eq!(heard(sim.run(18)), HashSet::from([1, 2, 3, 6]), "without a mood, all play");
    sim.run(6);
    // Upper and lower case make no difference.
    sim.planner.state.mood = Some("calm".into());
    assert_eq!(heard(sim.run(17)), HashSet::from([1, 2]));
    sim.run(2);
    assert_eq!(heard(sim.run(4)), HashSet::from([4]), "the mood continues in the next window");
    sim.planner.state.mood = Some("Party".into());
    sim.run(1);
    assert_eq!(heard(sim.run(16)), HashSet::from([1, 3, 6]));
}

#[test]
fn a_mood_never_causes_silence_and_yields_to_what_is_chosen_by_hand() {
    let rotation = PlaylistKind::Rotation { weight: 5 };
    let mut party = in_mood(playlist(2, rotation, 40, 20), &["Party"]);
    party.windows = vec![window(&[], "12:00", "00:00")];
    let mut sim =
        Sim::new(rules(vec![in_mood(playlist(1, rotation, 40, 20), &["Calm"]), party]), monday());
    sim.planner.state.mood = Some("Party".into());
    assert_eq!(heard(sim.run(11)), HashSet::from([1]), "nothing else could play");
    assert_eq!(sim.planner.state.mood.as_deref(), Some("Party"));
    sim.run(2);
    assert_eq!(heard(sim.run(4)), HashSet::from([2]));

    let until = sim.now + 2.hours();
    sim.planner.state.manual = Some((1, Some(until)));
    sim.inputs.queue.push_back(pick(1, 1005));
    let first = sim.run(1)[0].1;
    assert_eq!(first.source, Source::Queue { item: 1 });
    assert_eq!(heard(&sim.log[sim.log.len() - 5..]), HashSet::from([1]));
    sim.run(2);
    assert_eq!(heard(sim.run(2)), HashSet::from([2]), "back to the mood");
}

#[test]
fn clockwheels_follow_the_mood() {
    let wheel = |id, lists: &[i64]| Clockwheel {
        id,
        windows: vec![],
        priority: id as i32,
        interrupt: false,
        steps: lists
            .iter()
            .map(|p| ClockwheelStep { content: StepContent::Playlist { playlist: *p }, count: 1 })
            .collect(),
    };
    let mut r = rules(vec![
        in_mood(playlist(1, PlaylistKind::Manual, 40, 20), &["Calm"]),
        in_mood(playlist(2, PlaylistKind::Manual, 40, 20), &["Party"]),
        playlist(3, PlaylistKind::Manual, 40, 20),
    ]);
    r.clockwheels = vec![wheel(1, &[1, 3]), wheel(2, &[2])];
    let mut sim = Sim::new(r, monday());
    assert_eq!(heard(sim.run(3)), HashSet::from([2]), "the higher priority");
    sim.planner.state.mood = Some("Calm".into());
    assert_eq!(heard(sim.run(3)), HashSet::from([1, 3]), "a wheel of another mood is left out");
    sim.rules.clockwheels = vec![wheel(1, &[1, 2, 3])];
    assert_eq!(heard(sim.run(3)), HashSet::from([1, 3]), "and so is a step");
}

/// Gives tracks a tempo from 80 to 160 and every key.
fn analyzed(mut p: Playlist) -> Playlist {
    let tracks = p.tracks.iter().enumerate().map(|(i, c)| {
        let bpm = 80.0 + (i * 29 % 81) as f32;
        Candidate {
            mix: Mix { bpm: Some(bpm), key: Some((i * 7 % 24) as u8), ..Mix::default() },
            ..c.clone()
        }
    });
    p.tracks = tracks.collect();
    p
}

fn mixes(rules: &Rules, log: &[(DateTime, Decision)]) -> Vec<Mix> {
    let all: HashMap<i64, Mix> =
        rules.playlists.iter().flat_map(|p| p.tracks.iter().map(|c| (c.id, c.mix))).collect();
    log.iter().filter(|(_, d)| !d.jingle).map(|(_, d)| all[&d.track]).collect()
}

/// Share of the changes with a close tempo, and with a key that fits as well.
fn quality(mixes: &[Mix]) -> (f64, f64) {
    let share = |fits: &dyn Fn(&Mix, &Mix) -> bool| {
        let good = mixes.windows(2).filter(|w| fits(&w[0], &w[1])).count();
        good as f64 / (mixes.len() - 1) as f64
    };
    (share(&|a, b| a.tempo_fits(b, 0.06)), share(&|a, b| a.tempo_fits(b, 0.06) && a.key_fits(b)))
}

#[test]
fn songs_fit_together_without_breaking_a_rule() {
    let lists = || {
        let mut jingles = playlist(3, PlaylistKind::EverySongs { songs: 4 }, 3, 1);
        jingles.jingle = true;
        vec![
            analyzed(playlist(1, PlaylistKind::Rotation { weight: 3 }, 400, 90)),
            analyzed(playlist(2, PlaylistKind::Rotation { weight: 1 }, 200, 50)),
            jingles,
        ]
    };
    let mut plain = Sim::new(rules(lists()), monday());
    plain.run(72);
    let mut fitting = Sim::new(Rules { harmonic: Some(0.06), ..rules(lists()) }, monday());
    fitting.run(72);
    let before = quality(&mixes(&plain.rules, &plain.log));
    let after = quality(&mixes(&fitting.rules, &fitting.log));
    assert!(before.0 < 0.35 && after.0 > 0.8, "{before:?} {after:?}");
    assert!(before.1 < 0.1 && after.1 > 0.5, "{before:?} {after:?}");

    assert!(fitting.log.iter().all(|(_, d)| d.relaxed == Relaxed::Nothing));
    let of = |p| fitting.log.iter().filter(|(_, d)| d.source.playlist() == Some(p)).count() as f64;
    assert!((2.5..3.5).contains(&(of(1) / of(2))), "the weights still count");
    // Every song once before the first one comes back.
    let first: Vec<i64> =
        fitting.log.iter().map(|(_, d)| d.track).filter(|t| t / 1000 == 1).take(400).collect();
    assert_eq!(first.iter().collect::<HashSet<_>>().len(), 400);
}

#[test]
fn the_best_group_with_songs_is_used() {
    let song = |id: i64, bpm: Option<f32>, key: Option<u8>| Candidate {
        entries: Default::default(),
        tags: Tags::default(),
        id,
        artists: artist_keys(&id.to_string()),
        title: format!("{id}").into(),
        weight: 1,
        seconds: 200.0,
        mix: Mix { bpm, key, ..Mix::default() },
    };
    // Key 14 is 8A. After that song, the others follow from the best to the worst.
    let songs = [
        song(1, Some(120.0), Some(14)),
        song(2, Some(125.0), Some(16)), // both, 9A
        song(3, Some(61.0), Some(3)),   // half the tempo
        song(4, Some(100.0), Some(15)), // only the key, 8B
        song(5, None, None),
    ];
    for order in [Order::Shuffled, Order::Weighted] {
        for seed in 0..40 {
            for (left, expected) in [(5, 2), (4, 3), (3, 4), (2, 5)] {
                let mut list = playlist(9, PlaylistKind::Rotation { weight: 1 }, 0, 1);
                list.order = order;
                // Without the better ones.
                list.tracks = songs[songs.len() - left + 1..].into();
                let mut inputs = Inputs::default();
                let c = &songs[0];
                let track = TrackFacts {
                    tags: Tags::default(),
                    id: c.id,
                    artists: c.artists.clone(),
                    title: c.title.clone(),
                    seconds: c.seconds,
                    mix: c.mix,
                };
                inputs.requests.push_back(Pick { id: 1, track });
                let r = Rules { harmonic: Some(0.06), ..rules(vec![list]) };
                let now = r.timezone.to_timestamp(monday()).unwrap();
                let mut planner = Planner::new(State::new(seed, now), []);
                assert_eq!(planner.next(&r, &mut inputs, now).unwrap().track, 1);
                // It is remembered after a restart.
                let state = serde_json::to_string(&planner.state).unwrap();
                let mut planner = Planner::new(serde_json::from_str(&state).unwrap(), []);
                let now = now + 200.seconds();
                assert_eq!(planner.next(&r, &mut inputs, now).unwrap().track, expected);
            }
        }
    }
}

#[test]
fn a_step_in_energy_counts_more_than_the_tempo() {
    let song = |id: i64, bpm: f32, energy: Option<(f32, f32)>| Candidate {
        entries: Default::default(),
        tags: Tags::default(),
        id,
        artists: artist_keys(&id.to_string()),
        title: format!("{id}").into(),
        weight: 1,
        seconds: 200.0,
        mix: Mix {
            bpm: Some(bpm),
            key: Some(14),
            energy_start: energy.map(|e| e.0),
            energy_end: energy.map(|e| e.1),
            ..Default::default()
        },
    };
    let first = song(1, 101.0, Some((7.0, 8.0)));
    let ballad = song(2, 103.0, Some((3.0, 8.0)));
    let dance = song(3, 130.0, Some((8.0, 3.0)));
    let unknown = song(4, 101.0, None);
    let cases = [
        (vec![ballad.clone(), dance.clone()], 3),
        // Without data nothing speaks against it.
        (vec![ballad.clone(), unknown], 4),
        // If all of them are a step, the tempo decides again.
        (vec![ballad, song(5, 130.0, Some((2.0, 2.0)))], 2),
    ];
    for (tracks, expected) in cases {
        for seed in 0..20 {
            let mut list = playlist(9, PlaylistKind::Rotation { weight: 1 }, 0, 1);
            list.tracks = tracks.clone().into();
            let mut inputs = Inputs::default();
            let c = first.clone();
            let track = TrackFacts {
                tags: Tags::default(),
                id: c.id,
                artists: c.artists,
                title: c.title,
                seconds: c.seconds,
                mix: c.mix,
            };
            inputs.requests.push_back(Pick { id: 1, track });
            let r = Rules { harmonic: Some(0.06), ..rules(vec![list]) };
            let now = r.timezone.to_timestamp(monday()).unwrap();
            let mut planner = Planner::new(State::new(seed, now), []);
            planner.next(&r, &mut inputs, now).unwrap();
            let next = planner.next(&r, &mut inputs, now + 200.seconds()).unwrap();
            assert_eq!(next.track, expected);
        }
    }
}

#[test]
fn tempo_and_key_fit() {
    let mix = |bpm, key| Mix { bpm, key, ..Mix::default() };
    for (a, b, fits) in [
        (100.0, 106.0, true),
        (106.0, 100.0, true),
        (100.0, 106.1, false),
        (70.0, 140.0, true),
        (143.0, 70.0, true),
        (90.0, 135.0, false),
    ] {
        assert_eq!(mix(Some(a), None).tempo_fits(&mix(Some(b), None), 0.06), fits, "{a} {b}");
    }
    assert!(!mix(None, None).tempo_fits(&mix(None, None), 0.06));
    assert!(!mix(None, None).key_fits(&mix(None, None)));
}

#[test]
fn a_state_of_an_earlier_version_is_understood() {
    let now = Timestamp::UNIX_EPOCH;
    let mut state = serde_json::to_value(State::new(1, now)).unwrap();
    state.as_object_mut().unwrap().remove("last_mix").unwrap();
    serde_json::from_value::<State>(state).unwrap();
}

#[test]
fn a_sequence_saves_the_bridge_for_later() {
    // Both ends fit the middle. Starting in the middle would force a tempo jump.
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 5, 5);
    for (c, bpm) in
        std::sync::Arc::make_mut(&mut p.tracks).iter_mut().zip([110., 115., 120., 125., 130.])
    {
        c.mix = Mix { bpm: Some(bpm), key: Some(4), ..Default::default() };
    }
    let mut r = rules(vec![p]);
    r.harmonic = Some(0.05);
    let mut sim = Sim::new(r, monday());
    for _ in 0..5 {
        sim.step();
    }
    let ids: Vec<_> = sim.log.iter().map(|(_, d)| d.track).collect();
    assert!(ids.windows(2).all(|pair| pair[0].abs_diff(pair[1]) == 1), "{ids:?}");
    assert_eq!(sim.log[0].1.reason, Reason::Sequence);
}

#[test]
fn energy_moves_across_midnight_in_station_time() {
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 3, 3);
    for (c, energy) in std::sync::Arc::make_mut(&mut p.tracks).iter_mut().zip([4., 6., 8.]) {
        c.mix.energy = Some(energy);
    }
    let mut r = rules(vec![p]);
    r.dj.energy = vec![EnergyCurve { window: window(&[1], "22:00", "02:00"), start: 4., end: 8. }];
    for (hours, id) in [(22_i64, 1000), (24, 1001), (25, 1002)] {
        let mut sim = Sim::new(r.clone(), monday() + hours.hours() + 15.minutes());
        sim.step();
        assert_eq!(sim.log[0].1.track, id);
        assert_eq!(sim.log[0].1.reason, Reason::EnergyCurve);
    }
}

#[test]
fn durations_leave_room_for_an_hourly_jingle_without_cutting() {
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 3, 3);
    for (c, secs) in std::sync::Arc::make_mut(&mut p.tracks).iter_mut().zip([180., 124., 202.]) {
        c.seconds = secs;
    }
    let mut jingle = playlist(2, PlaylistKind::Hourly { minute: 0 }, 1, 1);
    jingle.jingle = true;
    let mut r = rules(vec![p, jingle]);
    r.dj.align_hour = true;
    r.crossfade = 4.;
    let mut sim = Sim::new(r, monday() + 55.minutes());
    let a = sim.planner.next(&sim.rules, &mut sim.inputs, sim.now).unwrap();
    assert_eq!(a.reason, Reason::Timing);
    let second = sim.now + SignedDuration::from_secs(a.seconds as i64 - 4);
    let b = sim.planner.next(&sim.rules, &mut sim.inputs, second).unwrap();
    let end = second + SignedDuration::from_secs(b.seconds as i64);
    assert_eq!(end, sim.now + 5.minutes());
    let f = sim.planner.next_at(&sim.rules, &mut sim.inputs, end - 4.seconds(), end).unwrap();
    assert_eq!((f.at, f.decision.source), (end, Source::Hourly { playlist: 2 }));
}

#[test]
fn an_hourly_jingle_of_another_mood_leaves_the_overlap_in_place() {
    let mut songs = playlist(1, PlaylistKind::Rotation { weight: 1 }, 2, 2);
    for (c, secs) in std::sync::Arc::make_mut(&mut songs.tracks).iter_mut().zip([180., 184.]) {
        c.seconds = secs;
    }
    let mut jingle = playlist(2, PlaylistKind::Hourly { minute: 0 }, 1, 1);
    jingle.jingle = true;
    let mut r = rules(vec![songs, in_mood(jingle, &["Party"])]);
    r.dj.align_hour = true;
    r.crossfade = 4.;
    let mut sim = Sim::new(r, monday() + 57.minutes());
    sim.planner.state.mood = Some("Calm".into());
    sim.step();
    assert_eq!(sim.log[0].1.seconds, 184.);
}

#[test]
fn beat_matching_prefers_reliable_tempo_within_six_percent() {
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 3, 3);
    let mix = |bpm, reliable_beats| Mix {
        bpm: Some(bpm),
        key: Some(3),
        reliable_beats,
        ..Default::default()
    };
    for (c, m) in std::sync::Arc::make_mut(&mut p.tracks).iter_mut().zip([
        mix(120., false),
        mix(132., true),
        mix(124., true),
    ]) {
        c.mix = m;
    }
    let mut r = rules(vec![p]);
    r.beat_match = true;
    r.harmonic = Some(0.12);
    r.crossfade = 4.;
    let mut sim = Sim::new(r, monday());
    let mut q = pick(1, 99);
    q.track.mix = mix(120., true);
    sim.inputs.queue.push_back(q);
    sim.step();
    sim.step();
    assert_eq!(sim.log[1].1.track, 1002);
}

#[test]
fn a_jingle_breaks_the_beat_transition() {
    let mut music = playlist(1, PlaylistKind::Rotation { weight: 1 }, 2, 2);
    for c in std::sync::Arc::make_mut(&mut music.tracks) {
        c.mix = Mix { bpm: Some(120.), key: Some(3), reliable_beats: true, ..Default::default() };
    }
    let mut jingle = playlist(2, PlaylistKind::EverySongs { songs: 1 }, 1, 1);
    jingle.jingle = true;
    let mut r = rules(vec![music, jingle]);
    r.beat_match = true;
    r.crossfade = 4.;
    let mut sim = Sim::new(r, monday());
    for _ in 0..3 {
        sim.step();
    }
    assert!(sim.log[1].1.jingle);
    assert!(!sim.log[2].1.jingle);
    assert_ne!(sim.log[2].1.reason, Reason::Beats);
}

#[test]
fn emergency_yields_to_the_program_and_closing_hours() {
    let backup = playlist(9, PlaylistKind::Manual, 3, 3);
    let mut normal = playlist(1, PlaylistKind::Rotation { weight: 1 }, 3, 3);
    normal.windows = vec![window(&[], "10:00", "11:00")];
    let mut r = rules(vec![normal, backup]);
    r.closed = vec![window(&[], "11:00", "12:00")];
    let mut sim = Sim::new(r, monday());
    sim.step();
    assert!(sim.log.is_empty());
    sim.rules.dj.emergency_playlist = Some(9);
    sim.step();
    assert_eq!(sim.log[0].1.source, Source::Emergency { playlist: 9 });
    sim.now += 10.hours();
    sim.step();
    assert_eq!(sim.log[1].1.source, Source::Rotation { playlist: 1 });
    sim.now += 1.hour();
    sim.step();
    assert_eq!(sim.log.len(), 2);
}

#[test]
fn separation_by_album_and_genre_is_optional_and_expires() {
    let mut sim = Sim::new(rules(vec![]), monday());
    let mut q = pick(1, 12);
    q.track.tags = Tags::new("Original", "Latín");
    sim.inputs.queue.push_back(q);
    sim.step();
    let album = TrackFacts { tags: Tags::new("original", ""), ..Default::default() };
    let genre = TrackFacts { tags: Tags::new("", "Latin"), ..Default::default() };
    assert_eq!(sim.planner.conflict(&sim.rules, &album, sim.now), None);
    sim.rules.separation.album_minutes = 60;
    sim.rules.separation.genre_minutes = 30;
    for c in [&album, &genre] {
        assert_eq!(sim.planner.conflict(&sim.rules, c, sim.now), Some(Relaxed::AlbumOrGenre));
    }
    sim.now += 30.minutes();
    assert_eq!(sim.planner.conflict(&sim.rules, &genre, sim.now), None);
    assert_eq!(sim.planner.conflict(&sim.rules, &album, sim.now), Some(Relaxed::AlbumOrGenre));
}

#[test]
fn votes_only_nudge_eligible_draws_above_the_minimum() {
    let mut r = rules(vec![playlist(1, PlaylistKind::Rotation { weight: 1 }, 2, 2)]);
    let now = r.timezone.to_timestamp(monday()).unwrap();
    let count = |r: &Rules, total| {
        (0..2000)
            .filter(|&seed| {
                let mut plan = Planner::new(State::new(seed, now), []);
                plan.set_ratings(HashMap::from([(1000, (total, total)), (1001, (0, total))]));
                plan.next(r, &mut Inputs::default(), now).unwrap().track == 1000
            })
            .count()
    };
    let plain = count(&r, 100);
    assert!((930..1070).contains(&plain));
    r.dj.use_votes = true;
    let low = count(&r, 4);
    let high = count(&r, 5);
    assert!((930..1070).contains(&low));
    assert!((1080..1230).contains(&high), "{high}");
}

fn transition(end: f32, tail: Option<f32>, cfg: EntrySettings) -> Decision {
    use rustycast_cues::{Section, SectionKind};
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 1, 1);
    let c = &mut std::sync::Arc::make_mut(&mut p.tracks)[0];
    c.mix = Mix {
        reliable_beats: true,
        start: 2.,
        energy_start: Some(2.),
        energy_end: Some(6.),
        vocal_in: Some(38.),
        mix_at: Some(140.),
        ..Default::default()
    };
    let rhythm = Section {
        time: 24.,
        kind: SectionKind::Rhythm,
        energy: 6.,
        soft_intro: true,
        pulse: true,
        phrase: true,
        confidence: 0.9,
        vocal_in: Some(16.),
        ..Default::default()
    };
    c.entries = vec![
        Section { time: 12., energy: 8., confidence: 0.2, ..rhythm },
        rhythm,
        Section { time: 40., kind: SectionKind::Verse, energy: 8., vocal_in: Some(0.), ..rhythm },
        Section { time: 44., kind: SectionKind::Chorus, energy: 9., vocal_in: Some(0.), ..rhythm },
    ]
    .into();
    let mut r = rules(vec![p]);
    r.crossfade = 8.;
    r.dj.entry = cfg;
    let mut sim = Sim::new(r, monday());
    let mut q = pick(1, 99);
    q.track.mix = Mix { energy_end: Some(end), vocal_tail: tail, ..Default::default() };
    sim.inputs.queue.push_back(q);
    sim.step();
    sim.step();
    sim.log[1].1
}

#[test]
fn the_same_song_can_keep_its_intro_or_start_at_the_beat_or_verse() {
    use rustycast_cues::SectionKind;
    let smart = EntrySettings { mode: EntryMode::Smart, ..Default::default() };
    assert!(transition(8., None, EntrySettings::default()).entry.is_none());
    assert!(transition(3., None, smart).entry.is_none());
    let beat = transition(6., None, smart);
    assert_eq!(beat.entry.unwrap().kind, SectionKind::Rhythm);
    assert_eq!(beat.seconds, 128.);
    let verse = transition(8., None, smart);
    assert_eq!(verse.entry.unwrap().kind, SectionKind::Verse);
    assert_eq!(verse.seconds, 112.);
    assert_eq!(transition(9., None, smart).entry.unwrap().kind, SectionKind::Verse);
    assert!(transition(8., None, EntrySettings { max_skip: 18, ..smart }).entry.is_none());
    assert_eq!(
        transition(8., None, EntrySettings { max_skip: 30, ..smart }).entry.unwrap().kind,
        SectionKind::Rhythm
    );
}

#[test]
fn a_vocal_tail_prefers_a_lead_in_before_the_verse() {
    let cfg = EntrySettings { mode: EntryMode::Smart, avoid_vocals: true, ..Default::default() };
    assert_eq!(transition(8., Some(0.), cfg).entry.unwrap().time, 24.);
    assert_eq!(transition(8., Some(9.), cfg).entry.unwrap().time, 40.);
}

#[test]
fn a_voice_must_not_be_cut_and_a_lead_in_tracks_the_actual_overlap() {
    use rustycast_cues::{Section, SectionKind};
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 1, 1);
    let c = &mut std::sync::Arc::make_mut(&mut p.tracks)[0];
    c.mix = Mix {
        reliable_beats: true,
        energy_start: Some(2.),
        vocal_in: Some(31.7),
        ..Default::default()
    };
    let verse = Section {
        time: 32.,
        kind: SectionKind::Verse,
        energy: 8.,
        soft_intro: true,
        pulse: true,
        phrase: true,
        confidence: 1.,
        vocal_in: Some(0.),
        ..Default::default()
    };
    c.entries = vec![verse].into();
    let simulate = |p: Playlist, fade: f32| {
        let mut r = rules(vec![p]);
        r.crossfade = fade;
        r.dj.entry.mode = EntryMode::Smart;
        let mut sim = Sim::new(r, monday());
        let mut q = pick(1, 99);
        q.track.mix = Mix { energy_end: Some(8.), ..Default::default() };
        sim.inputs.queue.push_back(q);
        sim.step();
        sim.step();
        sim.log[1].1.entry.map(|s| s.time)
    };
    assert_eq!(simulate(p.clone(), 4.), None);
    let c = &mut std::sync::Arc::make_mut(&mut p.tracks)[0];
    let mut map = rustycast_cues::Structure {
        bars: vec![22., 24., 26., 28., 30.],
        sections: vec![verse],
        vocals: vec![[31.7, 52.]],
        energy: vec![7.; 15],
        ..Default::default()
    };
    map.add_pickups(0.);
    c.entries = map.sections.into();
    assert_eq!(simulate(p.clone(), 4.), Some(28.));
    assert_eq!(simulate(p.clone(), 8.), Some(24.));
    let c = &mut std::sync::Arc::make_mut(&mut p.tracks)[0];
    c.mix.evidence = Some(rustycast_cues::Evidence { tempo: 0.95, bar: 0.05, voice: 0.9 });
    assert_eq!(simulate(p, 4.), None);
}

#[test]
fn a_loud_body_cannot_hide_a_quiet_opening_in_the_twenty_second_average() {
    use rustycast_cues::{Profile, Section, SectionKind};
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 1, 1);
    let c = &mut std::sync::Arc::make_mut(&mut p.tracks)[0];
    let loud = Profile { energy: 8., ..Default::default() };
    let quiet = Profile { energy: 2., ..Default::default() };
    c.mix = Mix {
        reliable_beats: true,
        energy_start: Some(8.),
        opening: Some(quiet),
        ..Default::default()
    };
    c.entries = vec![Section {
        time: 12.,
        kind: SectionKind::Rhythm,
        energy: 8.,
        pulse: true,
        soft_intro: true,
        confidence: 1.,
        phrase: true,
        profile: Some(loud),
        ..Default::default()
    }]
    .into();
    let mut r = rules(vec![p]);
    r.crossfade = 4.;
    r.dj.entry.mode = EntryMode::Smart;
    let mut sim = Sim::new(r, monday());
    let mut q = pick(1, 99);
    q.track.mix = Mix { energy_end: Some(8.), exit: Some(loud), ..Default::default() };
    sim.inputs.queue.push_back(q);
    sim.step();
    sim.step();
    assert_eq!(sim.log[1].1.entry.map(|e| e.time), Some(12.));
}

#[test]
fn an_energy_schedule_keeps_other_musical_reasons_visible() {
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 2, 2);
    for track in std::sync::Arc::make_mut(&mut p.tracks) {
        track.mix = Mix { energy: Some(7.2), bpm: Some(120.), key: Some(14), ..Default::default() };
    }
    let mut r = rules(vec![p]);
    r.harmonic = Some(0.06);
    r.dj.energy = vec![EnergyCurve { window: window(&[1], "22:00", "02:00"), start: 4., end: 8. }];
    let mut sim = Sim::new(r, monday() + 22.hours());
    sim.step();
    sim.step();
    assert_eq!(sim.log[1].1.reason, Reason::Harmony);
    let info = sim.log[1].1.selection;
    assert!(info.key && info.tempo && !info.energy_fit);
    assert_eq!(info.energy, Some(7.2));
    assert!((info.target.unwrap() - 4.04).abs() < 0.02);
    assert!(!sim.log[0].1.selection.tempo);
}

#[test]
fn smart_avoids_starting_a_verse_on_top_of_another_voice_even_without_the_strict_filter() {
    let smart = EntrySettings { mode: EntryMode::Smart, ..Default::default() };
    assert_eq!(transition(8., Some(0.), smart).entry.unwrap().time, 24.);
}

#[test]
fn smart_prefers_a_clean_beat_after_a_fade_and_leaves_room_for_a_first_word() {
    use rustycast_cues::{Profile, Section, SectionKind};
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 1, 1);
    let c = &mut std::sync::Arc::make_mut(&mut p.tracks)[0];
    c.mix = Mix {
        reliable_beats: true,
        energy_start: Some(2.),
        vocal_in: Some(40.),
        ..Default::default()
    };
    let rhythm = Section {
        time: 24.,
        kind: SectionKind::Rhythm,
        energy: 7.,
        pulse: true,
        phrase: true,
        confidence: 0.95,
        soft_intro: true,
        vocal_in: Some(16.),
        ..Default::default()
    };
    let verse =
        Section { time: 40., kind: SectionKind::Verse, energy: 8., vocal_in: Some(0.), ..rhythm };
    let choose = |fading_end, points: Vec<Section>| {
        let mut list = p.clone();
        std::sync::Arc::make_mut(&mut list.tracks)[0].entries = points.into();
        let mut r = rules(vec![list]);
        r.crossfade = 4.;
        r.dj.entry.mode = EntryMode::Smart;
        let mut sim = Sim::new(r, monday());
        let mut q = pick(1, 99);
        q.track.mix = Mix {
            energy_end: Some(8.),
            fading_end,
            exit: Some(Profile {
                energy: 8.,
                level: if fading_end { 0.4 } else { 0.9 },
                ..Default::default()
            }),
            ..Default::default()
        };
        sim.inputs.queue.push_back(q);
        sim.step();
        sim.step();
        sim.log[1].1
    };
    assert!(choose(true, vec![rhythm, verse]).mix.beat_start);
    assert!(choose(false, vec![verse]).entry.is_none());
}

#[test]
fn the_explanation_does_not_promise_beat_matching_on_a_direct_start() {
    let mut p = playlist(1, PlaylistKind::Rotation { weight: 1 }, 1, 1);
    let common = Mix { bpm: Some(120.), key: Some(0), reliable_beats: true, ..Default::default() };
    std::sync::Arc::make_mut(&mut p.tracks)[0].mix = Mix { beat_start: true, ..common };
    let mut r = rules(vec![p]);
    r.crossfade = 4.;
    r.beat_match = true;
    r.dj.entry.mode = EntryMode::Smart;
    let mut sim = Sim::new(r, monday());
    let mut q = pick(1, 99);
    q.track.mix = Mix { fading_end: true, overlap: Some(4.), ..common };
    sim.inputs.queue.push_back(q);
    sim.step();
    sim.step();
    assert_ne!(sim.log[1].1.reason, Reason::Beats);
}
