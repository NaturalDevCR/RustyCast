-- Keep the fast map intact when switching models or undoing a correction.
ALTER TABLE track_structure ADD COLUMN marks TEXT NOT NULL DEFAULT '[]';
ALTER TABLE track_structure ADD COLUMN model TEXT;
ALTER TABLE track_structure ADD COLUMN active INTEGER NOT NULL DEFAULT 0;
ALTER TABLE track_structure ADD COLUMN edited TEXT;
ALTER TABLE track_structure ADD COLUMN identity BLOB;
UPDATE track_structure SET identity=(SELECT content_hash FROM track WHERE id=track_structure.track);
