# Proposal: fix-sharing-access

## Why

Sharing gives more access than its users ask for, and does not take it back:

1. The Share dialog of a document invites people to the whole workspace.
2. Opening a share link writes an ordinary document grant. Revoking the link, or
   its expiry, leaves that access in place, and grants can be neither listed nor
   removed.
3. The grant that a link writes replaces the role its visitor had. The creator of
   a private document who opens their own `view` link becomes a viewer of it.
4. A live editing connection checks access when it is opened and when the client
   sends an edit. Someone who lost access keeps receiving edits until they
   disconnect.
5. Listing the children of a document or workspace, and listing the trash, return
   documents that the caller cannot open, such as the private ones of others.

## What Changes

- The Share dialog of a document grants a role on that document only.
- The system records who opened which link. A link gives its permission for as
  long as it is usable, on top of the role the visitor has otherwise, on every
  surface.
- Owners can list and remove the grants of a document:
  `GET /api/v1/documents/{document_id}/grants` and
  `DELETE /api/v1/documents/{document_id}/grants/{user_id}`.
- "Shared with me" also lists documents reached through a usable link.
- Live connections check access again with every ping (20 seconds), and end when
  it is lost or cannot be determined.
- Listings of children and of the trash leave out documents the caller may not
  view, and breadcrumbs leave out hidden folders and ancestors. "Shared with me"
  lists shared documents that the workspace tree therefore does not show.
- Moving a document to a folder, a teamspace or the private space needs ownership
  or the editor role through its container, and edit rights on the target. Before,
  an `edit` link was enough to turn into lasting access.
- **BREAKING**: a new role on a document, workspace or teamspace is refused unless
  the directory lists the person as active in the organization, also while the
  directory cannot answer. Entering a user id by hand no longer bypasses it. Owners cannot lower their own role, and can end access to a
  document in the trash.
- Mentions no longer send comments to members who may not view the document.

## Non-goals

- Links keep working across organizations.
- Grants that links wrote earlier cannot be told from those an owner gave. They
  stay, and appear in the list of grants, where an owner can remove them.
- Sharing folders, and permission checks by another service.

## Impact

- **DB**: migration `0022_share_link_openings` adds one table. No existing table
  or row changes.
- **Backend**: `AccessControl::document_role` takes opened links into account, so
  HTTP, live editing and MCP follow the same rule. `ShareLinkRepository` and
  `MembershipRepository` gain methods, covered by the port contract tests.
- **Web**: the Share dialog.
- **Docs**: `docs/deployment.md` says what going back to the Python backend means
  after `0022`.
