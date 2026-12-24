# Proposal: share-folders-and-documents

## Why

Only single documents can be shared with a person, and only as viewer, commenter
or editor. There is no way to share a folder, no level for marking up a text
without being able to change it, and nothing checks that the invited person
belongs to the organization. Moving a document also ignores who may see the
destination, so sharing a folder on top of today's rules would leak or lose
access.

## What Changes

- Folders and documents can be shared with people at the levels Read, Comment,
  Annotate and Write, each including the previous one, plus Owner. Access to a
  folder covers every folder and document inside it.
- New role `annotator`, between `commenter` and `editor`.
- New highlights and notes on selected text ("annotations"), stored beside the
  document and never in its live content.
- **BREAKING (behaviour)**: the strongest access a person has wins. A document
  grant no longer lowers what a workspace, teamspace or folder gives.
- Invitations only reach active members of the organization, verified by the
  server. When the directory cannot answer, the invitation is refused and nothing
  is stored. **BREAKING**: inviting by typing a user id no longer bypasses the
  directory.
- Creating, filing and moving check the destination, moving out of a shared place
  needs more than Write on the item, and folders can be moved. Folders nest at
  most 10 deep.
- The API and the live connection tell the client the caller's level, and the
  editor is read-only until it knows it.
- Lists are filtered with a fixed number of queries, whatever their length.
- People who only have a share can load the images of a document, see their
  shared folders under "Shared with me" and see a breadcrumb limited to what they
  may open.

## Capabilities

### New Capabilities

- `annotations`: highlights and notes on selected text, their permissions, and
  how they stay attached when the text changes.

### Modified Capabilities

- `permissions-sharing`: levels, combination rule, folder grants, invitations,
  who can see access, shared-with-me, mentions.
- `folders`: sharing, moving and nesting limit; who sees a folder.
- `teamspaces`: teamspace access combined with folder and document grants.
- `document-model`: owner of private items, placement and move rules, breadcrumb.
- `org-directory`: verification of one member, and what an outage blocks.
- `realtime-collaboration`: the caller's level on the connection.
- `block-editor`: editor behaviour below Write.
- `file-uploads`: files of a document for people without a workspace role.

## Non-goals

- Inviting people outside the organization, or by email before they have an
  account.
- Groups as recipients of a share.
- Links to folders, and links with the annotate level. Links to documents keep
  working across organizations.
- Sharing database collections. Their access stays by workspace role.
- Annotations on images, tables, drawings or across several blocks.
- Pyloros. The change `pyloros-permissions` moves the checks there, and every rule
  here is chosen so that it can.

## Impact

- **Database**: additive migrations from 0023: `annotator` in three role checks,
  `owner_id` on `documents` and `folders`, `folder_grants`, `annotations`.
- **Backend**: `authz.rs` (one bulk evaluation used by every caller), folders,
  documents, sharing, realtime, search, links, files, templates, the directory
  port, and a new annotations use case.
- **HTTP**: new folder grant, folder move, access, shared-folder, document file
  and annotation endpoints; `role` in document and folder responses. MCP tools
  keep their shape and follow the same checks.
- **Web**: Share dialog for folders, nested folders and shared folders in the
  sidebar, read-only editor, annotation layer, `/share/[id]` page.
- **Depends on**: the sharing fixes on `fix-sharing-access` (link openings,
  listing and removing grants, live re-check) and archiving `org-user-directory`
  first, because this change replaces a requirement that it adds.
