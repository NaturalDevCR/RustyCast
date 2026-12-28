-- How energetic a song is, from 1 to 10. The first is a correction by hand.
ALTER TABLE track ADD COLUMN energy REAL;
ALTER TABLE track ADD COLUMN auto_energy REAL;
ALTER TABLE track ADD COLUMN auto_energy_start REAL;
ALTER TABLE track ADD COLUMN auto_energy_end REAL;
