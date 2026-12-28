-- What a mood is, with its limits in JSON.
CREATE TABLE mood (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    limits TEXT NOT NULL
);
-- Corrections by hand. Everything else is decided when somebody asks.
CREATE TABLE track_mood (
    track INTEGER NOT NULL REFERENCES track (id) ON DELETE CASCADE,
    mood INTEGER NOT NULL REFERENCES mood (id) ON DELETE CASCADE,
    has INTEGER NOT NULL,
    PRIMARY KEY (track, mood)
) WITHOUT ROWID;
CREATE INDEX track_mood_mood ON track_mood (mood);
