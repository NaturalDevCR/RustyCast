use rustycast_scheduler::{Relaxed, Source};
use rustycast_store::*;

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("test.db")).unwrap();
    (dir, store)
}

fn file(path: &str, artist: &str, title: &str) -> FileInfo {
    FileInfo {
        path: path.into(),
        size: 1000,
        artist: artist.into(),
        title: title.into(),
        ..Default::default()
    }
}

fn analysis(hash: u8) -> AnalysisResult {
    AnalysisResult {
        duration: 200.0,
        lufs: Some(-9.5),
        true_peak: 0.3,
        cue: CuePoints { cue_in: Some(0.5), cue_out: Some(198.0), mix_at: Some(190.0) },
        waveform: vec![1, 2, 3],
        fingerprint: vec![7, u32::MAX],
        content_hash: vec![hash; 32],
    }
}

fn search(store: &Store, text: &str) -> Vec<String> {
    let q = TrackQuery { search: text.into(), ..Default::default() };
    store.tracks(&q).unwrap().0.into_iter().map(|t| t.title).collect()
}

#[test]
fn search_ignores_accents_and_survives_strange_input() {
    let (_dir, s) = store();
    s.save_file(&file("Maná/Rayando el sol.mp3", "Maná", "Rayando el sol")).unwrap();
    let id = s.save_file(&file("abba/dq.mp3", "ABBA", "Dancing Queen")).unwrap();
    assert_eq!(search(&s, "mana ray"), ["Rayando el sol"]);
    assert_eq!(search(&s, "QUEEN abba"), ["Dancing Queen"]);
    assert_eq!(search(&s, "").len(), 2);
    for odd in ["\"", "* OR", "a AND (", "NEAR(", "-", "'; DROP TABLE track"] {
        search(&s, odd);
    }
    let mut renamed = file("abba/dq.mp3", "ABBA", "Waterloo");
    s.save_file(&renamed).unwrap();
    assert!(search(&s, "dancing").is_empty(), "the index follows changes");
    assert_eq!(search(&s, "waterloo"), ["Waterloo"]);
    renamed.title = "Fernando".into();
    s.save_tags(id, &renamed, &[1]).unwrap();
    assert_eq!(search(&s, "fernando"), ["Fernando"]);
}

#[test]
fn folders_feed_playlists() {
    let (_dir, s) = store();
    let st = s.create_station("lobby", "Lobby").unwrap();
    assert!(matches!(s.create_station("lobby", "Again"), Err(StoreError::Taken(_))));
    let a = s.save_file(&file("jazz/a.mp3", "A", "a")).unwrap();
    let b = s.save_file(&file("jazz/cool/b.mp3", "B", "b")).unwrap();
    let c = s.save_file(&file("jazzy/c.mp3", "C", "c")).unwrap();
    let d = s.save_file(&file("d.mp3", "D", "d")).unwrap();
    let p = s.create_playlist(st.id, "Jazz", &PlaylistSettings::default()).unwrap();
    s.set_playlist_folders(p.id, &["jazz".into()]).unwrap();
    s.add_playlist_tracks(p.id, &[d, a, 999]).unwrap();
    let ids = |s: &Store| s.candidates(p.id).unwrap().iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(&s), [d, a, b], "listed first, then from folders, without repeating");
    s.order_playlist_tracks(p.id, &[a, d]).unwrap();
    assert_eq!(ids(&s), [a, d, b]);
    s.mark_failed(d, "broken").unwrap();
    s.mark_missing(&[a]).unwrap();
    assert_eq!(ids(&s), [b]);
    assert_eq!(s.playlist(p.id).unwrap().tracks, 1);
    let q = |filter| s.tracks(&TrackQuery { filter, ..Default::default() }).unwrap();
    assert_eq!(q(TrackFilter::Unassigned).0.iter().map(|t| t.id).collect::<Vec<_>>(), [c]);
    assert_eq!(q(TrackFilter::Problems).1, 2);

    // Renaming a folder takes the tracks and the playlist with it.
    s.move_folder("jazz", "Jazz & Blues").unwrap();
    assert_eq!(s.track(b).unwrap().path, "Jazz & Blues/cool/b.mp3");
    assert_eq!(s.track(c).unwrap().path, "jazzy/c.mp3");
    assert_eq!(ids(&s), [b]);
    let sub = TrackQuery { folder: Some("Jazz & Blues".into()), ..Default::default() };
    assert_eq!(s.tracks(&sub).unwrap().1, 2);
    assert_eq!(s.tracks(&TrackQuery { direct: true, ..sub }).unwrap().1, 1);

    let (tracks, total) = s.requestable(st.id, "", 50, 0).unwrap();
    assert_eq!((tracks.len(), total), (0, 0), "not analyzed yet");
    s.save_analysis(b, &analysis(1)).unwrap();
    assert_eq!(s.requestable(st.id, "b", 50, 0).unwrap().1, 1);
    assert!(s.is_requestable(st.id, b).unwrap() && !s.is_requestable(st.id, c).unwrap());
}

#[test]
fn manual_cues_survive_a_new_analysis() {
    let (_dir, s) = store();
    let id = s.save_file(&file("a.mp3", "A", "a")).unwrap();
    assert_eq!(s.next_unanalyzed(&[]).unwrap().unwrap().0, id);
    assert!(s.next_unanalyzed(&[id]).unwrap().is_none());
    s.save_analysis(id, &analysis(1)).unwrap();
    let manual = CuePoints { cue_in: Some(3.0), ..Default::default() };
    s.set_cue(id, &manual, -2.0).unwrap();
    s.save_analysis(id, &analysis(1)).unwrap();
    let t = s.track(id).unwrap();
    assert_eq!(t.cue(), CuePoints { cue_in: Some(3.0), cue_out: Some(198.0), mix_at: Some(190.0) });
    assert_eq!((t.gain_db, s.waveform(id).unwrap()), (-2.0, vec![1, 2, 3]));
    assert_eq!(s.fingerprint(id).unwrap(), [7, u32::MAX]);
    s.each_fingerprint(|i, print| assert_eq!((i, print.len()), (id, 2))).unwrap();
}

#[test]
fn duplicates_are_grouped_and_can_be_dismissed() {
    let (_dir, s) = store();
    let ids: Vec<i64> = ["a.mp3", "b.flac", "c.mp3", "d.mp3"]
        .iter()
        .map(|p| s.save_file(&file(p, "A", p)).unwrap())
        .collect();
    for (i, id) in ids.iter().enumerate() {
        s.save_analysis(*id, &analysis(if i == 2 { 0 } else { i as u8 })).unwrap();
    }
    assert!(s.save_duplicates(ids[1], &[(ids[0], 0.9), (ids[1], 1.0)]).unwrap());
    assert!(s.save_duplicates(ids[2], &[]).unwrap(), "identical content");
    assert!(!s.save_duplicates(ids[3], &[]).unwrap());
    let groups = s.duplicates().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!((groups[0].tracks.len(), groups[0].exact), (3, false));
    assert_eq!(groups[0].tracks[0].path, "b.flac", "lossless is the one to keep");
    s.dismiss_duplicates(&ids).unwrap();
    assert!(s.duplicates().unwrap().is_empty());
}

#[test]
fn queue_requests_and_history_belong_together() {
    let (_dir, s) = store();
    let st = s.create_station("bar", "Bar").unwrap().id;
    let t: Vec<i64> =
        (0..3).map(|i| s.save_file(&file(&format!("{i}.mp3"), "Feat. X", "T")).unwrap()).collect();
    let last = s.enqueue(st, t[0], false, "ana").unwrap();
    s.enqueue(st, t[1], true, "ana").unwrap();
    let queue: Vec<i64> = s.queue(st).unwrap().iter().map(|p| p.track.id).collect();
    assert_eq!(queue, [t[1], t[0]]);

    let r = s.add_request(st, t[2], "device", "10.0.0.1", false).unwrap();
    assert!(s.approved_requests(st).unwrap().is_empty());
    assert_eq!(s.request_counts(st, "device", "10.0.0.2").unwrap(), (1, 0, 1));
    assert!(s.is_waiting(st, t[2]).unwrap());
    s.set_request_status(r.id, RequestStatus::Approved).unwrap();
    assert_eq!(s.approved_requests(st).unwrap()[0].id, r.id);

    let start = |track, source| {
        let h = NewHistory {
            station: st,
            track,
            source,
            playlist: "",
            jingle: false,
            relaxed: Relaxed::Nothing,
            listeners: 4,
        };
        s.start_history(&h).unwrap()
    };
    start(t[0], Source::Queue { item: last });
    assert_eq!(s.queue(st).unwrap().len(), 1);
    let h = start(t[2], Source::Request { request: r.id });
    assert_eq!(s.request(r.id).unwrap().status, RequestStatus::Playing);
    s.end_history(h.id, 12.5, "skipped").unwrap();
    start(t[1], Source::Rotation { playlist: 1 });
    assert_eq!(s.request(r.id).unwrap().status, RequestStatus::Played);
    let history = s.history(st, 0, i64::MAX, None, 10).unwrap();
    assert_eq!((history.len(), history[1].seconds, history[1].listeners), (3, Some(12.5), 4));
    assert_eq!(s.recent_plays(st, 0).unwrap().len(), 3);

    s.forget_track(t[2]).unwrap();
    assert_eq!(
        s.history(st, 0, i64::MAX, None, 10).unwrap()[1].title,
        "T",
        "history keeps the name"
    );
    s.delete_station(st).unwrap();
    assert!(s.history(st, 0, i64::MAX, None, 10).unwrap().is_empty());
}

#[test]
fn there_is_always_an_administrator() {
    let (_dir, s) = store();
    let admin = s.create_first_user("Ana", "hash").unwrap();
    assert!(s.create_first_user("Eve", "hash").is_err());
    assert!(matches!(s.delete_user(admin.id), Err(StoreError::LastAdmin)));
    assert!(matches!(
        s.update_user(admin.id, "Ana", Role::Operator, &None),
        Err(StoreError::LastAdmin)
    ));
    assert_eq!(s.users().unwrap()[0].role, Role::Admin, "the change was undone");
    assert!(matches!(s.create_user("ANA", "x", Role::Viewer, &None), Err(StoreError::Taken(_))));
    let user = s.create_user("Luis", "x", Role::Manager, &Some(vec![3])).unwrap();
    assert_eq!(user.stations, Some(vec![3]));

    s.create_session(b"one", user.id, now() + 60).unwrap();
    s.create_session(b"old", user.id, now() - 1).unwrap();
    assert_eq!(s.session(b"one").unwrap().unwrap().name, "Luis");
    assert!(s.session(b"old").unwrap().is_none() && s.session(b"none").unwrap().is_none());
    s.set_password(user.id, "new").unwrap();
    assert!(s.session(b"one").unwrap().is_none(), "a new password ends all sessions");
    assert!(Role::Viewer < Role::Operator && Role::Manager < Role::Admin);
}

#[test]
fn backups_are_complete_and_checked() {
    let (dir, s) = store();
    s.save_file(&file("a.mp3", "A", "a")).unwrap();
    let copy = dir.path().join("copy.db");
    s.backup(&copy).unwrap();
    Store::check(&copy).unwrap();
    assert_eq!(Store::open(&copy).unwrap().library_stats().unwrap().tracks, 1);
    let bad = dir.path().join("bad.db");
    std::fs::write(&bad, b"not a database at all, just text").unwrap();
    assert!(Store::check(&bad).is_err());
    s.set_setting("x", &vec![1, 2]).unwrap();
    assert_eq!(s.setting::<Vec<i32>>("x").unwrap(), Some(vec![1, 2]));
    assert_eq!(s.setting::<Vec<i32>>("y").unwrap(), None);
}

#[test]
fn large_libraries_stay_fast() {
    let (_dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "All", &PlaylistSettings::default()).unwrap().id;
    s.set_playlist_folders(p, &["".into()]).unwrap();
    for i in 0..10_000 {
        let f = file(
            &format!("f{}/{i}.mp3", i % 200),
            &format!("Artist {}", i % 700),
            &format!("Song {i}"),
        );
        s.save_file(&f).unwrap();
    }
    let time = std::time::Instant::now();
    assert_eq!(s.candidates(p).unwrap().len(), 10_000);
    assert_eq!(s.playlist(p).unwrap().tracks, 10_000);
    assert_eq!(search(&s, "song 99").len(), 100);
    assert!(time.elapsed().as_millis() < 1500, "{:?}", time.elapsed());
}

#[test]
fn folders_and_playlists_of_stations() {
    let (_dir, s) = store();
    let a = s.create_station("a", "A").unwrap().id;
    let b = s.create_station("b", "B").unwrap().id;
    let own = s.save_file(&file("Own/x.mp3", "X", "x")).unwrap();
    let deep = s.save_file(&file("Own/Deep/y.mp3", "Y", "y")).unwrap();
    let common = s.save_file(&file("Owner/z.mp3", "Z", "z")).unwrap();
    for (i, id) in [own, deep, common].into_iter().enumerate() {
        s.save_analysis(id, &analysis(i as u8)).unwrap();
    }
    s.set_folder_stations("Own", Some(&[a])).unwrap();
    let make = |station: i64| {
        let p = s.create_playlist(station, "All", &PlaylistSettings::default()).unwrap().id;
        s.set_playlist_folders(p, &[String::new()]).unwrap();
        p
    };
    let (pa, pb) = (make(a), make(b));
    let ids = |p: i64| {
        let mut ids: Vec<i64> = s.candidates(p).unwrap().iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(ids(pa), [own, deep, common]);
    assert_eq!(ids(pb), [common]);
    assert_eq!(s.unusable_tracks(&[own, common], &[b], true).unwrap(), [own]);
    assert!(s.unusable_tracks(&[own, common], &[a, b], false).unwrap().is_empty());
    let query = TrackQuery { visible_to: Some(vec![b]), ..Default::default() };
    assert_eq!(s.tracks(&query).unwrap().1, 1);
    assert_eq!(s.tracks(&TrackQuery { station: Some(a), ..Default::default() }).unwrap().1, 3);

    let rules = s.folder_rules().unwrap();
    assert!(rules.allow("", &[b]) && rules.allow("Owner", &[b]) && rules.allow("own/deep", &[a]));
    assert!(!rules.allow("own/deep", &[b]) && !rules.allow_all("", &[b]));

    // A shared playlist hands over tracks that the other station could not use by itself.
    let linked = s.create_playlist(b, "Shared", &PlaylistSettings::default()).unwrap().id;
    s.link_playlist(linked, pa).unwrap();
    assert_eq!(ids(linked), [own, deep, common]);
    assert!(s.is_requestable(b, own).unwrap());
    assert_eq!(s.requestable(b, "", 10, 0).unwrap().1, 3);
    assert!(s.unusable_tracks(&[own], &[b], true).unwrap().is_empty());
    assert_eq!(s.unusable_tracks(&[own], &[b], false).unwrap(), [own]);
    let link = |id: i64| s.playlist(id).unwrap();
    assert_eq!(link(linked).source.unwrap().playlist, pa);
    assert_eq!(link(linked).folders, [""]);
    assert_eq!(link(pa).shared_with[0].station, b);
    let again = s.create_playlist(b, "Again", &PlaylistSettings::default()).unwrap().id;
    s.link_playlist(again, linked).unwrap();
    assert_eq!(link(again).source.unwrap().playlist, pa, "links do not form chains");

    // The limit follows the folder.
    s.move_folder("Own", "Shelf/Mine").unwrap();
    assert_eq!(s.folder_rules().unwrap().0["Shelf/Mine"], [a]);
    assert_eq!(ids(pb), [common]);

    // Without the other playlist, a copy of what the station may use remains.
    s.unlink_playlist(again).unwrap();
    s.delete_station(a).unwrap();
    assert!(link(linked).source.is_none());
    assert_eq!((ids(linked), ids(again)), (vec![common], vec![common]));
    assert!(s.folder_rules().unwrap().0["Shelf/Mine"].is_empty(), "still not shared");
    s.forget_folder("Shelf").unwrap();
    assert_eq!(s.folder_rules().unwrap().0.len(), 1, "tracks remain inside");
    for id in [own, deep] {
        s.forget_track(id).unwrap();
    }
    s.forget_folder("Shelf").unwrap();
    assert!(s.folder_rules().unwrap().0.is_empty());
}
