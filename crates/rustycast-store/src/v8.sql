-- Long recordings that become several songs.
CREATE TABLE split (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Changes with every change, so that nobody overwrites what somebody else did.
    version INTEGER NOT NULL DEFAULT 1,
    -- measuring, review, queued, cutting, done, failed or discarded
    state TEXT NOT NULL,
    -- Why it failed, or why somebody has to look at it.
    error TEXT,
    message TEXT NOT NULL DEFAULT '',
    -- A file of the library, or a download.
    track INTEGER REFERENCES track(id) ON DELETE SET NULL,
    download INTEGER REFERENCES download(id) ON DELETE SET NULL,
    -- What is known about it, in JSON.
    recording TEXT NOT NULL,
    -- Loudness of every 100 ms, one byte each.
    levels BLOB,
    -- All in JSON.
    method TEXT NOT NULL,
    parts TEXT NOT NULL DEFAULT '[]',
    options TEXT NOT NULL,
    -- Decides who sees it.
    folder TEXT NOT NULL,
    -- Where the parts go.
    target TEXT NOT NULL,
    -- Whether somebody looks at it before it is cut.
    review INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    -- When it is given up, if nobody does anything.
    expires_at INTEGER,
    finished_at INTEGER
);
CREATE INDEX split_state ON split(state, finished_at);
CREATE INDEX split_track ON split(track);
CREATE INDEX split_download ON split(download);
