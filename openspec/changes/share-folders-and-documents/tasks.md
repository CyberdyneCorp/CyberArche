# Tasks: share-folders-and-documents

Each section is one pull request that can ship on its own, in this order. 4 and 5
may be swapped or run in parallel. 8 needs only 1 and 5.

## 1. Pull request: one bulk evaluation and the annotator role (no visible change)

- [x] 1.1 Archive `org-user-directory`, so that its requirements exist in the main specs
- [x] 1.2 Migration 0023: allow `annotator` in the role checks of `workspace_memberships`, `teamspace_memberships` and `document_grants`
- [x] 1.3 Add `Role::Annotator` to the domain, DTOs and `openapi.json`; the web types know it, but no selector offers it
- [x] 1.4 Add the pure combination function to the domain with a table test of every pair of sources
- [x] 1.5 Add the bulk repository methods (roles, grants and links by ids) to port, memory and Postgres, with port-contract tests
- [x] 1.6 Add `AccessControl::document_roles`; make `document_role` and `visible` use it; replace the loops in search, links, children, trash and shared-with-me
- [x] 1.7 Test that the number of queries is the same for 1 and 200 documents
- [x] 1.8 Fill title search pages in batches and decide access for full-text search at once; regression tests with more hidden matches than the page size
- [x] 1.9 Document the rollback step for `annotator` in `docs/deployment.md`

## 2. Pull request: the strongest access wins (decision 1: yes)

- [x] 2.1 Add a read-only SQL report of document grants lower than the inherited role, with workspace, document and user ids; the operator runs it and the product owner sees the result before release
- [x] 2.2 Change the combination function; replace the tests of the override
- [x] 2.3 Regression test: a creator who holds a viewer grant on their own private document is its owner
- [x] 2.4 Share dialog: explain that a lower role here does not reduce access from elsewhere

## 3. Pull request: owners, placement and moves (decision 2: only an owner)

- [x] 3.1 Add a read-only SQL report: documents whose teamspace differs from their folder's, documents and folders inside another person's private folder, folders deeper than 10
- [x] 3.2 Migration 0025: `owner_id` on `documents` and `folders`, filled from `created_by`; `folder_id` of matching sub-documents
- [x] 3.3 Judge private items by owner in documents and folders
- [x] 3.4 `relocate` for documents and folders in one transaction with the workspace lock, sub-documents, cycle and depth checks; port-contract tests including two concurrent moves
- [x] 3.5 Placement rules in one service used by create, `location` and `move`; regression tests for filing into a folder the caller cannot see, into another workspace, and below a parent the caller cannot see
- [x] 3.6 `folder_id` on document creation; the web app creates in one request
- [x] 3.7 `POST /folders/{id}/location` and drag of folders in the sidebar
- [x] 3.8 Show nested folders in the sidebar at any depth
- [x] 3.9 Purge and folder deletion rules
- [x] 3.10 Confirmation in the web app when a move changes who has access
- [x] 3.11 `owner_id` in document and folder responses; update `openapi.json` and docs
- [x] 3.12 After review: title changes, creating, trashing, purging and folder deletion next to a move; purge spares sub-documents that are elsewhere; own private documents below a foreign parent are listed; the confirmation names the loss of the owner

## 4. Pull request: only organization members can be invited (needs decision 3)

Done by `fix-sharing-access`:

- [x] 4.1 Verify people who get a first role on a document, workspace or teamspace, by paging through the directory (`OrgDirectoryUseCases::require_colleague`)
- [x] 4.2 Tests: member, inactive, unknown, more than one page, outage; lowering a role during an outage
- [x] 4.3 State in `docs/deployment.md` that sharing needs the `directory:read` permission

Done in its own pull request:

- [x] 4.9 Share links open only for people of the document's organization, and openings stored for others give nothing

Left:

- [x] 4.4 Verify also when a role is raised; today only a first role is checked
- [x] 4.5 `Directory::find_member` in port, memory and provider, with the 60 s memory of members and the 5,000 limit; use it in `require_colleague`
- [x] 4.6 An organization that the directory answers with 404 counts as unavailable, not as empty
- [x] 4.7 Tests: personal account, refused token, organization not found, not configured, raising a role during an outage
- [x] 4.8 Remove typing a user id from the picker; show "The directory cannot be reached. Try again later."

## 5. Pull request: the editor knows its level

- [x] 5.1 `role` in the answer of `GET /documents/{id}` (`owner_id` comes with section 3, `GET /folders/{id}` with section 6)
- [x] 5.2 `access` message on the live connection, first and on change
- [x] 5.3 Provider: wait for the level before sending; keep offline edits of a person who lost Write
- [x] 5.4 Editor: title, text, gutter, tail, paste, drag, menus and every block honour read-only; no paragraph added to an empty document
- [x] 5.5 Regression tests: a viewer sends no update frame; a viewer cannot type in the title or a block; browser test with two people and a change of role
- [x] 5.6 After review: the role after a refused edit, unsaved edits when all access ends, reconnecting to an empty document, a title that could not be saved, token expiry while offline; tests that blocks and panels follow the role

## 6. Pull request: folder sharing in the backend (needs 2, 3, 4)

- [x] 6.1 Migration 0026: `folder_grants`; repository with contract tests
- [x] 6.2 Folder grants in the folders-above query and in `folder_roles`; the folder list uses the bulk form
- [x] 6.3 Grant endpoints, `access` for folders and documents, `GET /folders/{id}` with `role`, `GET /folders/{id}/folders`, `GET /shared/folders`
- [x] 6.4 Tests: nested folder and document, removal, tenant boundary, sub-document, moved item, trashed item, each level over HTTP, live connection and MCP
- [x] 6.5 Files through a document
- [x] 6.6 Breadcrumb limited to what the caller can read
- [x] 6.7 Mentions notify anyone who can read the document
- [x] 6.8 Measure `document_roles` for 1 and 500 documents, with folders 10 deep; record the numbers in the pull request
- [x] 6.9 After review: `role` in the lists of folders

## 7. Pull request: folder sharing in the web app

- [x] 7.1 Share dialog for a folder or a document with the levels Read, Comment, Annotate, Write, Owner, and people with inherited access
- [x] 7.2 "Share" on folder rows; shared folders under "Shared with me"
- [x] 7.3 Workspace pages for a person without a workspace role
- [x] 7.4 `/share/[id]` page that opens a link and goes to the document, if it still does not exist
- [x] 7.5 Images and uploads through the document
- [x] 7.6 Browser test: share a folder, open a nested document as the other person, remove the share, see the editor close
- [x] 7.7 After review: a nested folder is offered by its own role; tests for returning after sign-in, row pages, uploads and people without a workspace role

## 8. Pull request: annotations in the backend

- [x] 8.1 Migration 0024, domain type with anchor validation in code points, repository with contract tests
- [x] 8.2 Use cases and endpoints with permissions, limits and the quote check
- [x] 8.3 `annotations_changed` message
- [x] 8.4 Tests for each level, author and owner rules, emoji and combining characters, purge
- [x] 8.5 Test that creating an annotation adds nothing to the document's update log
- [x] 8.6 After review: the surroundings decide between occurrences also at the sent offset

## 9. Pull request: annotations in the web app

- [x] 9.1 Pure anchor resolution with cases for typing before, inside and after, repeated text, split, join, block move, deletion, undo and version restore
- [x] 9.2 Map between source offsets and rendered nodes
- [x] 9.3 Highlight layer, selection menu for annotators, note popover, side panel with detached annotations and re-attaching
- [x] 9.4 Offer Annotate in the Share dialog and member settings
- [x] 9.5 Keyboard access and contrast of the four colours in light and dark
- [x] 9.6 Browser test: an annotator highlights without being able to type; an editor changes the paragraph; the highlight stays
- [x] 9.7 After review: repeated words and blocks highlighted as a whole do not move to other text; a note being written survives the loss of its text
