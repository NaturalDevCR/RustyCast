-- Folders that only some stations may use. All others are shared.
CREATE TABLE folder_access (
    folder TEXT PRIMARY KEY
) WITHOUT ROWID;
CREATE TABLE folder_station (
    folder TEXT NOT NULL REFERENCES folder_access(folder) ON UPDATE CASCADE ON DELETE CASCADE,
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    PRIMARY KEY (folder, station)
) WITHOUT ROWID;

-- A playlist that plays the tracks of another one, usually of another station. That one never has
-- a source of its own.
ALTER TABLE playlist ADD COLUMN source INTEGER REFERENCES playlist(id) ON DELETE SET NULL;
CREATE INDEX playlist_source ON playlist(source);
