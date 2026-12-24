-- Document grants that are lower than the role their user inherits on the document.
-- Such a grant used to lower access. Since the strongest access wins it no longer
-- does, so each user listed here has inherited_role again.
--
-- Read-only, and without titles or contents. Run it before that release, for example
--   psql -f db/reports/grants_below_inherited_role.sql
--
-- inherited_from  'creator': a private document of the user's own
--                 'place': the workspace or the teamspace of the document
-- may_be_link     the document has a link with the same permission from before the
--                 grant, so the grant may come from opening it (before 0022) and not
--                 from an owner who wanted to restrict the user

BEGIN TRANSACTION READ ONLY;

WITH ranks (role, rank) AS (
    VALUES ('viewer', 1), ('commenter', 2), ('annotator', 3), ('editor', 4), ('owner', 5)
),
inherited AS (
    SELECT d.id, d.workspace_id, g.user_id, 'owner' AS role, 'creator' AS origin
    FROM document_grants g
    JOIN documents d ON d.id = g.document_id AND d.created_by = g.user_id
    WHERE d.teamspace_id IS NULL
    UNION ALL
    SELECT d.id, d.workspace_id, g.user_id, m.role, 'place'
    FROM document_grants g
    JOIN documents d ON d.id = g.document_id AND d.teamspace_id IS NOT NULL
    JOIN workspace_memberships m
        ON m.workspace_id = d.workspace_id AND m.user_id = g.user_id
    UNION ALL
    SELECT d.id, d.workspace_id, g.user_id, m.role, 'place'
    FROM document_grants g
    JOIN documents d ON d.id = g.document_id
    JOIN teamspace_memberships m
        ON m.teamspace_id = d.teamspace_id AND m.user_id = g.user_id
),
strongest AS (
    SELECT DISTINCT ON (i.id, i.user_id) i.*, r.rank
    FROM inherited i
    JOIN ranks r USING (role)
    ORDER BY i.id, i.user_id, r.rank DESC
)
SELECT s.workspace_id,
       s.id AS document_id,
       s.user_id,
       g.role AS granted_role,
       s.role AS inherited_role,
       s.origin AS inherited_from,
       EXISTS (
           SELECT 1 FROM share_links l
           WHERE l.document_id = s.id
             AND l.created_at <= g.granted_at
             AND g.role = CASE l.permission
                              WHEN 'view' THEN 'viewer'
                              WHEN 'comment' THEN 'commenter'
                              ELSE 'editor'
                          END
       ) AS may_be_link,
       d.trashed,
       g.granted_at
FROM strongest s
JOIN document_grants g ON g.document_id = s.id AND g.user_id = s.user_id
JOIN documents d ON d.id = s.id
JOIN ranks r ON r.role = g.role
WHERE r.rank < s.rank
ORDER BY s.workspace_id, s.id, s.user_id;

COMMIT;
