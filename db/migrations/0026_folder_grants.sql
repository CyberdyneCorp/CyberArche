-- 0026_folder_grants: a role on a folder and everything inside it, at any depth.
-- Access is read from the folders above an item, so nothing is copied to them.
-- Older versions ignore the table; see docs/deployment.md for going back.
--
-- No tenant_id/RLS: like document_grants, they are read through their folder.

BEGIN;

CREATE TABLE folder_grants (
    folder_id   TEXT NOT NULL REFERENCES folders (id) ON DELETE CASCADE,
    user_id     TEXT NOT NULL,
    role        TEXT NOT NULL
                CHECK (role IN ('owner', 'editor', 'annotator', 'commenter', 'viewer')),
    granted_by  TEXT NOT NULL,
    granted_at  TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (folder_id, user_id)
);
CREATE INDEX folder_grants_by_user ON folder_grants (user_id);

COMMIT;
