-- 0027_access_changes: which objects had their access changed, so that a relay can
-- bring the relationships in Pyloros in line with the rows here
-- (openspec/changes/pyloros-permissions, design D-3).
--
-- Triggers queue the changes, because cascading deletes remove grants that no
-- application code sees. They are the only triggers in this database. Without a relay
-- the queue holds at most one row per object. Older versions keep working; see
-- docs/deployment.md for going back.
--
-- No tenant_id/RLS: only the relay and operators read these tables, for all tenants.

BEGIN;

CREATE TABLE access_changes (
    object_type  TEXT NOT NULL,
    object_id    TEXT NOT NULL,
    -- Tells whether the object changed again during a delivery.
    version      BIGINT NOT NULL DEFAULT 1,
    -- 0 for a change of access, 1 for an object that is only looked at again.
    priority     SMALLINT NOT NULL DEFAULT 0,
    -- Since when the oldest change that is not delivered waits.
    changed_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    lease_until  TIMESTAMPTZ,
    lease_token  TEXT,
    attempts     INTEGER NOT NULL DEFAULT 0,
    retry_at     TIMESTAMPTZ,
    last_error   TEXT,
    PRIMARY KEY (object_type, object_id)
);
CREATE INDEX access_changes_order ON access_changes (priority, changed_at);

-- The relationships that Pyloros may have for an object. An object without a row is
-- looked up there.
CREATE TABLE access_delivered (
    object_type    TEXT NOT NULL,
    object_id      TEXT NOT NULL,
    relationships  JSONB NOT NULL,
    -- False from before a delivery until its end: Pyloros has no others, but may lack
    -- some of these.
    is_confirmed   BOOLEAN NOT NULL,
    PRIMARY KEY (object_type, object_id)
);

CREATE FUNCTION queue_access_changes(kind TEXT, ids TEXT[]) RETURNS void
LANGUAGE sql AS $$
    INSERT INTO access_changes (object_type, object_id)
    SELECT DISTINCT kind, id FROM unnest(ids) AS id WHERE id IS NOT NULL ORDER BY id
    ON CONFLICT (object_type, object_id) DO UPDATE SET
        version = access_changes.version + 1,
        priority = 0,
        changed_at = CASE access_changes.priority
            WHEN 0 THEN access_changes.changed_at ELSE now() END,
        retry_at = NULL;
$$;

-- Arguments: the type of the object, and the column with its id.
CREATE FUNCTION queue_access_of_row() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM queue_access_changes(TG_ARGV[0], ARRAY[
        to_jsonb(OLD) ->> TG_ARGV[1],
        to_jsonb(NEW) ->> TG_ARGV[1]
    ]);
    RETURN NULL;
END;
$$;

-- A document has its teamspace as a second parent while its folder is in another one.
CREATE FUNCTION queue_access_in_folder() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM queue_access_changes('document', ARRAY(
        SELECT id FROM documents
        WHERE folder_id = NEW.id AND teamspace_id IN (OLD.teamspace_id, NEW.teamspace_id)
    ));
    RETURN NULL;
END;
$$;

CREATE TRIGGER queue_access AFTER INSERT OR UPDATE OR DELETE ON workspace_memberships
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('workspace', 'workspace_id');
CREATE TRIGGER queue_access AFTER INSERT OR UPDATE OR DELETE ON teamspace_memberships
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('teamspace', 'teamspace_id');
CREATE TRIGGER queue_access AFTER INSERT OR UPDATE OR DELETE ON folder_grants
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('folder', 'folder_id');
CREATE TRIGGER queue_access AFTER INSERT OR UPDATE OR DELETE ON document_grants
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('document', 'document_id');

CREATE TRIGGER queue_access AFTER INSERT OR DELETE ON teamspaces
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('teamspace', 'id');
CREATE TRIGGER queue_moved_access AFTER UPDATE ON teamspaces
    FOR EACH ROW
    WHEN (OLD.workspace_id IS DISTINCT FROM NEW.workspace_id)
    EXECUTE FUNCTION queue_access_of_row('teamspace', 'id');

CREATE TRIGGER queue_access AFTER INSERT OR DELETE ON folders
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('folder', 'id');
CREATE TRIGGER queue_moved_access AFTER UPDATE ON folders
    FOR EACH ROW
    WHEN ((OLD.parent_folder_id, OLD.teamspace_id, COALESCE(OLD.owner_id, OLD.created_by))
        IS DISTINCT FROM
        (NEW.parent_folder_id, NEW.teamspace_id, COALESCE(NEW.owner_id, NEW.created_by)))
    EXECUTE FUNCTION queue_access_of_row('folder', 'id');
CREATE TRIGGER queue_access_inside AFTER UPDATE ON folders
    FOR EACH ROW
    WHEN (OLD.teamspace_id IS DISTINCT FROM NEW.teamspace_id)
    EXECUTE FUNCTION queue_access_in_folder();

CREATE TRIGGER queue_access AFTER INSERT OR DELETE ON documents
    FOR EACH ROW EXECUTE FUNCTION queue_access_of_row('document', 'id');
CREATE TRIGGER queue_moved_access AFTER UPDATE ON documents
    FOR EACH ROW
    WHEN ((OLD.folder_id, OLD.teamspace_id, COALESCE(OLD.owner_id, OLD.created_by))
        IS DISTINCT FROM
        (NEW.folder_id, NEW.teamspace_id, COALESCE(NEW.owner_id, NEW.created_by)))
    EXECUTE FUNCTION queue_access_of_row('document', 'id');

COMMIT;
