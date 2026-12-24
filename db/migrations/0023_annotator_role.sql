-- 0023_annotator_role: the role between commenter and editor, wherever a role is
-- stored. Versions before this one fail on rows with it, so going back past it
-- needs the step in docs/deployment.md first.

BEGIN;

ALTER TABLE workspace_memberships
    DROP CONSTRAINT workspace_memberships_role_check,
    ADD CONSTRAINT workspace_memberships_role_check
        CHECK (role IN ('owner', 'editor', 'annotator', 'commenter', 'viewer'));

ALTER TABLE teamspace_memberships
    DROP CONSTRAINT teamspace_memberships_role_check,
    ADD CONSTRAINT teamspace_memberships_role_check
        CHECK (role IN ('owner', 'editor', 'annotator', 'commenter', 'viewer'));

ALTER TABLE document_grants
    DROP CONSTRAINT document_grants_role_check,
    ADD CONSTRAINT document_grants_role_check
        CHECK (role IN ('owner', 'editor', 'annotator', 'commenter', 'viewer'));

COMMIT;
