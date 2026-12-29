-- Kept off the track row so a normal library query doesn't load the analysis.
CREATE TABLE track_structure (
    track INTEGER PRIMARY KEY REFERENCES track(id) ON DELETE CASCADE,
    data TEXT NOT NULL
);
