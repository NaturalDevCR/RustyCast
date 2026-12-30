-- A job remains here while running. On a crash the same recording is tried again.
CREATE TABLE deep_queue (
    position INTEGER PRIMARY KEY,
    track INTEGER NOT NULL UNIQUE REFERENCES track(id) ON DELETE CASCADE,
    identity BLOB NOT NULL
);
