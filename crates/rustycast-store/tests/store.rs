use rustycast_media::{Anchor, Energy, Grid, MusicalKey, RHYTHM_VERSION, Rhythm};
use rustycast_scheduler::{Mix, Relaxed, Source};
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
        rhythm: Rhythm::default(),
        tag_bpm: None,
        tag_key: None,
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
    // Looked at under a name that they no longer have.
    s.mark_failed(d, "old.mp3", "broken").unwrap();
    s.mark_missing(&[(a, "jazz/old.mp3")]).unwrap();
    assert_eq!(ids(&s), [a, d, b]);
    s.mark_failed(d, "d.mp3", "broken").unwrap();
    s.mark_missing(&[(a, "jazz/a.mp3")]).unwrap();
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
    s.save_analysis(b, "Jazz & Blues/cool/b.mp3", &analysis(1)).unwrap();
    assert_eq!(s.requestable(st.id, "b", 50, 0).unwrap().1, 1);
    assert!(s.is_requestable(st.id, b).unwrap() && !s.is_requestable(st.id, c).unwrap());
}

#[test]
fn manual_cues_survive_a_new_analysis() {
    let (_dir, s) = store();
    let id = s.save_file(&file("a.mp3", "A", "a")).unwrap();
    assert_eq!(s.next_unanalyzed(&[]).unwrap().unwrap().0, id);
    assert!(s.next_unanalyzed(&[id]).unwrap().is_none());
    s.save_analysis(id, "a.mp3", &analysis(1)).unwrap();
    let manual = CuePoints { cue_in: Some(3.0), ..Default::default() };
    s.set_cue(id, &manual, -2.0).unwrap();
    s.save_analysis(id, "a.mp3", &analysis(1)).unwrap();
    let t = s.track(id).unwrap();
    assert_eq!(t.cue(), CuePoints { cue_in: Some(3.0), cue_out: Some(198.0), mix_at: Some(190.0) });
    assert_eq!((t.gain_db, s.waveform(id).unwrap()), (-2.0, vec![1, 2, 3]));
    assert_eq!(s.fingerprint(id).unwrap(), [7, u32::MAX]);
    s.each_fingerprint(|i, print| assert_eq!((i, print.len()), (id, 2))).unwrap();
}

#[test]
fn duplicates_are_grouped_and_can_be_dismissed() {
    let (_dir, s) = store();
    let paths = ["a.mp3", "b.flac", "c.mp3", "d.mp3"];
    let ids: Vec<i64> = paths.iter().map(|p| s.save_file(&file(p, "A", p)).unwrap()).collect();
    for (i, id) in ids.iter().enumerate() {
        s.save_analysis(*id, paths[i], &analysis(if i == 2 { 0 } else { i as u8 })).unwrap();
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

    // The background job for tempo and key keeps them dismissed, also when the same files are
    // found to be alike again.
    for (id, path) in ids.iter().zip(paths) {
        s.save_rhythm(*id, path, Some(120.0), None, &Rhythm::default()).unwrap();
    }
    s.save_duplicates(ids[1], &[(ids[0], 0.9)]).unwrap();
    s.save_duplicates(ids[2], &[]).unwrap();
    assert!(s.duplicates().unwrap().is_empty());
}

#[test]
fn listeners_keep_their_recent_requests_after_an_upgrade() {
    let (dir, s) = store();
    let station = s.create_station("bar", "Bar").unwrap().id;
    let track = s.save_file(&file("a.mp3", "A", "A")).unwrap();
    let token = "0123456789abcdef0123456789abcdef01234567";
    let request = s.add_request(station, track, token, "10.0.0.1", false).unwrap();
    drop(s);
    let path = dir.path().join("test.db");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(
        "DROP TABLE deep_queue; DROP TABLE track_structure; DROP TABLE wish_guest; DROP TABLE wish; DROP TABLE rating;
         ALTER TABLE download DROP COLUMN rank; ALTER TABLE download_batch DROP COLUMN rank;
         ALTER TABLE track DROP COLUMN comment;
         PRAGMA user_version = 12;",
    )
    .unwrap();
    drop(old);

    let s = Store::open(path).unwrap();
    let device = guest_device(token);
    assert_eq!(s.request_counts(station, &device, "10.0.0.1").unwrap(), (1, 1, 1));
    assert_eq!(s.device_requests(station, &device).unwrap()[0].id, request.id);
    assert!(s.device_requests(station, token).unwrap().is_empty());
}

#[test]
fn queue_requests_and_history_belong_together() {
    let (_dir, s) = store();
    let st = s.create_station("bar", "Bar").unwrap().id;
    let t: Vec<i64> = (0..3)
        .map(|i| s.save_file(&file(&format!("{i}.mp3"), "Karol G & Shakira", "T")).unwrap())
        .collect();
    let artists = ["karol g", "shakira"];
    let p = s.create_playlist(st, "Pop", &PlaylistSettings::default()).unwrap();
    s.add_playlist_tracks(p.id, &t).unwrap();
    assert_eq!(&*s.candidates(p.id).unwrap()[0].artists, artists);
    assert_eq!(&*s.facts(t[0]).unwrap().artists, artists);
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
    let recent = s.recent_plays(st, 0).unwrap();
    assert_eq!(recent.len(), 3);
    assert!(recent.iter().all(|p| *p.artists == artists));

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
        let path = s.track(id).unwrap().path;
        s.save_analysis(id, &path, &analysis(i as u8)).unwrap();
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

mod downloads {
    use super::*;
    use rustycast_downloads::convert::Format;
    use rustycast_downloads::failure::{Failure, FailureKind};
    use rustycast_downloads::link;
    use rustycast_downloads::song::Song;

    fn song(source: link::Source, id: &str, artist: &str, title: &str) -> Song {
        Song {
            source,
            id: id.into(),
            url: format!("https://example.com/{id}"),
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            genre: String::new(),
            year: None,
            duration: Some(180.0),
            artwork: None,
            exact: false,
            parts: 0,
        }
    }

    fn add(s: &Store, folder: &str, songs: &[Song]) -> i64 {
        let options = DownloadOptions {
            format: Format::Mp3,
            quality: 256,
            folder: folder.into(),
            ..Default::default()
        };
        let new = NewBatch {
            title: "List",
            link: "https://example.com",
            source: link::Source::Youtube,
            options: &options,
            folder,
            created_by: "Ana",
            watch: None,
        };
        let new_song = |s: &Song| NewSong { song: s.clone(), again: false, names: None };
        let songs: Vec<_> = songs.iter().map(new_song).collect();
        s.add_downloads(&new, &songs).unwrap()
    }

    fn next(s: &Store, held: &[link::Source]) -> Option<Download> {
        match s.next_download(held).unwrap() {
            Next::Download(d) => Some(*d),
            _ => None,
        }
    }

    fn ids(s: &Store, view: DownloadView, limit: Option<&[i64]>) -> Vec<i64> {
        s.downloads(view, limit, &[], (100, 0)).unwrap().downloads.iter().map(|d| d.id).collect()
    }

    #[test]
    fn downloads_of_version_5_survive() {
        let (dir, s) = store();
        add(&s, "", &[song(link::Source::Youtube, "a", "Band", "Song")]);
        drop(s);
        let path = dir.path().join("test.db");
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(
            "DROP TABLE deep_queue; DROP TABLE track_structure; DROP TABLE wish_guest; DROP TABLE wish; DROP TABLE rating;
             ALTER TABLE download DROP COLUMN rank; ALTER TABLE download_batch DROP COLUMN rank;
             DROP TABLE playlist_excluded; DROP TABLE track_mood; DROP TABLE mood;
             ALTER TABLE download DROP COLUMN names; DROP TABLE track_rhythm; DROP TABLE split;
             ALTER TABLE playlist DROP COLUMN rules;",
        )
        .unwrap();
        for column in [
            "bpm",
            "music_key",
            "tag_bpm",
            "tag_key",
            "auto_bpm",
            "auto_key",
            "bpm_confidence",
            "key_confidence",
            "rhythm",
            "energy",
            "auto_energy",
            "auto_energy_start",
            "auto_energy_end",
            "comment",
        ] {
            old.execute(&format!("ALTER TABLE track DROP COLUMN {column}"), []).unwrap();
        }
        old.pragma_update(None, "user_version", 5).unwrap();
        drop(old);
        let s = Store::open(path).unwrap();
        let d = next(&s, &[]).unwrap();
        assert_eq!((&d.song.title[..], d.position, d.names), ("Song", 0, None));
    }

    #[test]
    fn names_written_by_hand_survive_a_restart() {
        let (dir, s) = store();
        let names = GivenNames { title: "Mine".into(), artist: String::new() };
        let new = NewSong {
            song: song(link::Source::Youtube, "a", "Band", "Song"),
            again: false,
            names: Some(names.clone()),
        };
        let options = DownloadOptions::default();
        let batch = NewBatch {
            title: "List",
            link: "https://example.com",
            source: link::Source::Youtube,
            options: &options,
            folder: "",
            created_by: "Ana",
            watch: None,
        };
        s.add_downloads(&batch, &[new]).unwrap();
        drop(s);
        let s = Store::open(dir.path().join("test.db")).unwrap();
        let d = next(&s, &[]).unwrap();
        assert_eq!((&d.song.title[..], d.names), ("Song", Some(names)));
    }

    #[test]
    fn options_from_before_have_the_usual_names() {
        let old = r#"{"format":"mp3","quality":128,"folder":"","subfolder":false,"playlist":null}"#;
        let options: DownloadOptions = serde_json::from_str(old).unwrap();
        assert_eq!(options.name, "{artist} - {title}");
        assert_eq!(DownloadOptions::default().name, options.name);
    }

    #[test]
    fn the_queue_goes_in_order_and_survives_a_restart() {
        use link::Source::*;
        let (_dir, s) = store();
        let first = add(&s, "", &[song(Youtube, "a", "A", "1"), song(Soundcloud, "b", "B", "2")]);
        let second = add(&s, "", &[song(Youtube, "c", "C", "3")]);
        let a = next(&s, &[]).unwrap();
        assert_eq!((a.batch, a.state, &a.song.id[..]), (first, DownloadState::Matching, "a"));
        // One source waits, the other does not.
        let b = next(&s, &[Youtube]).unwrap();
        assert_eq!(b.song.id, "b");
        assert!(matches!(s.next_download(&[Youtube]).unwrap(), Next::Wait(None)));
        s.set_download_state(b.id, DownloadState::Downloading).unwrap();
        assert_eq!(ids(&s, DownloadView::Queue, None).len(), 3);
        s.restart_downloads().unwrap();
        assert_eq!(next(&s, &[]).unwrap().id, a.id);

        // Later, and then again and again until it is given up.
        let why = Failure::new(FailureKind::Network, "no answer");
        let later = now() + 60;
        s.requeue_download(a.id, Some(&why), true, Some(later)).unwrap();
        assert_eq!(next(&s, &[]).unwrap().id, b.id);
        let c = next(&s, &[]).unwrap();
        assert_eq!(c.batch, second);
        assert!(matches!(s.next_download(&[]).unwrap(), Next::Wait(Some(at)) if at == later));
        let waits = s.download(a.id).unwrap();
        assert_eq!((waits.attempts, waits.error), (1, Some(FailureKind::Network)));
        s.fail_download(a.id, &why).unwrap();
        assert!(matches!(s.next_download(&[]).unwrap(), Next::Nothing));

        s.save_file(&file("c.mp3", "C", "3")).unwrap();
        s.finish_download(c.id, 1, false).unwrap();
        assert_eq!(s.cancel_downloads(Which::Batch(first), None).unwrap(), [b.id]);
        s.fail_download(b.id, &Failure::new(FailureKind::Cancelled, "cancelled")).unwrap();
        let page = s.downloads(DownloadView::History, None, &[], (2, 0)).unwrap();
        assert_eq!((page.downloads.len(), page.total, page.queued), (2, 3, 0));
        let batch = s.download_batch(first).unwrap();
        assert_eq!((batch.total, batch.finished, batch.failed), (2, 2, 1));
        assert_eq!(batch.options.quality, 256);

        assert_eq!(s.retry_downloads(Which::Batch(first)).unwrap(), 1, "only what failed");
        assert_eq!(s.retry_downloads(Which::One(b.id)).unwrap(), 1);
        assert_eq!(s.retry_downloads(Which::One(c.id)).unwrap(), 0, "it went well");
        let again = s.download(a.id).unwrap();
        assert_eq!((again.attempts, again.error, again.finished_at), (0, None, None));
        assert_eq!(s.cancel_downloads(Which::All, None).unwrap(), Vec::<i64>::new());
        assert_eq!(ids(&s, DownloadView::Queue, None), Vec::<i64>::new());
    }

    #[test]
    fn a_choice_puts_a_song_back_into_the_queue() {
        let (_dir, s) = store();
        let wanted = song(link::Source::Other, "x", "A", "1");
        add(&s, "", std::slice::from_ref(&wanted));
        let d = next(&s, &[]).unwrap();
        let candidates = [song(link::Source::Youtube, "live", "A", "1 (Live)")];
        let why = Failure::new(FailureKind::NoMatch, "nothing certain");
        s.ask_download(d.id, &candidates, &why).unwrap();
        let page = s.downloads(DownloadView::Choice, None, &[], (10, 0)).unwrap();
        assert_eq!((page.choices, &page.downloads[0].candidates[..]), (1, &candidates[..]));
        s.choose_download(d.id, &candidates[0]).unwrap();
        assert!(s.choose_download(d.id, &candidates[0]).is_err(), "it is in the queue");
        let d = next(&s, &[]).unwrap();
        assert_eq!((d.song, d.choice.as_ref()), (wanted, Some(&candidates[0])));
    }

    #[test]
    fn the_queue_can_be_reordered() {
        let (_dir, s) = store();
        let of = |name: &str| {
            let songs = ["1", "2", "3"].map(|n| {
                song(link::Source::Youtube, &format!("{name}{n}"), "Band", &format!("{name}{n}"))
            });
            add(&s, "", &songs)
        };
        let (a, b, c) = (of("a"), of("b"), of("c"));
        let page = |collapsed: &[i64]| {
            let page = s.downloads(DownloadView::Queue, None, collapsed, (100, 0)).unwrap();
            let names: Vec<_> = page.downloads.iter().map(|d| d.song.title.clone()).collect();
            let batches: Vec<_> = page.batches.iter().map(|b| b.id).collect();
            assert_eq!((page.total as usize, page.queued), (names.len(), 9));
            (names.join(" "), batches)
        };
        s.move_batch(c, Place::First, None).unwrap();
        s.move_batch(a, Place::After(b), None).unwrap();
        assert_eq!(page(&[]), ("c1 c2 c3 b1 b2 b3 a1 a2 a3".into(), vec![c, b, a]));
        let songs = ids(&s, DownloadView::Queue, None);
        s.move_download(songs[2], Place::First).unwrap();
        s.move_download(songs[0], Place::Last).unwrap();
        s.move_download(songs[5], Place::Before(songs[4])).unwrap();
        // Those of a collapsed batch take no room.
        assert_eq!(page(&[a]), ("c3 c2 c1 b1 b3 b2".into(), vec![c, b, a]));
        assert_eq!(page(&[c, b, a]), (String::new(), vec![c, b, a]));
        // Not next to those of another batch.
        assert!(s.move_download(songs[0], Place::Before(songs[4])).is_err());

        // The number for the name of the file stays.
        let first = next(&s, &[]).unwrap();
        assert_eq!((&first.song.title[..], first.position), ("c3", 2));
        assert!(s.move_download(first.id, Place::Last).is_err(), "it has begun");
        // New ones wait behind all others.
        let d = add(&s, "", &[song(link::Source::Youtube, "d1", "Band", "d1")]);
        s.move_batch(d, Place::Before(b), None).unwrap();
        assert_eq!(next(&s, &[]).unwrap().song.title, "c2");
        assert_eq!(next(&s, &[]).unwrap().song.title, "c1");
        assert_eq!(next(&s, &[]).unwrap().song.title, "d1");
        assert_eq!(next(&s, &[]).unwrap().song.title, "b1");
        s.set_download_state(first.id, DownloadState::Splitting).unwrap();
        let folded = s.downloads(DownloadView::Queue, None, &[c], (100, 0)).unwrap();
        assert!(!folded.downloads.iter().any(|d| d.batch == c));
        assert_eq!(folded.batches.iter().find(|b| b.id == c).unwrap().splitting, 1);
        assert_eq!(s.download_batch(c).unwrap().splitting, 1);
    }

    #[test]
    fn folders_decide_who_sees_downloads() {
        let (_dir, s) = store();
        let station = |slug: &str| s.create_station(slug, slug).unwrap().id;
        let (one, two) = (station("one"), station("two"));
        s.set_folder_stations("Rock", Some(&[one])).unwrap();
        for folder in ["Rock/New", "Pop"] {
            add(&s, folder, &[song(link::Source::Youtube, folder, "A", "1")]);
        }
        let seen = |limit: Option<&[i64]>| ids(&s, DownloadView::Queue, limit).len();
        assert_eq!((seen(None), seen(Some(&[one])), seen(Some(&[two]))), (2, 2, 1));
        assert_eq!(s.downloads(DownloadView::Queue, Some(&[two]), &[], (0, 0)).unwrap().queued, 1);
        // They follow their folder.
        s.move_folder("Rock", "Metal").unwrap();
        assert_eq!(s.download_batch(1).unwrap().folder, "Metal/New");
        assert_eq!(seen(Some(&[two])), 1);
        // A download that waits makes its folder again, which must not be open to all then.
        s.forget_folder("Metal").unwrap();
        assert_eq!(seen(Some(&[two])), 1);
        s.cancel_downloads(Which::All, None).unwrap();
        s.forget_folder("Metal").unwrap();
        assert_eq!(s.folder_rules().unwrap().0.len(), 1, "somebody can try them again");
        s.prune(-1).unwrap();
        s.forget_folder("Metal").unwrap();
        assert!(s.folder_rules().unwrap().0.is_empty());
    }

    #[test]
    fn songs_in_the_library_are_found() {
        use link::Source::*;
        let (_dir, s) = store();
        let station = s.create_station("one", "One").unwrap().id;
        let id = s.save_file(&file("Secret/x.mp3", "Daft Punk", "Get Lucky")).unwrap();
        s.save_analysis(id, "Secret/x.mp3", &analysis(1)).unwrap();
        let duration = s.track(id).unwrap().duration.unwrap();
        s.add_track_source(id, Youtube, "abc").unwrap();
        s.add_track_source(id, Youtube, "abc").unwrap();
        let mut same = song(Soundcloud, "1", "Pharrell, daft punk", "Get Lucky (Remastered)");
        same.duration = Some(duration + 4.0);
        let mut longer = same.clone();
        longer.duration = Some(duration + 6.0);
        let mut live = same.clone();
        live.title = "Get Lucky (Live)".into();
        let other = song(Soundcloud, "abc", "", "?");
        let songs = [song(Youtube, "abc", "", "?"), other, same, longer, live];
        assert_eq!(s.known_songs(&songs, None).unwrap(), [Some(id), None, Some(id), None, None]);
        s.set_folder_stations("Secret", Some(&[])).unwrap();
        assert_eq!(s.known_songs(&songs, Some(&[station])).unwrap(), [None; 5]);
        s.trash_track(id, ".trash/1/x.mp3").unwrap();
        assert_eq!(s.known_songs(&songs, None).unwrap(), [None; 5]);
        s.forget_track(id).unwrap();
        s.save_file(&file("y.mp3", "Other", "Song")).unwrap();
        assert_eq!(s.known_songs(&songs, None).unwrap(), [None; 5]);
    }

    #[test]
    fn only_old_history_is_deleted() {
        let (_dir, s) = store();
        add(&s, "", &[song(link::Source::Youtube, "a", "A", "1")]);
        let batch = add(&s, "", &[song(link::Source::Youtube, "b", "A", "1")]);
        s.cancel_downloads(Which::Batch(batch), None).unwrap();
        s.prune(1).unwrap();
        assert!(s.download_batch(batch).is_ok());
        s.prune(-1).unwrap();
        assert!(s.download_batch(batch).is_err());
        assert_eq!(ids(&s, DownloadView::Queue, None).len(), 1, "what waits stays");
    }

    #[test]
    fn each_account_has_its_own_options() {
        let (_dir, s) = store();
        s.create_user("Bob", "hash", Role::Admin, &None).unwrap();
        let user = s.create_user("Ana", "hash", Role::Manager, &None).unwrap().id;
        assert_eq!(s.download_preference(user).unwrap(), None);
        let options = DownloadOptions { folder: "New".into(), ..Default::default() };
        s.set_download_preference(user, &options).unwrap();
        s.set_download_preference(user, &options).unwrap();
        assert_eq!(s.download_preference(user).unwrap(), Some(options));
        s.delete_user(user).unwrap();
        assert_eq!(s.download_preference(user).unwrap(), None);
    }

    #[test]
    fn new_songs_of_a_watched_playlist_are_queued_once() {
        use link::Source::Deezer;
        let (_dir, s) = store();
        let boss = s.create_user("Bob", "hash", Role::Admin, &None).unwrap().id;
        let options = DownloadOptions { folder: "Top/New".into(), ..Default::default() };
        let new = NewWatch {
            title: "Hits",
            link: "https://www.deezer.com/playlist/1",
            source: Deezer,
            options: &options,
            every: 24,
            owner: boss,
            incomplete: false,
        };
        let songs = ["1", "2", "3"].map(|id| song(Deezer, id, "A", id));
        let quiet = s.create_watch(&new, &songs[..2], false).unwrap();
        assert!(ids(&s, DownloadView::Queue, None).is_empty());
        let busy = s.create_watch(&new, &songs[..2], true).unwrap();
        assert_eq!(ids(&s, DownloadView::Queue, None).len(), 2);
        assert!(s.next_watch().unwrap().is_none(), "both were just read");

        let twice = [songs[2].clone(), songs[0].clone(), songs[2].clone()];
        let read = |id, songs: &[Song], cut| s.watch_read(&s.watch(id).unwrap(), songs, cut);
        assert_eq!(read(quiet, &twice, true).unwrap(), Some(1));
        assert_eq!(read(quiet, &songs, true).unwrap(), Some(0));
        let page = s.downloads(DownloadView::Queue, None, &[], (10, 0)).unwrap();
        let batch = page.batches.last().unwrap();
        assert_eq!((batch.watch, &batch.folder[..], batch.total), (Some(quiet), "Top/New", 1));
        assert_eq!((&batch.created_by[..], &batch.title[..]), ("Bob", "Hits"));
        let w = s.watch(quiet).unwrap();
        assert_eq!((w.songs, w.incomplete, w.owner.as_deref()), (3, true, Some("Bob")));

        // The one that waits longest is next, and paused ones are not.
        s.postpone_watch(quiet, now() - 5).unwrap();
        s.postpone_watch(busy, now() - 9).unwrap();
        assert_eq!(s.next_watch().unwrap().unwrap().id, busy);
        s.pause_watch(busy, Some(WatchPause::Person)).unwrap();
        assert_eq!(s.next_watch().unwrap().unwrap().id, quiet);
        let lost = Failure::new(FailureKind::Network, "no answer");
        s.watch_failed(quiet, &lost, now() + 60).unwrap();
        assert!(s.next_watch().unwrap().is_none());
        assert_eq!(s.watch(quiet).unwrap().error, Some(FailureKind::Network));
        s.pause_watch(busy, None).unwrap();
        assert_eq!(s.next_watch().unwrap().unwrap().id, busy);

        // Whoever pauses or changes it does not get what was read before.
        let before = s.watch(busy).unwrap();
        let new_one = [song(Deezer, "4", "A", "4")];
        s.pause_watch(busy, Some(WatchPause::Person)).unwrap();
        assert_eq!(s.watch_read(&before, &new_one, false).unwrap(), None);
        s.pause_watch(busy, None).unwrap();
        s.update_watch(busy, &DownloadOptions { quality: 128, ..options.clone() }, 24).unwrap();
        assert_eq!(s.watch_read(&before, &new_one, false).unwrap(), None);
        assert_eq!(s.watch(busy).unwrap().songs, 2);

        // What never arrived is new again, and folders keep their limits.
        s.set_folder_stations("Top", Some(&[])).unwrap();
        assert!(s.watches(Some(&[1])).unwrap().is_empty());
        s.move_folder("Top", "Up").unwrap();
        assert_eq!(s.watch(quiet).unwrap().options.folder, "Up/New");
        s.cancel_downloads(Which::All, None).unwrap();
        assert_eq!((s.watch(quiet).unwrap().songs, s.watch(busy).unwrap().songs), (2, 0));
        s.forget_folder("Up").unwrap();
        assert_eq!(s.folder_rules().unwrap().0.len(), 1);

        s.create_user("Ann", "hash", Role::Admin, &None).unwrap();
        s.delete_user(boss).unwrap();
        assert_eq!(s.watch(quiet).unwrap().owner_id, None);
        s.delete_watch(quiet).unwrap();
        s.delete_watch(busy).unwrap();
        assert!(s.watch(quiet).is_err() && s.download_batch(batch.id).unwrap().watch.is_none());
        s.prune(-1).unwrap();
        s.forget_folder("Up").unwrap();
        assert!(s.folder_rules().unwrap().0.is_empty());
    }

    #[test]
    fn old_songs_that_come_into_view_are_not_new() {
        use link::Source::Spotify;
        let (_dir, s) = store();
        let owner = s.create_user("Bob", "hash", Role::Admin, &None).unwrap().id;
        let options = DownloadOptions::default();
        let new = NewWatch {
            title: "Long",
            link: "",
            source: Spotify,
            options: &options,
            every: 24,
            owner,
            incomplete: true,
        };
        let songs = |ids: &str| -> Vec<Song> {
            ids.chars().map(|c| song(Spotify, &c.to_string(), "A", &c.to_string())).collect()
        };
        let read = |id, ids: &str, cut| {
            s.watch_read(&s.watch(id).unwrap(), &songs(ids), cut).unwrap().unwrap()
        };
        let quiet = s.create_watch(&new, &songs("abc"), false).unwrap();
        assert_eq!(read(quiet, "acd", true), 0, "d was there, behind the others");
        assert_eq!(read(quiet, "xacd", true), 1);
        assert_eq!(read(quiet, "xacdefg", false), 0, "now all of them can be read");
        assert_eq!(read(quiet, "xacdefgy", false), 1);
        let weekly = s.create_watch(&new, &songs("abc"), false).unwrap();
        assert_eq!(read(weekly, "def", true), 3, "all of it was replaced");
        // Whoever wants all of them wants these too.
        let all = s.create_watch(&new, &songs("abc"), true).unwrap();
        assert_eq!(read(all, "acd", true), 1);
    }
}

fn key(text: &str) -> Option<MusicalKey> {
    Some(MusicalKey::parse(text).unwrap())
}

fn rhythm(bpm: f64, code: &str) -> Rhythm {
    Rhythm {
        bpm: Some(bpm),
        bpm_confidence: 1.0,
        key: key(code),
        key_confidence: 0.01,
        grid: Grid::new(vec![Anchor { time: 0.5, bpm: bpm as f32 }]),
        structure: Default::default(),
        bar_confidence: 0.9,
        energy: None,
    }
}

#[test]
fn corrections_win_over_tags_and_tags_over_the_analysis() {
    let (_dir, s) = store();
    let mut f = file("a.mp3", "A", "a");
    let id = s.save_file(&f).unwrap();
    let values = || {
        let t = s.track(id).unwrap();
        (t.tempo.value, t.tempo.source, t.key.value, t.key.source)
    };
    assert_eq!(values(), (None, None, None, None));
    let result = AnalysisResult { rhythm: rhythm(123.97, "8A"), ..analysis(1) };
    s.save_analysis(id, &f.path, &result).unwrap();
    let found = Some(ValueSource::Analysis);
    assert_eq!(values(), (Some(123.97), found, key("8A"), found));
    let t = s.track(id).unwrap();
    assert_eq!((t.tempo.doubtful, t.key.doubtful), (false, true));

    // Tags that change without the audio
    (f.bpm, f.key) = (Some(124.0), key("9A"));
    s.save_tags(id, &f, &[1]).unwrap();
    let tag = Some(ValueSource::Tag);
    assert_eq!(values(), (Some(124.0), tag, key("9A"), tag));
    assert!(!s.track(id).unwrap().key.doubtful, "only what was detected can be doubtful");

    // Each value on its own
    s.set_rhythm(id, Some(62.0), None, None).unwrap();
    let manual = Some(ValueSource::Manual);
    assert_eq!(values(), (Some(62.0), manual, key("9A"), tag));

    // A new analysis, a changed file and a move keep the correction.
    let again = AnalysisResult { tag_bpm: f.bpm, tag_key: f.key, ..result.clone() };
    s.save_analysis(id, &f.path, &again).unwrap();
    f.bpm = None;
    s.save_file(&f).unwrap();
    s.move_track(id, "b.mp3").unwrap();
    assert_eq!(values().0, Some(62.0));
    s.set_rhythm(id, None, None, None).unwrap();
    assert_eq!(values(), (Some(123.97), found, key("9A"), tag));
}

#[test]
fn songs_from_before_get_their_tempo_later() {
    let (_dir, s) = store();
    let old = s.save_file(&file("old.mp3", "A", "old")).unwrap();
    s.save_analysis(old, "old.mp3", &analysis(1)).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None);
    s.save_file(&file("old.mp3", "A", "old")).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None, "the whole analysis comes first");
    s.save_analysis(old, "old.mp3", &analysis(1)).unwrap();

    // As version 5 left it.
    let path = s.path().to_owned();
    drop(s);
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute("UPDATE track SET rhythm = 0", []).unwrap();
    drop(c);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.library_stats().unwrap().rhythm_pending, 1);
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), Some((old, "old.mp3".into())));
    assert_eq!(s.next_without_rhythm(&[old]).unwrap(), None);
    // Without a result it is not tried again.
    assert!(matches!(
        s.save_rhythm(old, "new.mp3", Some(90.0), None, &Rhythm::default()),
        Err(StoreError::NotFound)
    ));
    assert_eq!(s.library_stats().unwrap().rhythm_pending, 1, "found in another file");
    s.save_rhythm(old, "old.mp3", Some(100.0), None, &Rhythm::default()).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None);
    assert_eq!(s.library_stats().unwrap().rhythm_pending, 0);
    let t = s.track(old).unwrap();
    assert_eq!((t.tempo.value, t.analysis), (Some(100.0), AnalysisState::Done));
    assert!(matches!(
        s.save_rhythm(999, "old.mp3", None, None, &Rhythm::default()),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn an_analysis_also_keeps_what_the_file_says() {
    let (_dir, s) = store();
    let id = s.save_file(&file("old.mp3", "A", "old")).unwrap();
    s.save_analysis(id, "old.mp3", &analysis(1)).unwrap();

    // As version 5 left it, and somebody asks for a new analysis before its tempo was looked for.
    let path = s.path().to_owned();
    drop(s);
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute("UPDATE track SET rhythm = 0", []).unwrap();
    drop(c);
    let s = Store::open(&path).unwrap();
    s.reanalyze(&[id]).unwrap();
    let result = AnalysisResult { tag_bpm: Some(124.0), tag_key: key("9A"), ..analysis(1) };
    s.save_analysis(id, "old.mp3", &result).unwrap();

    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None);
    let t = s.track(id).unwrap();
    let tag = Some(ValueSource::Tag);
    assert_eq!((t.tempo.value, t.tempo.source), (Some(124.0), tag));
    assert_eq!((t.key.value, t.key.source), (key("9A"), tag));
}

#[test]
fn a_database_of_version_5_keeps_its_songs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        include_str!("../src/schema.sql"),
        include_str!("../src/v2.sql"),
        include_str!("../src/v3.sql"),
        include_str!("../src/v4.sql"),
        include_str!("../src/v5.sql"),
    ] {
        c.execute_batch(sql).unwrap();
    }
    c.execute_batch(
        "INSERT INTO track (path, folder, size, mtime, title, added_at, analysis, cue_in)
         VALUES ('a.mp3', '', 1, 1, 'a', 1, 'done', 3.0);
         PRAGMA user_version = 5;",
    )
    .unwrap();
    drop(c);
    let s = Store::open(&path).unwrap();
    let (id, _) = s.next_without_rhythm(&[]).unwrap().unwrap();
    let t = s.track(id).unwrap();
    assert_eq!((t.manual.cue_in, t.tempo.value, t.key.value), (Some(3.0), None, None));
    assert_eq!((RHYTHM_VERSION, t.energy), (4, TrackEnergy::default()));
}

#[test]
fn the_beat_grid_is_kept_as_pairs_of_little_endian_numbers() {
    let (_dir, s) = store();
    let id = s.save_file(&file("a.mp3", "A", "a")).unwrap();
    let anchors = vec![Anchor { time: 0.5, bpm: 120.0 }, Anchor { time: 64.25, bpm: 127.5 }];
    let found = Rhythm { grid: Grid::new(anchors), bar_confidence: 0.75, ..Default::default() };
    s.save_analysis(id, "a.mp3", &AnalysisResult { rhythm: found, ..analysis(1) }).unwrap();

    let c = rusqlite::Connection::open(s.path()).unwrap();
    let (grid, bar): (Vec<u8>, f32) = c
        .query_row("SELECT grid, bar_confidence FROM track_rhythm WHERE track = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    let pairs: Vec<u8> =
        [0.5f32, 120.0, 64.25, 127.5].into_iter().flat_map(f32::to_le_bytes).collect();
    assert_eq!((grid, bar), (pairs, 0.75));
}

#[test]
fn songs_are_found_by_tempo_and_key() {
    let (_dir, s) = store();
    for (name, bpm, code) in
        [("a", 119.0, "8A"), ("b", 120.0, "9A"), ("c", 126.0, "8B"), ("d", 123.0, "2A")]
    {
        let id = s.save_file(&file(name, "A", name)).unwrap();
        let result = AnalysisResult { rhythm: rhythm(bpm, code), ..analysis(1) };
        s.save_analysis(id, name, &result).unwrap();
    }
    s.save_file(&file("e", "A", "e")).unwrap();
    let titles =
        |q: TrackQuery| s.tracks(&q).unwrap().0.into_iter().map(|t| t.title).collect::<String>();
    let all = TrackQuery::default;
    assert_eq!(titles(TrackQuery { bpm_min: Some(120.0), bpm_max: Some(126.0), ..all() }), "bcd");
    let eight = || TrackQuery { key: Some("8A".into()), ..all() };
    assert_eq!(titles(eight()), "a");
    assert_eq!(titles(TrackQuery { compatible: true, ..eight() }), "abc");
    assert_eq!(titles(TrackQuery { key: Some("nonsense".into()), ..all() }), "");
    let sorted = |sort, descending| titles(TrackQuery { sort, descending, ..all() });
    assert_eq!(sorted(TrackSort::Tempo, false), "abdce", "without a value comes last");
    assert_eq!(sorted(TrackSort::Tempo, true), "cdbae");
    assert_eq!(sorted(TrackSort::Key, false), "dacbe");
}

mod splits {
    use rustycast_downloads::split::Method;

    use super::*;

    fn new(s: &Store, track: Option<i64>, folder: &str, target: &str) -> Split {
        let options = SplitOptions { folder: target.into(), ..Default::default() };
        let recording = Recording { title: "Album".into(), ..Default::default() };
        let id = s.create_split(&NewSplit {
            track,
            download: None,
            recording: &recording,
            method: &Method::Auto,
            options: &options,
            folder,
            review: true,
            created_by: "Boss",
        });
        s.split(id.unwrap()).unwrap()
    }

    #[test]
    fn nobody_overwrites_the_changes_of_somebody_else() {
        let (_dir, s) = store();
        let track = s.save_file(&file("Old/album.mp3", "Band", "Album")).unwrap();
        let mut one = new(&s, Some(track), "Old", "Old/Parts");
        assert_eq!((one.state, one.measured, one.version), (SplitState::Measuring, false, 1));
        let mut other = one.clone();
        one.state = SplitState::Review;
        one.parts = vec![SplitPart {
            start: 0.0,
            end: 60.5,
            title: "Song".into(),
            artist: "Band".into(),
            selected: true,
            known: None,
            track: None,
        }];
        assert!(s.save_split(&mut one, Some(&[1, 2, 3])).unwrap());
        assert_eq!(s.split(one.id).unwrap(), one);
        assert!(one.measured && one.expires_at.is_some_and(|at| at > now() + 29 * 86_400));
        other.message = "lost".into();
        assert!(!s.save_split(&mut other, None).unwrap());
        assert_eq!(s.split(one.id).unwrap(), one);
        // The curve stays until it is over.
        one.message = "kept".into();
        assert!(s.save_split(&mut one, None).unwrap());
        assert_eq!(s.split_levels(one.id).unwrap(), [1, 2, 3]);
        assert_eq!(s.split_of_track(track).unwrap().map(|x| x.id), Some(one.id));

        // Folders move with everything in them.
        s.move_folder("Old", "New").unwrap();
        let moved = s.split(one.id).unwrap();
        assert_eq!((&moved.folder[..], &moved.options.folder[..]), ("New", "New/Parts"));

        one.state = SplitState::Done;
        assert!(s.save_split(&mut one, None).unwrap());
        assert_eq!(s.split(one.id).unwrap().finished_at, one.finished_at);
        assert!(one.finished_at.is_some() && one.expires_at.is_none() && !one.measured);
        assert!(s.split_levels(one.id).unwrap().is_empty());
        assert_eq!(s.split_of_track(track).unwrap(), None);
    }

    #[test]
    fn they_are_done_one_after_the_other() {
        let (_dir, s) = store();
        let (mut a, b) = (new(&s, None, "A", "A"), new(&s, None, "B", "B"));
        assert_eq!(s.next_split().unwrap().unwrap().id, a.id);
        a.state = SplitState::Queued;
        assert!(s.save_split(&mut a, None).unwrap());
        let next = s.next_split().unwrap().unwrap();
        assert_eq!((next.id, next.state, next.version), (a.id, SplitState::Cutting, 3));
        assert_eq!(s.next_split().unwrap().unwrap().id, b.id);
        s.restart_splits().unwrap();
        assert_eq!(s.split(a.id).unwrap().state, SplitState::Queued);
        assert_eq!(s.open_splits().unwrap(), [a.id, b.id]);
        assert!(s.expired_splits().unwrap().is_empty());

        // Only those in folders that somebody may use.
        let own = s.create_station("own", "Own").unwrap().id;
        let other = s.create_station("other", "Other").unwrap().id;
        s.set_folder_stations("A", Some(&[other])).unwrap();
        assert_eq!(s.splits(None, 10).unwrap().len(), 2);
        let seen: Vec<i64> = s.splits(Some(&[own]), 10).unwrap().iter().map(|x| x.id).collect();
        assert_eq!(seen, [b.id]);
        let mut b = b;
        b.state = SplitState::Review;
        assert!(s.save_split(&mut b, None).unwrap());
        assert_eq!(s.waiting_splits(Some(&[own])).unwrap(), 1);
        assert_eq!(s.waiting_splits(Some(&[])).unwrap(), 1);
        // The limit of a folder stays for what will still arrive there.
        s.forget_folder("A").unwrap();
        assert!(!s.folder_rules().unwrap().0.is_empty());
        b.state = SplitState::Discarded;
        assert!(s.save_split(&mut b, None).unwrap());
        assert_eq!(s.splits(None, 0).unwrap().len(), 1);
        s.prune(-1).unwrap();
        assert!(matches!(s.split(b.id), Err(StoreError::NotFound)));
    }

    #[test]
    fn songs_take_the_place_of_their_recording() {
        let (_dir, s) = store();
        let station = s.create_station("own", "Own").unwrap().id;
        let track = |name: &str| s.save_file(&file(&format!("{name}.mp3"), "Band", name)).unwrap();
        let [a, album, b, one, two, three] = ["a", "album", "b", "one", "two", "three"].map(track);
        let list = |name: &str, tracks: &[i64]| {
            let id = s.create_playlist(station, name, &Default::default()).unwrap().id;
            s.add_playlist_tracks(id, tracks).unwrap();
            id
        };
        // One of the songs is somewhere else in the second list already.
        let (first, second) = (list("First", &[a, album, b]), list("Second", &[two, album]));
        let without = list("Third", &[b, a]);
        s.set_playlist_track_weight(first, album, 9).unwrap();
        s.replace_in_playlists(album, &[one, two, three]).unwrap();
        let entries = |playlist| s.playlist_entries(playlist).unwrap();
        let order = |playlist| entries(playlist).iter().map(|e| e.track).collect::<Vec<_>>();
        assert_eq!(order(first), [a, one, two, three, b]);
        assert_eq!(order(second), [one, two, three]);
        assert_eq!(order(without), [b, a]);
        let weights: Vec<_> = entries(first).iter().map(|e| e.weight).collect();
        assert_eq!(weights, [5, 9, 9, 9, 5]);
        // Again, it changes nothing.
        s.replace_in_playlists(album, &[one, two, three]).unwrap();
        assert_eq!(order(first), [a, one, two, three, b]);
    }
}

#[test]
fn the_auto_dj_learns_tempo_and_key() {
    let (_dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "All", &PlaylistSettings::default()).unwrap().id;
    let f = file("a.mp3", "A", "a");
    let id = s.save_file(&f).unwrap();
    s.add_playlist_tracks(p, &[id]).unwrap();
    s.enqueue(st, id, false, "ana").unwrap();
    let request = s.add_request(st, id, "device", "10.0.0.1", false).unwrap();
    s.set_request_status(request.id, RequestStatus::Approved).unwrap();
    let mix = || {
        let all = [
            s.candidates(p).unwrap()[0].mix,
            s.queue(st).unwrap()[0].track.mix,
            s.approved_requests(st).unwrap()[0].track.mix,
            s.facts(id).unwrap().mix,
        ];
        assert!(all.iter().all(|m| *m == all[0]), "{all:?}");
        (all[0].bpm, all[0].key)
    };
    s.save_analysis(id, &f.path, &analysis(1)).unwrap();
    assert_eq!(mix(), (None, None));
    let found = AnalysisResult { rhythm: rhythm(124.0, "8A"), ..analysis(1) };
    s.save_analysis(id, &f.path, &found).unwrap();
    assert_eq!(mix(), (Some(124.0), key("8A").map(MusicalKey::index)));
    s.set_rhythm(id, Some(62.0), key("9B"), None).unwrap();
    assert_eq!(mix(), (Some(62.0), key("9B").map(MusicalKey::index)));
}

#[test]
fn only_reliable_beats_are_matched() {
    let (_dir, s) = store();
    let f = file("a.mp3", "A", "a");
    let id = s.save_file(&f).unwrap();
    let beats = || {
        let grid = s.beats(&s.track(id).unwrap()).unwrap();
        assert_eq!(s.facts(id).unwrap().mix.reliable_beats, grid.is_some());
        grid
    };
    assert_eq!(beats(), None, "not analyzed");
    let save = |rhythm| {
        s.save_analysis(id, &f.path, &AnalysisResult { rhythm, ..analysis(1) }).unwrap();
    };
    let found = rhythm(124.0, "8A");
    save(found.clone());
    assert_eq!(beats(), Some(TrackBeats { grid: found.grid.clone(), bars: true }));
    save(Rhythm { bar_confidence: 0.0, ..found.clone() });
    assert!(!beats().unwrap().bars);

    // Somebody says the tempo is another one, or half of what was found.
    s.set_rhythm(id, Some(100.0), None, None).unwrap();
    assert_eq!(beats(), None);
    s.set_rhythm(id, Some(62.0), None, None).unwrap();
    assert!(beats().is_some());
    // The confirmation counts more than the doubt.
    save(Rhythm { bpm_confidence: 0.1, ..found.clone() });
    assert!(beats().is_some());
    s.set_rhythm(id, None, None, None).unwrap();
    assert_eq!(beats(), None);
    save(Rhythm { grid: Grid::default(), ..found });
    assert_eq!(beats(), None);
}

#[test]
fn a_corrected_energy_moves_both_ends() {
    let (_dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "P", &PlaylistSettings::default()).unwrap().id;
    let ids = ["a", "b", "c"].map(|n| s.save_file(&file(&format!("{n}.mp3"), "A", n)).unwrap());
    let found = |whole, start, end| Rhythm {
        energy: Some(Energy { whole, start, end }),
        ..Rhythm::default()
    };
    let save = |id: i64, name: &str, rhythm| {
        s.save_analysis(id, name, &AnalysisResult { rhythm, ..analysis(id as u8) }).unwrap();
    };
    save(ids[0], "a.mp3", found(6.0, 2.5, 7.2));
    save(ids[1], "b.mp3", found(8.0, 8.0, 8.0));
    save(ids[2], "c.mp3", Rhythm::default());
    s.add_playlist_tracks(p, &ids).unwrap();
    let energy = |id| {
        let e = s.track(id).unwrap().energy;
        let mix = s.facts(id).unwrap().mix;
        assert_eq!((e.start, e.end), (mix.energy_start, mix.energy_end));
        let all = s.candidates(p).unwrap();
        assert_eq!(all.iter().find(|c| c.id == id).unwrap().mix, mix);
        (e.value, e.start, e.end)
    };
    assert_eq!(energy(ids[0]), (Some(6.0), Some(2.5), Some(7.2)));
    assert_eq!(energy(ids[2]), (None, None, None));

    s.set_rhythm(ids[0], None, None, Some(4.0)).unwrap();
    assert_eq!(energy(ids[0]), (Some(4.0), Some(1.0), Some(5.2)));
    // A later analysis does not touch it.
    save(ids[0], "a.mp3", found(5.0, 3.0, 5.0));
    assert_eq!(energy(ids[0]), (Some(4.0), Some(2.0), Some(4.0)));
    s.set_rhythm(ids[2], None, None, Some(9.0)).unwrap();
    assert_eq!(energy(ids[2]), (Some(9.0), Some(9.0), Some(9.0)));

    let sorted = |descending| {
        let q = TrackQuery { sort: TrackSort::Energy, descending, ..Default::default() };
        s.tracks(&q).unwrap().0.iter().map(|t| t.id).collect::<Vec<_>>()
    };
    s.set_rhythm(ids[2], None, None, None).unwrap();
    assert_eq!(sorted(false), [ids[0], ids[1], ids[2]]);
    assert_eq!(sorted(true), [ids[1], ids[0], ids[2]], "unknown ones come last");
}

#[test]
fn the_auto_dj_and_the_mixer_agree_about_energy() {
    for (a, b) in (10..=100i32).flat_map(|a| (10..=100).map(move |b| (a, b))) {
        let (end, start) = (a as f32 / 10.0, b as f32 / 10.0);
        let before = Mix { energy_end: Some(end), ..Mix::default() };
        let next = Mix { energy_start: Some(start), ..Mix::default() };
        let edges = |start, end| Energy { whole: 5.0, start, end };
        let fits = (a - b).abs() <= 20;
        assert_eq!(before.energy_fits(&next), fits, "{end} {start}");
        assert_eq!(edges(start, 1.0).follows(&edges(1.0, end)), fits, "{end} {start}");
    }
}

#[test]
fn the_auto_dj_and_the_library_agree_about_keys() {
    let all = || (0..24).map(|i| MusicalKey::from_index(i).unwrap());
    for (a, b) in all().flat_map(|a| all().map(move |b| (a, b))) {
        let mix = |k: MusicalKey| Mix { key: Some(k.index()), ..Mix::default() };
        assert_eq!(mix(a).key_fits(&mix(b)), a.compatible().contains(&b), "{a:?} {b:?}");
    }
}

#[test]
fn stations_from_before_do_not_care_about_the_tempo() {
    let settings: StationSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings.harmonic, Harmonic { enabled: false, tempo_percent: 6.0 });
    assert!(!settings.beat_match);
    let old: StationSettings =
        serde_json::from_str(r#"{"beat_match":true,"auto_dj":{"lookahead":2}}"#).unwrap();
    assert_eq!(old.auto_dj.beat_mode, rustycast_cues::BeatMode::Smart);
    assert!(old.beat_match);
}

fn rules(json: &str) -> Vec<TrackRule> {
    serde_json::from_str(json).unwrap()
}

/// A song that can play.
fn song(s: &Store, f: FileInfo) -> i64 {
    let id = s.save_file(&f).unwrap();
    s.save_analysis(id, &f.path, &analysis(id as u8)).unwrap();
    id
}

fn ids(s: &Store, playlist: i64) -> Vec<i64> {
    let q = TrackQuery { playlist: Some(playlist), ..Default::default() };
    let listed: Vec<i64> = s.tracks(&q).unwrap().0.iter().map(|t| t.id).collect();
    let playing: Vec<i64> = s.candidates(playlist).unwrap().iter().map(|c| c.id).collect();
    assert_eq!(listed, playing);
    assert_eq!(s.playlist(playlist).unwrap().tracks, playing.len() as i64);
    listed
}

#[test]
fn rules_feed_playlists() {
    let (_dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "House", &PlaylistSettings::default()).unwrap().id;
    let genre = |path: &str, genre: &str| FileInfo { genre: genre.into(), ..file(path, "X", path) };
    let a = song(&s, genre("a.mp3", "House"));
    let b = song(&s, genre("b.mp3", "House; Techno"));
    let c = song(&s, genre("c.mp3", "Pop"));
    assert!(ids(&s, p).is_empty(), "without rules there is nothing");

    let house = rules(r#"[{"type": "genre", "values": ["house"]}]"#);
    let preview = s.preview_rules(p, &house).unwrap();
    assert_eq!((preview.total, preview.first.len(), preview.waiting), (2, 2, 0));
    assert!(ids(&s, p).is_empty(), "a preview changes nothing");

    s.set_playlist_rules(p, &house).unwrap();
    assert_eq!(s.playlist(p).unwrap().rules, house);
    assert_eq!(ids(&s, p), [a, b]);
    assert!((s.playlist(p).unwrap().seconds - preview.seconds).abs() < 0.01);
    let unassigned = TrackQuery { filter: TrackFilter::Unassigned, ..Default::default() };
    assert_eq!(s.tracks(&unassigned).unwrap().0.iter().map(|t| t.id).collect::<Vec<_>>(), [c]);
    assert!(s.is_requestable(st, a).unwrap() && !s.is_requestable(st, c).unwrap());
    assert_eq!(s.requestable(st, "", 10, 0).unwrap().1, 2);

    // Chosen by hand as well: once, with its own place and weight.
    s.add_playlist_tracks(p, &[c, b]).unwrap();
    s.set_playlist_track_weight(p, b, 9).unwrap();
    assert_eq!(ids(&s, p), [c, b, a]);
    assert_eq!(s.candidates(p).unwrap().iter().map(|c| c.weight).collect::<Vec<_>>(), [5, 9, 5]);

    s.set_playlist_rules(p, &[]).unwrap();
    assert_eq!(ids(&s, p), [c, b]);
    assert!(matches!(s.set_playlist_rules(999, &[]), Err(StoreError::NotFound)));
}

#[test]
fn rules_follow_corrections_and_know_what_is_not_analyzed() {
    let (_dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "Fast", &PlaylistSettings::default()).unwrap().id;
    let a = song(&s, file("a.mp3", "X", "A"));
    s.save_file(&file("b.mp3", "X", "B")).unwrap();
    let fast = rules(
        r#"[{"type": "tempo", "min": 120, "max": 126},
            {"type": "key", "keys": ["8A"], "compatible": true}]"#,
    );
    s.set_playlist_rules(p, &fast).unwrap();
    assert!(ids(&s, p).is_empty());
    assert_eq!(s.preview_rules(p, &fast).unwrap().waiting, 1);
    s.set_rhythm(a, Some(124.0), key("9A"), None).unwrap();
    assert_eq!(ids(&s, p), [a]);
    s.set_rhythm(a, Some(130.0), key("9A"), None).unwrap();
    assert!(ids(&s, p).is_empty());
}

#[test]
fn rules_respect_folders_and_follow_their_names() {
    let (_dir, s) = store();
    let (one, two) =
        (s.create_station("a", "A").unwrap().id, s.create_station("b", "B").unwrap().id);
    let open = song(&s, file("Party/a.mp3", "X", "A"));
    let limited = song(&s, file("Party/Mine/b.mp3", "X", "B"));
    s.set_folder_stations("Party/Mine", Some(&[one])).unwrap();
    let list = |station| {
        let p = s.create_playlist(station, "Party", &PlaylistSettings::default()).unwrap().id;
        s.set_playlist_rules(p, &rules(r#"[{"type": "folder", "values": ["Party"]}]"#)).unwrap();
        p
    };
    let (mine, theirs) = (list(one), list(two));
    assert_eq!((ids(&s, mine), ids(&s, theirs)), (vec![limited, open], vec![open]));
    assert_eq!(s.preview_rules(theirs, &s.playlist(theirs).unwrap().rules).unwrap().total, 1);

    s.move_folder("Party", "Fiesta").unwrap();
    assert_eq!(
        s.playlist(mine).unwrap().rules,
        rules(r#"[{"type": "folder", "values": ["Fiesta"]}]"#)
    );
    assert_eq!(ids(&s, mine).len(), 2);
}

#[test]
fn shared_playlists_use_the_rules_of_the_original() {
    let (_dir, s) = store();
    let (one, two) =
        (s.create_station("a", "A").unwrap().id, s.create_station("b", "B").unwrap().id);
    let a = song(&s, file("a.mp3", "Shakira", "A"));
    let artist = rules(r#"[{"type": "artist", "values": ["Shakira"]}]"#);
    let settings = PlaylistSettings::default();
    let original = s.create_playlist(one, "O", &settings).unwrap().id;
    let copies: Vec<i64> = (0..2)
        .map(|_| {
            let id = s.create_playlist(two, "C", &settings).unwrap().id;
            s.link_playlist(id, original).unwrap();
            id
        })
        .collect();
    s.set_playlist_rules(original, &artist).unwrap();
    assert_eq!((ids(&s, copies[0]), &s.playlist(copies[0]).unwrap().rules), (vec![a], &artist));

    s.unlink_playlist(copies[0]).unwrap();
    s.set_playlist_rules(original, &[]).unwrap();
    assert_eq!((ids(&s, copies[0]), ids(&s, copies[1])), (vec![a], vec![]));
    s.set_playlist_rules(original, &artist).unwrap();
    s.delete_playlist(original).unwrap();
    assert_eq!((ids(&s, copies[1]), &s.playlist(copies[1]).unwrap().rules), (vec![a], &artist));
}

#[test]
fn only_rules_about_the_last_days_change_with_time() {
    let (_dir, s) = store();
    let (one, two) =
        (s.create_station("a", "A").unwrap().id, s.create_station("b", "B").unwrap().id);
    let p = s.create_playlist(one, "New", &PlaylistSettings::default()).unwrap().id;
    s.set_playlist_rules(p, &rules(r#"[{"type": "added", "from": "2026-01-01"}]"#)).unwrap();
    assert!(!s.has_moving_rules(one).unwrap());
    s.set_playlist_rules(p, &rules(r#"[{"type": "added", "days": 30}]"#)).unwrap();
    assert!(s.has_moving_rules(one).unwrap() && !s.has_moving_rules(two).unwrap());
    let shared = s.create_playlist(two, "New", &PlaylistSettings::default()).unwrap().id;
    s.link_playlist(shared, p).unwrap();
    assert!(s.has_moving_rules(two).unwrap());
}

#[test]
fn damaged_rules_leave_a_playlist_empty_but_working() {
    let (dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "P", &PlaylistSettings::default()).unwrap().id;
    let a = song(&s, file("a.mp3", "X", "A"));
    s.add_playlist_tracks(p, &[a]).unwrap();
    let c = rusqlite::Connection::open(dir.path().join("test.db")).unwrap();
    for broken in ["[{", r#"[{"type": "mood"}]"#] {
        c.execute("UPDATE playlist SET rules = ?1", [broken]).unwrap();
        assert_eq!((ids(&s, p), s.playlist(p).unwrap().rules), (vec![a], vec![]));
        assert!(!s.has_moving_rules(st).unwrap());
        s.move_folder("x", "y").unwrap();
    }
}

#[test]
fn genres_and_artists_can_be_suggested() {
    let (_dir, s) = store();
    let one = s.create_station("a", "A").unwrap().id;
    let two = s.create_station("b", "B").unwrap().id;
    for (path, artist, genre) in [
        ("a.mp3", "Shakira", "Pop; Latina"),
        ("b.mp3", "Shakira feat. Rihanna", "pop"),
        ("c.mp3", "Beyoncé", "Pop"),
        ("Mine/d.mp3", "Secret", "Hidden"),
        ("e.mp3", "", ""),
    ] {
        song(&s, FileInfo { genre: genre.into(), ..file(path, artist, path) });
    }
    s.set_folder_stations("Mine", Some(&[one])).unwrap();
    let values = |field, search: &str, stations: Option<&[i64]>| -> Vec<(String, i64)> {
        let found = s.track_values(field, search, stations).unwrap();
        found.into_iter().map(|v| (v.value, v.tracks)).collect()
    };
    let pair = |v: &str, n| (v.to_owned(), n);
    assert_eq!(
        values(ValueField::Genre, "", Some(&[two])),
        [pair("Pop", 3), pair("Latina", 1)],
        "the most frequent spelling, and nothing from folders of others"
    );
    assert_eq!(values(ValueField::Genre, "hid", None), [pair("Hidden", 1)]);
    assert_eq!(values(ValueField::Artist, "beyonce", None), [pair("Beyoncé", 1)]);
    assert_eq!(values(ValueField::Artist, "shak", None), [pair("Shakira", 2)]);
}

#[test]
fn rules_stay_fast_in_large_libraries() {
    let (_dir, s) = store();
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "All", &PlaylistSettings::default()).unwrap().id;
    for i in 0..20_000 {
        let f = FileInfo {
            genre: "Deep House; Techno".into(),
            year: Some(1990 + i % 30),
            ..file(&format!("f{}/{i}.mp3", i % 200), &format!("Artist {}", i % 700), "Song")
        };
        let id = s.save_file(&f).unwrap();
        if i % 100 == 0 {
            s.set_rhythm(id, Some(124.0), key("8A"), None).unwrap();
        }
    }
    s.set_playlist_rules(
        p,
        &rules(
            r#"[{"type": "genre", "values": ["Techno"]},
                {"type": "artist", "values": ["Nobody"], "not": true},
                {"type": "year", "min": 1980},
                {"type": "folder", "values": [""]},
                {"type": "added", "days": 30},
                {"type": "key", "keys": ["8A"], "compatible": true},
                {"type": "tempo", "min": 120, "max": 126}]"#,
        ),
    )
    .unwrap();
    let time = std::time::Instant::now();
    assert_eq!(s.candidates(p).unwrap().len(), 200);
    let took = time.elapsed().as_millis();
    println!("{took} ms");
    let limit = if cfg!(debug_assertions) { 2000 } else { 200 };
    assert!(took < limit, "{took} ms");
}

#[test]
fn a_database_of_version_8_gets_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    drop(Store::open(&path).unwrap());
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch(
        "DROP TABLE deep_queue; DROP TABLE track_structure; DROP TABLE wish_guest; DROP TABLE wish; DROP TABLE rating;
             ALTER TABLE download DROP COLUMN rank; ALTER TABLE download_batch DROP COLUMN rank;
             DROP TABLE playlist_excluded; DROP TABLE track_mood;
         DROP TABLE mood;
         ALTER TABLE playlist DROP COLUMN rules;
         ALTER TABLE track DROP COLUMN energy;
         ALTER TABLE track DROP COLUMN auto_energy;
         ALTER TABLE track DROP COLUMN auto_energy_start;
         ALTER TABLE track DROP COLUMN auto_energy_end;
         ALTER TABLE track DROP COLUMN comment;
         INSERT INTO station (slug, name, settings, dsp, access, created_at)
         VALUES ('a', 'A', '{}', '{}', '{}', 0);
         INSERT INTO playlist (station, name, settings) VALUES (1, 'P', '{}');
         PRAGMA user_version = 8;",
    )
    .unwrap();
    drop(c);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.playlist(1).unwrap().rules, []);
}

#[test]
fn songs_get_their_moods_and_corrections_win() {
    let (_dir, s) = store();
    let add = |name: &str, energy: Option<f32>, genre: &str| {
        let f = FileInfo { genre: genre.into(), ..file(&format!("{name}.mp3"), "A", name) };
        let id = s.save_file(&f).unwrap();
        s.save_analysis(id, &f.path, &analysis(id as u8)).unwrap();
        s.set_rhythm(id, None, None, energy).unwrap();
        id
    };
    let loud = add("loud", Some(9.0), "");
    let salsa = add("salsa", Some(5.5), "Salsa");
    let calm = add("calm", Some(2.0), "Ballad");
    let unknown = add("unknown", None, "");
    let moods = |id: i64| {
        let moods = s.track(id).unwrap().moods;
        moods.into_iter().map(|m| (m.name, m.has, m.manual)).collect::<Vec<_>>()
    };
    let with = |mood: i64| {
        let q = TrackQuery { mood: Some(mood), ..Default::default() };
        s.tracks(&q).unwrap().0.iter().map(|t| t.id).collect::<Vec<_>>()
    };
    assert_eq!(moods(loud), []);

    let limits =
        MoodLimits { energy_min: Some(7.0), genres: vec!["Salsa".into()], ..Default::default() };
    let preview = s.preview_mood(&limits).unwrap();
    assert_eq!((preview.total, preview.first.len()), (2, 2));
    let party = s.add_mood("Party", &limits).unwrap();
    let sad = s.add_mood("Sad", &MoodLimits::default()).unwrap();
    assert!(matches!(s.add_mood("pARTY", &limits), Err(StoreError::Taken(_))));
    assert!(matches!(s.set_mood(sad, "Party", &limits), Err(StoreError::Taken(_))));
    assert_eq!(with(party), [loud, salsa]);
    assert_eq!(s.count_moods(None).unwrap(), [(party, 2), (sad, 0)].into());
    assert_eq!(moods(loud), [("Party".into(), true, false)]);

    // Playlists follow.
    let st = s.create_station("a", "A").unwrap().id;
    let p = s.create_playlist(st, "P", &PlaylistSettings::default()).unwrap().id;
    let rule = |values, not| [TrackRule::Mood { values, not }];
    s.set_playlist_rules(p, &rule(vec![party], false)).unwrap();
    assert_eq!(ids(&s, p), [loud, salsa]);

    s.set_track_mood(party, &[loud], Some(false)).unwrap();
    s.set_track_mood(party, &[unknown, 999], Some(true)).unwrap();
    s.set_track_mood(sad, &[calm], Some(true)).unwrap();
    assert_eq!(moods(loud), [("Party".into(), false, true)]);
    assert_eq!(moods(calm), [("Sad".into(), true, true)]);
    assert_eq!((with(party), ids(&s, p)), (vec![salsa, unknown], vec![salsa, unknown]));
    // They survive other limits and another name, until somebody returns to automatic.
    s.set_mood(party, "Fiesta", &MoodLimits { energy_min: Some(1.0), ..limits.clone() }).unwrap();
    assert_eq!(moods(loud), [("Fiesta".into(), false, true)]);
    assert_eq!(ids(&s, p), [calm, salsa, unknown]);
    s.set_track_mood(party, &[loud], None).unwrap();
    assert_eq!(moods(loud), [("Fiesta".into(), true, false)]);
    s.set_playlist_rules(p, &rule(vec![party], true)).unwrap();
    assert!(ids(&s, p).is_empty());

    assert_eq!(s.delete_mood(party).unwrap().as_deref(), Some("P"), "a playlist needs it");
    s.set_playlist_rules(p, &[]).unwrap();
    assert_eq!(s.delete_mood(party).unwrap(), None);
    assert_eq!(moods(unknown), []);
    assert!(matches!(s.delete_mood(party), Err(StoreError::NotFound)));
    assert!(matches!(s.set_mood(party, "X", &limits), Err(StoreError::NotFound)));
    assert!(matches!(s.set_track_mood(party, &[loud], Some(true)), Err(StoreError::NotFound)));
}

#[test]
fn songs_and_folders_know_their_playlists() {
    let (_dir, s) = store();
    let a = s.create_station("a", "A").unwrap().id;
    let b = s.create_station("b", "B").unwrap().id;
    let x = s.save_file(&file("Rock/x.mp3", "X", "x")).unwrap();
    let y = s.save_file(&file("Rock/Old/y.mp3", "Y", "y")).unwrap();
    let z = s.save_file(&file("Rocky/z.mp3", "Z", "z")).unwrap();
    let make = |station: i64, name: &str| {
        s.create_playlist(station, name, &PlaylistSettings::default()).unwrap().id
    };
    let (whole, single, fast, shared) =
        (make(a, "Whole"), make(a, "Single"), make(a, "Fast"), make(b, "Shared"));
    make(b, "Empty");
    s.set_playlist_folders(whole, &["Rock".into()]).unwrap();
    s.add_playlist_tracks(single, &[y, z]).unwrap();
    s.add_playlist_tracks(whole, &[x]).unwrap();
    s.set_playlist_rules(fast, &[TrackRule::Artist { values: vec!["Y".into()], not: false }])
        .unwrap();
    s.link_playlist(shared, whole).unwrap();

    // Playlist, added by hand, folder, rules.
    let of = |track: i64, stations: Option<&[i64]>| {
        let found = s.track_playlists(&[track], stations).unwrap().remove(0);
        assert_eq!(found.track, track);
        let all = found.playlists.into_iter();
        all.map(|p| (p.playlist, p.listed, p.folder, p.rules)).collect::<Vec<_>>()
    };
    let rock = Some("Rock".to_owned());
    assert_eq!(
        of(x, None),
        [(whole, true, rock.clone(), false), (shared, true, rock.clone(), false)]
    );
    assert_eq!(
        of(y, Some(&[a])),
        [
            (fast, false, None, true),
            (single, true, None, false),
            (whole, false, rock.clone(), false)
        ]
    );
    assert_eq!(of(z, Some(&[b])), []);
    assert_eq!(of(999, None), []);

    // Playlist, folder, songs.
    let of = |folder: &str, stations: Option<&[i64]>| {
        let found = s.folder_playlists(&[folder.to_owned()], stations).unwrap().remove(0);
        assert_eq!(found.folder, folder);
        let all = found.playlists.into_iter();
        all.map(|p| (p.playlist, p.folder, p.tracks)).collect::<Vec<_>>()
    };
    assert_eq!(
        of("Rock", Some(&[a])),
        [(fast, None, 1), (single, None, 1), (whole, rock.clone(), 2)]
    );
    assert_eq!(of("Rock/Old", Some(&[b])), [(shared, rock.clone(), 1)], "from the folder around");
    assert_eq!(of("Rocky", None), [(single, None, 1)]);
    assert_eq!(of("", Some(&[a])), [(fast, None, 1), (single, None, 2), (whole, None, 2)]);
    // A folder that is still empty is connected all the same.
    assert_eq!(of("Rock/New", Some(&[a])), [(whole, rock, 0)]);

    // What a station may not use does not belong to its playlists.
    s.set_folder_stations("Rock", Some(&[b])).unwrap();
    assert_eq!(s.track_playlists(&[x], None).unwrap()[0].playlists, []);
}

#[test]
fn songs_taken_out_of_a_playlist_stay_out() {
    let (_dir, s) = store();
    let a = s.create_station("a", "A").unwrap().id;
    let b = s.create_station("b", "B").unwrap().id;
    let add = |path: &str, artist: &str, n: u8| {
        let id = s.save_file(&file(path, artist, path)).unwrap();
        s.save_analysis(id, path, &analysis(n)).unwrap();
        id
    };
    let (x, y, z) = (add("Rock/x.mp3", "X", 1), add("Rock/y.mp3", "Y", 2), add("z.mp3", "Z", 3));
    let make =
        |station: i64| s.create_playlist(station, "P", &PlaylistSettings::default()).unwrap().id;
    let (p, copy) = (make(a), make(b));
    s.set_playlist_folders(p, &["Rock".into()]).unwrap();
    s.set_playlist_rules(p, &[TrackRule::Artist { values: vec!["Z".into()], not: false }]).unwrap();
    s.add_playlist_tracks(p, &[x]).unwrap();
    s.link_playlist(copy, p).unwrap();
    let ids = |p: i64| {
        let mut ids: Vec<i64> = s.candidates(p).unwrap().iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids
    };
    let out = |p: i64| s.excluded_tracks(p).unwrap().iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids(p), [x, y, z]);

    // Listed and in the folder, only in the folder, and because of a rule.
    s.remove_playlist_tracks(p, &[x, z]).unwrap();
    assert_eq!((ids(p), ids(copy)), (vec![y], vec![y]));
    assert_eq!((out(p), out(copy)), (vec![x, z], vec![x, z]));
    assert_eq!(s.playlist(p).unwrap().tracks, 1);
    let free = TrackQuery { filter: TrackFilter::Unassigned, ..Default::default() };
    assert_eq!(s.tracks(&free).unwrap().1, 2);
    assert_eq!(s.tracks(&TrackQuery { playlist: Some(p), ..Default::default() }).unwrap().1, 1);
    assert_eq!(s.track_playlists(&[x], None).unwrap()[0].playlists, []);
    assert_eq!(s.folder_playlists(&["Rock".into()], None).unwrap()[0].playlists[0].tracks, 1);

    // An independent copy remembers them, too.
    s.unlink_playlist(copy).unwrap();
    s.readmit_playlist_tracks(p, &[z]).unwrap();
    assert_eq!((ids(p), ids(copy)), (vec![y, z], vec![y]));
    // Adding a song by hand is the opposite of taking it out.
    s.add_playlist_tracks(p, &[x]).unwrap();
    assert_eq!((ids(p), out(p)), (vec![x, y, z], vec![]));
    // What nothing would bring back does not have to be remembered.
    s.add_playlist_tracks(copy, &[z]).unwrap();
    s.set_playlist_rules(copy, &[]).unwrap();
    s.remove_playlist_tracks(copy, &[z]).unwrap();
    assert_eq!(out(copy), [x]);
}

#[test]
fn wishes_and_votes_forget_who_they_are_from() {
    let (dir, s) = store();
    let station = s.create_station("main", "Main").unwrap().id;
    let t = s.save_file(&file("a.mp3", "Band", "Song")).unwrap();
    let (wish, new) = s.add_wish(station, ("Hey", "Band", ""), "device", "1.2.3.4").unwrap();
    assert!(new);
    let (again, new) = s.add_wish(station, ("Hey", "Band", "A note"), "device", "1.2.3.4").unwrap();
    assert!(!new);
    assert_eq!((again.id, again.guests, again.notes), (wish.id, 1, vec!["A note".to_owned()]));
    let (again, new) = s.add_wish(station, ("Hey", "Band", ""), "device", "1.2.3.4").unwrap();
    assert!(!new);
    assert!(again.notes.is_empty());
    let (again, new) = s.add_wish(station, ("Hey", "Band", ""), "other", "1.2.3.4").unwrap();
    assert!(new);
    assert_eq!((again.id, again.guests), (wish.id, 2));
    s.add_wish(station, ("Other", "Band", ""), "device", "1.2.3.4").unwrap();
    s.rate(t, "voter", "1.2.3.4", Some(Vote::Dislike)).unwrap();
    s.close_wish(wish.id, None).unwrap();
    assert!(s.is_unwanted(station, "hey", "band").unwrap());
    assert_eq!(s.votes_from("1.2.3.4").unwrap(), 1);
    let c = rusqlite::Connection::open(dir.path().join("test.db")).unwrap();
    c.execute_batch(
        "UPDATE wish_guest SET created_at = created_at - 90000;
         UPDATE rating SET created_at = created_at - 90000;
         UPDATE wish SET decided_at = decided_at - 9000000 WHERE decided_at NOT NULL;",
    )
    .unwrap();
    s.prune(90).unwrap();
    let ips = "SELECT count(*) FROM (SELECT ip FROM wish_guest UNION ALL SELECT ip FROM rating)
               WHERE ip != ''";
    assert_eq!(c.query_row(ips, [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(s.wishes(station).unwrap().len(), 1, "open ones stay");
    assert_eq!(s.track(t).unwrap().dislikes, 1);
}

#[test]
fn closed_wishes_stay_for_at_least_thirty_days() {
    let (dir, s) = store();
    let station = s.create_station("main", "Main").unwrap().id;
    let track = s.save_file(&file("a.mp3", "Band", "Song")).unwrap();
    let (rejected, _) = s.add_wish(station, ("No", "Band", ""), "device", "").unwrap();
    let (added, _) = s.add_wish(station, ("Yes", "Band", ""), "device", "").unwrap();
    s.close_wish(rejected.id, None).unwrap();
    s.close_wish(added.id, Some(track)).unwrap();
    let c = rusqlite::Connection::open(dir.path().join("test.db")).unwrap();
    c.execute("UPDATE wish SET decided_at = ?1", [now() - 29 * 86_400]).unwrap();
    s.prune(7).unwrap();
    assert_eq!(s.device_wishes(station, "device").unwrap().len(), 2);
    assert!(s.is_unwanted(station, "No", "Band").unwrap());
    c.execute("UPDATE wish SET decided_at = ?1", [now() - 31 * 86_400]).unwrap();
    s.prune(7).unwrap();
    assert!(s.wishes(station).unwrap().is_empty());
    assert!(!s.is_unwanted(station, "No", "Band").unwrap());
}

#[test]
fn withdrawn_votes_stop_counting_toward_the_rotation_minimum() {
    let (_dir, s) = store();
    let id = s.save_file(&file("vote.wav", "Test", "Vote")).unwrap();
    for n in 0..5 {
        let vote = if n == 4 { Vote::Dislike } else { Vote::Like };
        s.rate(id, &format!("test-{n}"), "", Some(vote)).unwrap();
    }
    assert!(s.dj_ratings(6).unwrap().is_empty());
    assert_eq!(s.dj_ratings(5).unwrap()[&id], (4, 5));
    s.rate(id, "test-1", "", None).unwrap();
    assert!(s.dj_ratings(5).unwrap().is_empty());
}

#[test]
fn manual_starts_and_energy_corrections_survive_the_new_analysis() {
    use rustycast_cues::{Section, SectionKind};
    let (_dir, s) = store();
    let st = s.create_station("station", "Station").unwrap().id;
    let list = s.create_playlist(st, "Songs", &PlaylistSettings::default()).unwrap().id;
    let id = s.save_file(&file("intro.wav", "Band", "Track")).unwrap();
    s.add_playlist_tracks(list, &[id]).unwrap();
    let mut result = analysis(1);
    result.rhythm = rhythm(120., "4B");
    result.rhythm.energy = Some(Energy { whole: 5., start: 2., end: 7. });
    let point = Section {
        time: 32.,
        kind: SectionKind::Verse,
        energy: 7.,
        confidence: 1.,
        pulse: true,
        phrase: true,
        soft_intro: true,
        vocal_in: Some(0.),
        ..Default::default()
    };
    result.rhythm.structure.sections.push(point);
    result.rhythm.structure.vocals = vec![[32., 52.], [140., 195.]];
    s.save_analysis(id, "intro.wav", &result).unwrap();
    assert_eq!(s.structure(id).unwrap(), result.rhythm.structure);
    s.set_rhythm(id, None, None, Some(6.)).unwrap();
    let track = s.candidates(list).unwrap().remove(0);
    assert_eq!(track.entries[0].energy, 8.);
    assert_eq!(track.mix.vocal_in, Some(31.5));
    assert_eq!(track.mix.vocal_tail, Some(3.));
    let manual = CuePoints { cue_in: Some(8.), ..Default::default() };
    s.set_cue(id, &manual, 0.).unwrap();
    // Upgrade a library from RustyCast 0.14 with manual edits and the previous analysis.
    let path = s.path().to_owned();
    drop(s);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "DROP TABLE deep_queue; DROP TABLE track_structure; ALTER TABLE track DROP COLUMN comment;
         UPDATE track SET rhythm=2; PRAGMA user_version=13;",
    )
    .unwrap();
    drop(db);
    let s = Store::open(path.as_path()).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), Some((id, "intro.wav".into())));
    assert!(s.structure(id).unwrap().sections.is_empty());
    let pending = s.candidates_with_entries(list, false).unwrap().remove(0);
    assert_eq!((pending.mix.start, pending.mix.energy), (8., Some(6.)));
    s.save_rhythm(id, "intro.wav", None, None, &result.rhythm).unwrap();
    let track = s.candidates(list).unwrap().remove(0);
    assert_eq!(track.mix.start, 8.);
    assert!(track.entries.is_empty());
    assert_eq!(track.mix.energy, Some(6.));
    assert_eq!(s.structure(id).unwrap().sections[0], point);
}

#[test]
fn learning_is_bounded_and_does_not_move_manual_energy() {
    let (_dir, s) = store();
    let st = s.create_station("learn", "Learn").unwrap().id;
    let list = s.create_playlist(st, "Songs", &PlaylistSettings::default()).unwrap().id;
    for n in 0..7 {
        let path = format!("{n}.wav");
        let id = s.save_file(&file(&path, "Band", "Track")).unwrap();
        let mut result = analysis(n + 1);
        result.rhythm.energy = Some(Energy { whole: 5., start: 4., end: 6. });
        s.save_analysis(id, &path, &result).unwrap();
        s.add_playlist_tracks(list, &[id]).unwrap();
        if n < 6 {
            s.set_rhythm(id, None, None, Some(8.)).unwrap();
        }
    }
    let raw = s.candidates(list).unwrap();
    let adjusted = s.personalized_candidates(list, true, true).unwrap();
    assert_eq!(adjusted[0].mix.energy, Some(8.));
    assert_eq!(raw[6].mix.energy, Some(5.));
    assert!((5.1..=6.).contains(&adjusted[6].mix.energy.unwrap()));
}

#[test]
fn deep_results_and_corrections_are_reversible_and_cache_is_tied_to_audio() {
    use rustycast_cues::{Deep, Mark, SectionKind};
    let (_dir, s) = store();
    let id = s.save_file(&file("song.wav", "Band", "Test")).unwrap();
    s.save_analysis(id, "song.wav", &analysis(1)).unwrap();
    let mark = Mark { time: 12., kind: Some(SectionKind::Rhythm) };
    let model = Deep {
        separator: Default::default(),
        stem_digest: None,
        vocals: vec![[20., 41.]],
        sections: vec![Mark { time: 20., kind: Some(SectionKind::Verse) }],
        bars: vec![20.],
    };
    s.mark_sections(id, &[mark]).unwrap();
    let hash = s.audio_identity(id).unwrap();
    s.use_model(id, &hash, true, Some(&model)).unwrap();
    assert_eq!(s.structure(id).unwrap().sections.len(), 2);
    s.use_model(id, &hash, false, None).unwrap();
    let first = s.structure(id).unwrap();
    assert!(first.cached && !first.deep && first.sections.len() == 1);
    s.save_analysis(id, "song.wav", &analysis(1)).unwrap();
    s.use_model(id, &hash, true, None).unwrap();
    assert_eq!(s.structure(id).unwrap().vocals, model.vocals);
    s.save_analysis(id, "song.wav", &analysis(2)).unwrap();
    assert!(s.use_model(id, &hash, true, Some(&model)).is_err());
    assert!(!s.structure(id).unwrap().cached);
}

#[test]
fn only_automatic_cues_signal_a_dry_end_or_a_natural_fade() {
    let (_dir, s) = store();
    let st = s.create_station("exit", "Exit").unwrap().id;
    let list = s.create_playlist(st, "Songs", &PlaylistSettings::default()).unwrap().id;
    let id = s.save_file(&file("end.wav", "Band", "End")).unwrap();
    s.add_playlist_tracks(list, &[id]).unwrap();
    let mut result = analysis(1);
    result.cue.mix_at = Some(197.7);
    s.save_analysis(id, "end.wav", &result).unwrap();
    let read = || s.candidates(list).unwrap()[0].mix;
    assert!(read().dry_end);
    s.set_cue(id, &CuePoints { mix_at: Some(197.7), ..Default::default() }, 0.).unwrap();
    assert!(!read().dry_end);
    s.set_cue(id, &CuePoints::default(), 0.).unwrap();
    result.cue.mix_at = Some(192.);
    result.rhythm.structure.profiles =
        vec![rustycast_cues::Profile { level: 0.9, ..Default::default() }; 100];
    for p in &mut result.rhythm.structure.profiles[96..] {
        p.level = 0.4;
    }
    s.save_analysis(id, "end.wav", &result).unwrap();
    assert!(read().fading_end && !read().dry_end);
}

#[test]
fn editorial_comments_persist_across_scans_and_protect_existing_notes() {
    let (_dir, s) = store();
    let st = s.create_station("bar", "Bar").unwrap().id;
    let list = s.create_playlist(st, "Evening", &PlaylistSettings::default()).unwrap().id;

    let a = s.save_file(&file("bar/a.mp3", "Billy Joel", "Vienna")).unwrap();
    let b = s.save_file(&file("bar/b.mp3", "Sade", "Smooth Operator")).unwrap();
    s.save_analysis(a, "bar/a.mp3", &analysis(1)).unwrap();
    s.save_analysis(b, "bar/b.mp3", &analysis(2)).unwrap();
    s.add_playlist_tracks(list, &[a, b]).unwrap();

    assert_eq!(s.track(a).unwrap().comment, "");
    assert!(matches!(s.set_comment(999_999, "nope"), Err(StoreError::NotFound)));

    s.set_comment(a, "El acordeón le da aire de viejo café.").unwrap();
    assert_eq!(s.track(a).unwrap().comment, "El acordeón le da aire de viejo café.");
    assert_eq!(search(&s, "acordeon"), Vec::<String>::new(), "comments stay out of FTS search");
    assert_eq!(s.requestable(st, "acordeon", 10, 0).unwrap().1, 0);

    // Rescanning, tag updates, analysis and moves must keep the editorial comment intact.
    s.save_file(&file("bar/a.mp3", "Billy Joel", "Vienna")).unwrap();
    s.save_tags(a, &file("bar/a.mp3", "Billy Joel", "Vienna"), &[9; 32]).unwrap();
    s.save_analysis(a, "bar/a.mp3", &analysis(9)).unwrap();
    s.move_track(a, "bar/vienna.mp3").unwrap();
    assert_eq!(s.track(a).unwrap().comment, "El acordeón le da aire de viejo café.");

    // Batch import protects existing comments unless overwrite is requested.
    let batch = vec![
        (a, "Intento de sobrescritura.".to_owned()),
        (b, "El saxo dibuja un personaje de cine negro.".to_owned()),
    ];
    assert_eq!(s.import_comments(&batch, false).unwrap(), 1);
    assert_eq!(s.track(a).unwrap().comment, "El acordeón le da aire de viejo café.");
    assert_eq!(s.track(b).unwrap().comment, "El saxo dibuja un personaje de cine negro.");

    assert_eq!(s.import_comments(&batch, true).unwrap(), 1);
    assert_eq!(s.track(a).unwrap().comment, "Intento de sobrescritura.");

    // Upgrade from user_version 15 adds the editorial comment column cleanly.
    let path = s.path().to_owned();
    drop(s);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "DROP TABLE deep_queue; ALTER TABLE track DROP COLUMN comment; PRAGMA user_version = 15;",
    )
    .unwrap();
    drop(db);
    let s = Store::open(path).unwrap();
    assert_eq!(s.track(a).unwrap().comment, "");
}
