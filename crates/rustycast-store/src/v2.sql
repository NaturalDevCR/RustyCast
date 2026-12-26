-- How the public page of a station looks.
ALTER TABLE station ADD COLUMN page TEXT NOT NULL DEFAULT '{}';

-- In the database, so that backups contain them.
CREATE TABLE page_image (
    station INTEGER NOT NULL REFERENCES station(id) ON DELETE CASCADE,
    -- background or logo
    kind TEXT NOT NULL,
    mime TEXT NOT NULL,
    data BLOB NOT NULL,
    -- Part of the address, so that browsers notice a new picture.
    version INTEGER NOT NULL,
    PRIMARY KEY (station, kind)
);
