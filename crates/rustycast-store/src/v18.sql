-- Bounded live counters, independent of history retention and playlist edits.
CREATE TABLE IF NOT EXISTS beat_stats (
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    mode TEXT NOT NULL,
    outcome TEXT NOT NULL,
    count INTEGER NOT NULL CHECK (count > 0),
    PRIMARY KEY (station, mode, outcome)
) WITHOUT ROWID;
