-- Firstcut session database, schema version 4.
--
-- How the folder is batched is saved with the folder, and so is whether the user has answered the
-- first-open prompt (Batch by, Rate with).
--
-- A new database takes the column defaults: Plays, not answered. A database that exists already was
-- culled in bursts and the user never chose otherwise, so it keeps bursts and is not asked.

ALTER TABLE session ADD COLUMN batching_mode TEXT NOT NULL DEFAULT 'plays';
ALTER TABLE session ADD COLUMN setup_done INTEGER NOT NULL DEFAULT 0;

UPDATE session SET batching_mode = 'bursts', setup_done = 1;
