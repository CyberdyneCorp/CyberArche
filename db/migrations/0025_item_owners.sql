-- 0025_item_owners: whose a private document or folder is. Until now that was its
-- creator. The owner is now stored, so that what others create in a shared private
-- folder belongs to the owner of the folder. created_by stays as authorship.
--
-- Nullable, and read as COALESCE(owner_id, created_by), because versions before
-- this one insert rows without it. Not used while an item is in a teamspace. Going
-- back past this migration needs the step in docs/deployment.md.

BEGIN;

ALTER TABLE documents ADD COLUMN owner_id TEXT;
ALTER TABLE folders ADD COLUMN owner_id TEXT;
UPDATE documents SET owner_id = created_by;
UPDATE folders SET owner_id = created_by;

-- Sub-documents used to stay out of the folder of their parent. They join it where
-- they are open to the same people, in one teamspace or of one owner, so nobody's
-- access changes. The others are left as they are, and so is what does not fit its
-- folder (db/reports/misplaced_items.sql).
WITH RECURSIVE inside (id, folder_id, teamspace_id, owner_id) AS (
    SELECT d.id, d.folder_id, d.teamspace_id, d.owner_id
    FROM documents d
    JOIN folders f ON f.id = d.folder_id
        AND f.teamspace_id IS NOT DISTINCT FROM d.teamspace_id
        AND (d.teamspace_id IS NOT NULL OR f.owner_id = d.owner_id)
    UNION
    SELECT child.id, inside.folder_id, child.teamspace_id, child.owner_id
    FROM documents child
    JOIN inside ON child.parent_id = inside.id
        AND child.teamspace_id IS NOT DISTINCT FROM inside.teamspace_id
        AND (child.teamspace_id IS NOT NULL OR child.owner_id = inside.owner_id)
    WHERE child.folder_id IS NULL
)
UPDATE documents d
SET folder_id = inside.folder_id
FROM inside
WHERE d.id = inside.id AND d.folder_id IS NULL;

COMMIT;
