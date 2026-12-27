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
        s.downloads(view, limit, 100, 0).unwrap().downloads.iter().map(|d| d.id).collect()
    }

    #[test]
    fn downloads_of_version_5_survive() {
        let (dir, s) = store();
        add(&s, "", &[song(link::Source::Youtube, "a", "Band", "Song")]);
        drop(s);
        let path = dir.path().join("test.db");
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch("ALTER TABLE download DROP COLUMN names; PRAGMA user_version = 5")
            .unwrap();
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
        let page = s.downloads(DownloadView::History, None, 2, 0).unwrap();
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
        let page = s.downloads(DownloadView::Choice, None, 10, 0).unwrap();
        assert_eq!((page.choices, &page.downloads[0].candidates[..]), (1, &candidates[..]));
        s.choose_download(d.id, &candidates[0]).unwrap();
        assert!(s.choose_download(d.id, &candidates[0]).is_err(), "it is in the queue");
        let d = next(&s, &[]).unwrap();
        assert_eq!((d.song, d.choice.as_ref()), (wanted, Some(&candidates[0])));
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
        assert_eq!(s.downloads(DownloadView::Queue, Some(&[two]), 0, 0).unwrap().queued, 1);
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
        let page = s.downloads(DownloadView::Queue, None, 10, 0).unwrap();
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
