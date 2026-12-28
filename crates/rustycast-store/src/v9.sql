-- Rules by which a playlist takes songs on its own, in JSON.
ALTER TABLE playlist ADD COLUMN rules TEXT NOT NULL DEFAULT '[]';
