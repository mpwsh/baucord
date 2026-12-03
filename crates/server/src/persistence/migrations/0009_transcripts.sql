-- baucord 1.6.0 schema, migration 9: a recording's transcript.
--
-- The transcriber writes a recording's transcript as three blobs (JSON,
-- text, WebVTT captions) after its WAV; each holds one reference, its
-- row here, and goes with the recording (the retention pass, or the
-- row's deletion). Who may fetch them is the recording's
-- `recording_access`.

CREATE TABLE recording_files (
    rec_id  INTEGER NOT NULL REFERENCES recordings(rec_id) ON DELETE CASCADE,
    blob_id BLOB NOT NULL,
    name    TEXT NOT NULL,                  -- the file name offered on save
    mime    TEXT NOT NULL,
    size    INTEGER NOT NULL,
    PRIMARY KEY (rec_id, blob_id)
);
CREATE INDEX recording_files_blob ON recording_files(blob_id);

-- The `recorder` role on a database first made by 1.5.x. Migration 8
-- inserts it without an id; on a new database `roles` was still empty
-- there, so it took id 1 — the guest role's, which the server then
-- wrote its built-in over: no `recorder` role, and every guest wearing
-- its mic glyph. Three cases, each a no-op in the others:
--   1. a new database, still inside its first run of the migrations:
--      the row sits at id 1 and moves to the first custom id;
--   2. a database made by 1.5.x: the role is added and the guest's
--      glyph cleared;
--   3. a database upgraded from before 1.5 has the role at id 5 or
--      later (or its admin deleted it): nothing changes.
UPDATE roles SET role_id = 5 WHERE role_id = 1 AND builtin = 0 AND name = 'recorder';
INSERT INTO roles (role_id, name, permissions, rank, builtin, icon, color)
SELECT (SELECT MAX(role_id) FROM roles) + 1, 'recorder', 16777216, 5, 0, 'mic', 0
WHERE EXISTS (SELECT 1 FROM roles WHERE role_id = 1 AND builtin = 1 AND icon = 'mic')
  AND NOT EXISTS (SELECT 1 FROM roles WHERE name = 'recorder');
UPDATE roles SET icon = '' WHERE role_id = 1 AND builtin = 1 AND icon = 'mic';

-- The start-up recount of file references looks each file up among the
-- avatars: one scan of `users` per file without this (review 1.6.0, DB-10).
CREATE INDEX IF NOT EXISTS users_avatar ON users(avatar_blob) WHERE avatar_blob IS NOT NULL;
