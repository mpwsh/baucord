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
