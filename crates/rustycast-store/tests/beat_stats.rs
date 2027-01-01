use rustycast_engine::{BeatMode::*, BeatOutcome::*};
use rustycast_store::Store;

#[test]
fn upgrading_and_reopening_keeps_modes_and_stations_separate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("radio.db");
    let store = Store::open(&path).unwrap();
    let a = store.create_station("a", "A").unwrap().id;
    let b = store.create_station("b", "B").unwrap().id;
    drop(store);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE beat_stats; PRAGMA user_version = 17;")
        .unwrap();

    let store = Store::open(&path).unwrap();
    assert!(store.beat_stats(a).unwrap().is_empty());
    store.count_beat(a, Smart, SharedTempo).unwrap();
    store.count_beat(a, Conservative, Tempo).unwrap();
    store.count_beat(a, Dj, Grid).unwrap();
    store.count_beat(b, Smart, Aligned).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    store.count_beat(a, Smart, SharedTempo).unwrap();
    store.count_beat(a, Smart, Aligned).unwrap();
    let stats = store.beat_stats(a).unwrap();
    assert_eq!(stats.len(), 3);
    assert_eq!(stats[&Smart][&SharedTempo], 2);
    assert_eq!(stats[&Smart][&Aligned], 1);
    assert_eq!(stats[&Conservative][&Tempo], 1);
    assert_eq!(stats[&Dj][&Grid], 1);
    assert_eq!(store.beat_stats(b).unwrap()[&Smart].len(), 1);
    store.delete_station(a).unwrap();
    assert!(store.beat_stats(a).unwrap().is_empty());
    assert_eq!(store.beat_stats(b).unwrap()[&Smart][&Aligned], 1);
}
