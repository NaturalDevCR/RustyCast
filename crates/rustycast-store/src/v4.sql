-- Songs that are downloaded together, from one link or one search.
CREATE TABLE download_batch (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    -- An address, or the words of a search.
    link TEXT NOT NULL,
    source TEXT NOT NULL,
    options TEXT NOT NULL,
    -- Where the files go. This also decides who sees the downloads.
    folder TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE download (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch INTEGER NOT NULL REFERENCES download_batch(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    -- queued, matching, needs_choice, downloading, converting, done, skipped, failed or cancelled
    state TEXT NOT NULL DEFAULT 'queued',
    source TEXT NOT NULL,
    source_id TEXT NOT NULL,
    -- What is wanted, in JSON.
    song TEXT NOT NULL,
    -- Wanted although it is in the library.
    again INTEGER NOT NULL DEFAULT 0,
    -- What is downloaded for it, if that is something else, and what else it could be.
    choice TEXT,
    candidates TEXT NOT NULL DEFAULT '[]',
    track INTEGER REFERENCES track(id) ON DELETE SET NULL,
    error TEXT,
    message TEXT NOT NULL DEFAULT '',
    attempts INTEGER NOT NULL DEFAULT 0,
    -- Not before this moment.
    retry_at INTEGER,
    finished_at INTEGER
);
CREATE INDEX download_batch_position ON download(batch, position);
CREATE INDEX download_state ON download(state, finished_at);
CREATE INDEX download_track ON download(track);

-- Where tracks come from. Stays when the history of downloads is deleted.
CREATE TABLE track_source (
    source TEXT NOT NULL,
    source_id TEXT NOT NULL,
    track INTEGER NOT NULL REFERENCES track(id) ON DELETE CASCADE,
    PRIMARY KEY (source, source_id, track)
) WITHOUT ROWID;
CREATE INDEX track_source_track ON track_source(track);

-- The last options of each account.
CREATE TABLE download_preference (
    user INTEGER PRIMARY KEY REFERENCES user(id) ON DELETE CASCADE,
    options TEXT NOT NULL
);
