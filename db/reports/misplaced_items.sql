-- Documents and folders that do not fit the folder they are in, and folders nested
-- too deep. They come from before places were checked. They keep working and are not
-- repaired by a migration, because that would change who has access.
--
-- Read-only, and without titles or contents. It runs before and after migration
-- 0025, for example
--   psql -f db/reports/misplaced_items.sql
--
-- problem  'other_workspace': the folder is in another workspace
--          'other_teamspace': one of them is in another teamspace, or in none
--          'other_owner':     both are private, but of different people
--          'too_deep':        below level 10, or in a cycle (level 64)

BEGIN TRANSACTION READ ONLY;

WITH RECURSIVE owned_folders AS (
    -- Through jsonb, because the column is not there before migration 0025.
    SELECT f.id, f.workspace_id, f.teamspace_id, f.parent_folder_id,
           COALESCE(to_jsonb(f) ->> 'owner_id', f.created_by) AS owner_id
    FROM folders f
),
items AS (
    SELECT 'document' AS item, d.id, d.workspace_id, d.teamspace_id, d.folder_id,
           COALESCE(to_jsonb(d) ->> 'owner_id', d.created_by) AS owner_id
    FROM documents d
    WHERE d.folder_id IS NOT NULL
    UNION ALL
    SELECT 'folder', f.id, f.workspace_id, f.teamspace_id, f.parent_folder_id, f.owner_id
    FROM owned_folders f
    WHERE f.parent_folder_id IS NOT NULL
),
compared AS (
    SELECT CASE
               WHEN i.workspace_id <> f.workspace_id THEN 'other_workspace'
               WHEN i.teamspace_id IS DISTINCT FROM f.teamspace_id THEN 'other_teamspace'
               WHEN i.teamspace_id IS NULL AND i.owner_id <> f.owner_id THEN 'other_owner'
           END AS problem,
           i.*,
           f.teamspace_id AS folder_teamspace_id,
           f.owner_id AS folder_owner_id
    FROM items i
    JOIN owned_folders f ON f.id = i.folder_id
),
above (id, next, level) AS (
    SELECT id, parent_folder_id, 1 FROM owned_folders
    UNION ALL
    SELECT a.id, f.parent_folder_id, a.level + 1
    FROM above a
    JOIN owned_folders f ON f.id = a.next
    WHERE a.level < 64
),
levels AS (
    SELECT id, max(level) AS level FROM above GROUP BY id
)
SELECT problem, item, id, workspace_id, teamspace_id, owner_id,
       folder_id, folder_teamspace_id, folder_owner_id, NULL::int AS level
FROM compared
WHERE problem IS NOT NULL
UNION ALL
SELECT 'too_deep', 'folder', f.id, f.workspace_id, f.teamspace_id, f.owner_id,
       f.parent_folder_id, NULL, NULL, l.level
FROM levels l
JOIN owned_folders f USING (id)
WHERE l.level > 10
ORDER BY 1, 4, 3;

COMMIT;
