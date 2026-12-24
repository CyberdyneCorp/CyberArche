-- 0022_share_link_openings: who opened which share link. Access through a link
-- is worked out from this table and the state of the link, so revoking a link or
-- letting it expire ends the access it gave. document_grants keeps only what an
-- owner granted, and what links opened before this migration wrote there.
--
-- No tenant_id/RLS: links work across tenants by design, like document_grants.

BEGIN;

CREATE TABLE share_link_openings (
    share_link_id  TEXT NOT NULL REFERENCES share_links (id) ON DELETE CASCADE,
    document_id    TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    user_id        TEXT NOT NULL,
    opened_at      TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (share_link_id, user_id)
);
-- Serves the check of one document and the list of everything a user opened.
CREATE INDEX share_link_openings_user_idx
    ON share_link_openings (user_id, document_id);

COMMIT;
