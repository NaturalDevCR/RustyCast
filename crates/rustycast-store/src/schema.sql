CREATE TABLE setting (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE station (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    paused INTEGER NOT NULL DEFAULT 0,
    volume REAL NOT NULL DEFAULT 1,
    settings TEXT NOT NULL,
    dsp TEXT NOT NULL,
    access TEXT NOT NULL,
    planner TEXT,
    created_at INTEGER NOT NULL
);

CREATE TABLE track (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    folder TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL DEFAULT '',
    album TEXT NOT NULL DEFAULT '',
    genre TEXT NOT NULL DEFAULT '',
    year INTEGER,
    has_artwork INTEGER NOT NULL DEFAULT 0,
    added_at INTEGER NOT NULL,
    missing_since INTEGER,
    trashed_at INTEGER,
    -- pending, done or failed
    analysis TEXT NOT NULL DEFAULT 'pending',
    error TEXT,
    duration REAL,
    lufs REAL,
    true_peak REAL,
    auto_cue_in REAL,
    auto_cue_out REAL,
    auto_mix_at REAL,
    cue_in REAL,
    cue_out REAL,
    mix_at REAL,
    gain_db REAL NOT NULL DEFAULT 0,
    content_hash BLOB
);
CREATE INDEX track_folder ON track(folder);
CREATE INDEX track_hash ON track(content_hash);
CREATE INDEX track_analysis_state ON track(analysis);

CREATE TABLE track_data (
    track INTEGER PRIMARY KEY REFERENCES track(id) ON DELETE CASCADE,
    waveform BLOB NOT NULL,
    fingerprint BLOB NOT NULL
);

CREATE VIRTUAL TABLE track_search USING fts5(
    title, artist, album, genre, path,
    content = 'track', content_rowid = 'id',
    tokenize = "unicode61 remove_diacritics 2",
    prefix = '2 3'
);
CREATE TRIGGER track_search_insert AFTER INSERT ON track BEGIN
    INSERT INTO track_search(rowid, title, artist, album, genre, path)
    VALUES (new.id, new.title, new.artist, new.album, new.genre, new.path);
END;
CREATE TRIGGER track_search_delete AFTER DELETE ON track BEGIN
    INSERT INTO track_search(track_search, rowid, title, artist, album, genre, path)
    VALUES ('delete', old.id, old.title, old.artist, old.album, old.genre, old.path);
END;
CREATE TRIGGER track_search_update AFTER UPDATE OF title, artist, album, genre, path ON track BEGIN
    INSERT INTO track_search(track_search, rowid, title, artist, album, genre, path)
    VALUES ('delete', old.id, old.title, old.artist, old.album, old.genre, old.path);
    INSERT INTO track_search(rowid, title, artist, album, genre, path)
    VALUES (new.id, new.title, new.artist, new.album, new.genre, new.path);
END;

-- Always with a < b.
CREATE TABLE duplicate (
    a INTEGER NOT NULL REFERENCES track(id) ON DELETE CASCADE,
    b INTEGER NOT NULL REFERENCES track(id) ON DELETE CASCADE,
    similarity REAL NOT NULL,
    exact INTEGER NOT NULL,
    dismissed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (a, b)
) WITHOUT ROWID;
CREATE INDEX duplicate_b ON duplicate(b);

CREATE TABLE playlist (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    settings TEXT NOT NULL
);
CREATE INDEX playlist_station ON playlist(station);

CREATE TABLE playlist_track (
    playlist INTEGER NOT NULL REFERENCES playlist(id) ON DELETE CASCADE,
    track INTEGER NOT NULL REFERENCES track(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    weight INTEGER NOT NULL DEFAULT 5,
    PRIMARY KEY (playlist, track)
) WITHOUT ROWID;
CREATE INDEX playlist_track_track ON playlist_track(track);

CREATE TABLE playlist_folder (
    playlist INTEGER NOT NULL REFERENCES playlist(id) ON DELETE CASCADE,
    folder TEXT NOT NULL,
    PRIMARY KEY (playlist, folder)
) WITHOUT ROWID;

CREATE TABLE clockwheel (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    settings TEXT NOT NULL
);

CREATE TABLE queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    track INTEGER NOT NULL REFERENCES track(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    added_by TEXT NOT NULL DEFAULT ''
);

CREATE TABLE request (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    track INTEGER NOT NULL REFERENCES track(id) ON DELETE CASCADE,
    device TEXT NOT NULL,
    ip TEXT NOT NULL,
    -- pending, approved, playing, played or rejected
    status TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    decided_at INTEGER
);
CREATE INDEX request_station ON request(station, status);
CREATE INDEX request_created ON request(created_at);

-- Keeps names, because tracks can be deleted later.
CREATE TABLE history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    track INTEGER REFERENCES track(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT NOT NULL,
    source TEXT NOT NULL,
    playlist TEXT NOT NULL DEFAULT '',
    jingle INTEGER NOT NULL,
    relaxed TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    seconds REAL,
    ending TEXT,
    listeners INTEGER NOT NULL
);
CREATE INDEX history_station ON history(station, started_at);
CREATE INDEX history_started ON history(started_at);
CREATE INDEX history_track ON history(track);

-- Hourly aggregate of the audience.
CREATE TABLE audience (
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    hour INTEGER NOT NULL,
    peak INTEGER NOT NULL,
    listener_seconds INTEGER NOT NULL,
    PRIMARY KEY (station, hour)
) WITHOUT ROWID;

CREATE TABLE preset (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    dsp TEXT NOT NULL
);

CREATE TABLE user (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password TEXT NOT NULL,
    role TEXT NOT NULL,
    -- JSON list of station ids, or null for all of them
    stations TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_login INTEGER
);

CREATE TABLE session (
    token BLOB PRIMARY KEY,
    user INTEGER NOT NULL REFERENCES user(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE api_key (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    token BLOB NOT NULL UNIQUE,
    hint TEXT NOT NULL,
    role TEXT NOT NULL,
    stations TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used INTEGER
);

CREATE TABLE audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    ip TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL
);

CREATE TABLE webhook (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    secret TEXT NOT NULL,
    events TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_at INTEGER,
    last_status TEXT
);
