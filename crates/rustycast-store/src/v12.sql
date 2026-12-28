-- Songs that a playlist leaves out, although they come from its folders or fulfil its rules.
CREATE TABLE playlist_excluded (
    playlist INTEGER NOT NULL REFERENCES playlist (id) ON DELETE CASCADE,
    track INTEGER NOT NULL REFERENCES track (id) ON DELETE CASCADE,
    PRIMARY KEY (playlist, track)
) WITHOUT ROWID;
CREATE INDEX playlist_excluded_track ON playlist_excluded (track);
