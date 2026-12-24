-- 0024_annotations: highlights and notes on selected text, kept beside the
-- document content. The anchor holds the block, the offsets in Unicode code points
-- and the selected text with its surroundings.
--
-- No tenant_id/RLS: like comments, they are read through their document.

BEGIN;

CREATE TABLE annotations (
    id           TEXT PRIMARY KEY,
    document_id  TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    author_id    TEXT NOT NULL,
    anchor       JSONB NOT NULL,
    colour       TEXT NOT NULL CHECK (colour IN ('yellow', 'green', 'blue', 'pink')),
    note         TEXT,
    created_at   TIMESTAMPTZ NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX annotations_document_idx ON annotations (document_id, created_at, id);

COMMIT;
