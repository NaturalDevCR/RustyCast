-- Tempo and key. What somebody corrected wins over the tags of the file, and those win over what
-- was detected. Keys are numbers from 0 (1A) and 1 (1B) to 23 (12B).
ALTER TABLE track ADD COLUMN bpm REAL;
ALTER TABLE track ADD COLUMN music_key INTEGER;
ALTER TABLE track ADD COLUMN tag_bpm REAL;
ALTER TABLE track ADD COLUMN tag_key INTEGER;
ALTER TABLE track ADD COLUMN auto_bpm REAL;
ALTER TABLE track ADD COLUMN auto_key INTEGER;
ALTER TABLE track ADD COLUMN bpm_confidence REAL NOT NULL DEFAULT 0;
ALTER TABLE track ADD COLUMN key_confidence REAL NOT NULL DEFAULT 0;
-- Version of the detector that has been through it, or 0.
ALTER TABLE track ADD COLUMN rhythm INTEGER NOT NULL DEFAULT 0;

-- Apart, so that lists do not read it.
CREATE TABLE track_rhythm (
    track INTEGER PRIMARY KEY REFERENCES track(id) ON DELETE CASCADE,
    -- From each time on, in seconds, beats follow at a tempo. Pairs of both, as 32-bit floating
    -- point numbers in little-endian order. Every pair is the first beat of a bar.
    grid BLOB NOT NULL,
    bar_confidence REAL NOT NULL
);
