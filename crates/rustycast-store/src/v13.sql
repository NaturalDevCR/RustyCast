-- Keep recent requests and per-device limits when switching from cookies to device codes.
UPDATE request SET device = guest_device(device) WHERE device != '';

-- Songs that listeners asked for and that the station does not have.
CREATE TABLE wish (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    station INTEGER NOT NULL REFERENCES station (id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    -- Artist and title reduced to what matters, so that the same song is only here once.
    key TEXT NOT NULL,
    -- open, added or rejected
    status TEXT NOT NULL DEFAULT 'open',
    track INTEGER REFERENCES track (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    decided_at INTEGER
);
CREATE UNIQUE INDEX wish_open ON wish (station, key) WHERE status = 'open';
CREATE INDEX wish_station ON wish (station, status);
CREATE INDEX wish_track ON wish (track);
-- Everybody who asked for it.
CREATE TABLE wish_guest (
    wish INTEGER NOT NULL REFERENCES wish (id) ON DELETE CASCADE,
    device TEXT NOT NULL,
    ip TEXT NOT NULL,
    note TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (wish, device)
) WITHOUT ROWID;
CREATE INDEX wish_guest_device ON wish_guest (device);

-- Likes and dislikes of listeners and of people with an account.
CREATE TABLE rating (
    track INTEGER NOT NULL REFERENCES track (id) ON DELETE CASCADE,
    -- An account, or a listener in a form that does not tell what else they rated.
    voter TEXT NOT NULL,
    likes INTEGER NOT NULL,
    ip TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (track, voter)
) WITHOUT ROWID;
CREATE INDEX rating_voter ON rating (voter);
CREATE INDEX rating_ip ON rating (ip, created_at);

-- The order in which downloads start. `position` stays what it is, because it can be in file names.
ALTER TABLE download_batch ADD COLUMN rank INTEGER NOT NULL DEFAULT 0;
UPDATE download_batch SET rank = id;
ALTER TABLE download ADD COLUMN rank INTEGER NOT NULL DEFAULT 0;
UPDATE download SET rank = position;
