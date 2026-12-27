-- Playlists that are looked at again and again for new songs.
CREATE TABLE watch (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    link TEXT NOT NULL,
    source TEXT NOT NULL,
    options TEXT NOT NULL,
    -- Where the files go. This also decides who sees it.
    folder TEXT NOT NULL,
    -- In hours.
    every INTEGER NOT NULL,
    -- With whose permissions it downloads.
    owner INTEGER REFERENCES user(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    checked_at INTEGER,
    next_at INTEGER NOT NULL,
    -- Why it is not looked at any more, if so.
    paused TEXT,
    -- Why the last look failed, if so.
    error TEXT,
    message TEXT NOT NULL DEFAULT '',
    -- Only a part of the playlist can be read.
    incomplete INTEGER NOT NULL DEFAULT 0,
    -- Nobody knows all of the songs that were in it at the start, which are not to be downloaded.
    partial INTEGER NOT NULL DEFAULT 0
);

-- Every song that was ever seen in it.
CREATE TABLE watch_item (
    watch INTEGER NOT NULL REFERENCES watch(id) ON DELETE CASCADE,
    source_id TEXT NOT NULL,
    PRIMARY KEY (watch, source_id)
) WITHOUT ROWID;

ALTER TABLE download_batch ADD COLUMN watch INTEGER REFERENCES watch(id) ON DELETE SET NULL;
CREATE INDEX download_batch_watch ON download_batch(watch);
