# Design: share-folders-and-documents

## Context

`AccessControl` decides every document access. A document in a teamspace gives
the stronger of the workspace and teamspace role; a document without one belongs
to its creator; a document grant replaces both. `fix-sharing-access` adds a term:
the strongest link the caller opened and that is still usable.

Facts that shape this design:

- Folders carry a teamspace or are private to their creator. They have no grants
  and cannot be moved.
- Since `fix-sharing-access`, moving a document to another container needs a role
  that is not from a link or grant, and Editor on a target in the same workspace.
  `move_to` does not check access to the new parent document. Creating a
  sub-document does not check its parent either.
- `move_to_private` hands the document to its creator, whoever moves it.
- Before pull request 1, `AccessControl::visible` asked up to four queries per
  document. The folder list asks up to two per folder.
- Block text is a plain string in `data.text`, replaced as a whole, so a CRDT
  relative position cannot point into it.
- The directory lists members by page and filters by email only. It has no
  lookup by id.
- Files are served by workspace role, so a person with only a document share sees
  broken images.
- The editor learns that it is read-only after the server refuses its first
  update, and `ArcheProvider` sends its state as soon as it connects.

## Goals / Non-Goals

**Goals**

- One rule for access, evaluated in one place, for one object or many.
- Rules a relationship graph can express: access is only ever added.
- Removing a grant takes effect at the next check, and for open editors within
  the 20 s tick of `fix-sharing-access`.

**Non-Goals**: see the proposal.

## Decisions

### D-1: Levels are roles

| Shown | Role | Adds |
| --- | --- | --- |
| Read | `viewer` | open, export, see comments and annotations |
| Comment | `commenter` | add and resolve comments |
| Annotate | `annotator` (new) | highlights and notes on selected text |
| Write | `editor` | change content, title and place |
| Owner | `owner` | share, see who has access, manage links |

`Role` stays one ordered enum, so `require(role)` keeps working. Migration 0023
widens the role check of `workspace_memberships`, `teamspace_memberships` and
`document_grants`, so the same value is valid wherever a role is accepted.

Older code returns an internal error for an unknown stored role. The version that
reads `annotator` is therefore deployed before the interface offers it (tasks,
pull request 1 before 9). To go back past it, set those rows to `commenter` first.

### D-2: The strongest access wins

For a document in the caller's organization:

```
role = strongest of
  the workspace and teamspace role      when the item is in a teamspace
  owner                                 when it is private and the caller owns it
  the caller's grants on the folders above it
  owner                                 when the caller owns a private folder above it
  the caller's grant on the document
  the caller's usable opened links
```

A folder follows the same rule without the last two terms. For a document of
another organization only the document grant counts: folder grants, inheritance
and links never cross organizations. Openings that people outside stored before
links were limited stay in the table and give nothing.

This ends document grants that lower a role. Reasons: with folder grants, "the
document grant replaces" would let a Read share on one document take away the
Write that a folder gave later; a person cannot predict it; and Pyloros has no
denials, so the rule could not move there.

*Alternatives.* Keep the override only for existing rows: two rules forever, and
still not expressible. Add a "restricted" flag that cuts inheritance: possible
later, as a document with no container and only direct grants, which is what a
private document already is.

**Effect on existing data.** Some people gain access on release. Before it, an
operator runs the read-only report of task 2.1
(`db/reports/grants_below_inherited_role.sql`) that lists each grant lower than
the inherited role. Rows of two kinds are expected: deliberate restrictions, whose
owner should move the document to a private folder, and leftovers of links opened
before 0022, which are harmless. Creators who became viewers of their own private
document by opening its link get Owner back.

### D-3: A private item has an owner, stored in `owner_id`

Today "private" means `created_by = caller`. In a shared private folder that would
make whoever creates a document there its owner: the folder's owner could neither
see it nor remove that person's access.

Migration 0025 adds `documents.owner_id` and `folders.owner_id`, filled from
`created_by`. The column is nullable and read as
`COALESCE(owner_id, created_by)`, so the previous version can still insert rows.
`owner_id` counts only while the item has no teamspace.

- Created or placed in a private folder: the folder's owner becomes the owner.
- Moved to the caller's private space: the caller becomes the owner (who may do
  this is in D-4).
- Moved to a teamspace: the column is kept but not used, and answers give
  `owner_id` as null.
- Below a private document: the owner of that document. Someone who only holds an
  owner grant on the parent therefore creates a document that they cannot open.

This matches teamspaces, where creating a document does not make its creator an
owner, and it survives deletion of the folder: the trashed documents keep their
owner, although `folder_id` becomes null.

`created_by` stays as authorship. *Alternative*: derive the owner from the topmost
folder. Rejected, since deleting the folder would hand the documents back to
people who had lost access.

### D-4: Creating and moving

A document takes the container (teamspace, folder, owner) of the place it is
created in or moved to, and its sub-documents move with it. So "everything inside
the folder" needs only the document's own `folder_id`, never the chain of parent
documents, which can be 50 long.

| Action | Needs |
| --- | --- |
| Create in a folder, or a sub-folder | Write on the folder |
| Create a sub-document | Write on the parent; Owner when the parent is private and in no folder |
| Create in the private space or a teamspace | as today (workspace editor; teamspace editor) |
| Move within one teamspace, or within folders of one owner | Write on the item, on the container it leaves and on the one it enters. Owner on the item replaces the first two |
| Move to another teamspace, another owner's folder or the private space | Owner on the item, and Write on the destination |
| Delete a folder | Write on what contains it, or Owner on it |
| Purge a document | Write on its container, or Owner on it |

Write on one document alone therefore never lets anyone take it away from the
others. Owner is needed to leave the scope because the move ends access for people
who had it through that scope, and can make the caller the owner.

- Moving to the private space needs a role in the workspace, Read at least. That
  space belongs to the caller, and without a role they could not list it.
- `POST /documents/{id}/move` below a new parent takes the document to the
  container of that parent. Sorting among the same siblings, or detaching from the
  parent, keeps its container and follows the first rule for moves.
- `location` keeps the parent link.
- A `teamspace_id` or `folder_id` that does not match the parent, or a
  `teamspace_id` that does not match the folder, is 422. Leaving them out is enough.
- Source and destination must be in the same workspace: 422 otherwise. A
  destination the caller cannot read answers 404.
- Direct grants and links stay on the moved item. Inherited access is replaced by
  that of the new place. The web app asks for confirmation when that changes who has
  access: "People who have access only through X will lose it; people with access to
  Y will get it." When the private item of someone else changes its owner or goes to a
  teamspace, it says that the present owner loses it. Between folders of one teamspace or owner it compares whom they are
  shared with. Only owners may read that, so anyone else is always asked.
- A person who moves a private document into someone else's private folder gives
  the document to that owner. The same dialog says so.
- An owner grant on a single document gives the right to move it out. That is what
  Owner means.
- Sub-documents of the moved document that are in another container already stay
  there, and keep their parent link.
- Purging a document stops at sub-documents that are in another container by then.
  They stay, live or trashed as they are, and become top-level documents there. Right
  to purge comes from the container of the purged document, so it does not reach them.
- The move, its sub-documents and the depth check run in one transaction that
  compares both ends with what was authorized (409 when they changed) and first
  locks the workspace row, so that two concurrent moves cannot create a cycle or
  exceed the limit. This needs one repository method
  (`FolderRepository::relocate`, `DocumentRepository::relocate`); the port has no
  transactions of its own.
- Everything else that depends on a place takes the same lock and compares the stored
  row with what was authorized, answering 409 when it changed: creating in a folder or
  below a document, trashing, restoring and purging a document, deleting a folder. A
  new item can therefore not stay behind in a place that someone else moved away.
- A change of title or properties stores only those, never the place. It needs no lock
  and cannot undo a move that ran after the document was read.

**Existing rows.** Migration 0025 sets `folder_id` on a sub-document when it is
null, the parent has a folder that fits it, and both are in the same teamspace, or
are private and have the same owner. No folder grant exists yet, so nobody's access
changes. All other mismatches
(a document whose teamspace differs from its folder's, or that sits in the private
folder of someone else) are left alone and listed by the report of task 3.1
(`db/reports/misplaced_items.sql`). When a folder moves, such items inside it keep
their teamspace or owner, because the mover may not even see them.

### D-5: Nesting limit

Folders nest at most 10 deep (a top-level folder is level 1). Pyloros follows 16
relationships. The longest path is document, 10 folders, teamspace, workspace and
person, which is 13 steps; 14 folders would be the hard maximum, and the rest is
room for one more kind of container. Creating or moving beyond the limit answers
422. Deeper folders that exist already keep working, cannot grow, and are listed
by the report. Reading walks at most 64 levels, so a damaged row cannot loop.

### D-6: Folder grants

```sql
CREATE TABLE folder_grants (
    folder_id  TEXT NOT NULL REFERENCES folders (id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL,
    role       TEXT NOT NULL CHECK (role IN ('owner','editor','annotator','commenter','viewer')),
    granted_by TEXT NOT NULL,
    granted_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (folder_id, user_id)
);
CREATE INDEX folder_grants_by_user ON folder_grants (user_id);
```

Only an owner shares or sees who has access, as for documents. The private owner
is not a grant and cannot be removed. Removing someone's grant leaves what they
have by other ways, so the dialog must show it: `GET .../access` lists people with
access and where it comes from.

Rules that follow from this:

- Folders are found in the caller's organization only, so a grant ends when a person
  changes organization, and never reaches a document of another one.
- Owning a private folder gives Owner on everything inside, also on items of others
  that were misplaced there before 0025. The report of task 3.1 lists them.
- A grant on a folder in a teamspace adds to the roles of that teamspace, like a
  document grant.
- An owner cannot lower their own grant. Another owner can.
- The access list shows what is stored: members of the workspace and teamspace when
  the item is in one, grants, private owners and usable opened links. It cannot tell
  who has left the organization meanwhile, or opened a link from another one, so such
  a person can be listed although the source gives them nothing. Only a direct grant
  works from another organization.
- `GET /documents/{id}/access` finds documents of the caller's organization only. An
  owner from outside, who holds a grant from earlier, gets 404 and does not learn who
  works there.

A document share covers that document and not its sub-documents, which is how
document grants and links work today. To share a tree, share a folder.

### D-7: Invitations are verified by the server

`fix-sharing-access` already verifies people who get a first role on a document,
workspace or teamspace (`OrgDirectoryUseCases::require_colleague`, over the paged
list). What is left is in the tasks: raising a role, the memory of members, the
page limit, and an organization that the directory does not know.

`Directory` gets `find_member(org_id, user_id) -> Option<DirectoryUser>`.

- Found and active: the grant is stored.
- Not found or inactive: 422, "not a member of this organization". The answer is
  the same for an unknown id, so it cannot be used to probe accounts.
- The directory is unreachable, refuses the service token or is not configured:
  503 `UpstreamUnavailable`, nothing stored. The other choice, accepting the id and
  checking later, would break the rule that outsiders cannot be invited exactly
  when nobody can tell.
- A personal account without an organization: 422, since it has nobody to invite.

The check applies when a person gets access or a higher role than the stored one.
Lowering and removing never need the directory, so access can be cut during an
outage.

The upstream has no lookup by id, so the adapter pages through active members,
200 at a time, up to 5,000. Past that it answers 503 rather than "not a member".
Members seen in any directory answer, including the search the picker just made,
are remembered for 60 s, so an invitation normally costs no extra request. Only
members are remembered, never absence. An `id` filter upstream can replace the
paging later without changing the port. An HTTP 404 for the organization, which
the adapter used to read as an empty list, counts as unavailable, also for the
listing of users, and so does an answer without a list of members.

The check asks for the organization of the caller. An owner of another
organization, who holds a direct grant from earlier, can therefore give nobody more
access: the colleagues of that owner are outsiders to the document. Their own grant
is not touched.

It covers folder and document grants, and also workspace invites and teamspace
members: checking only the first two would leave the larger doors open.

Existing grants to people outside the organization stay valid and visible to the
owner. Someone who leaves the organization signs in with another tenant, so
workspace, teamspace and folder access stop; a document grant stays until the
owner removes it, as today.

### D-8: The client knows the level before the first edit

- `GET /documents/{id}` and `GET /folders/{id}` return `role`. Other answers with
  a document do not, so a client keeps the role it has read when it renames or
  moves the document.
- The live connection sends a text message `{"type":"access","role":"viewer"}`
  before the first document state, and again when the periodic check finds another
  role. The check also sends it after a refused edit, even if the role is the one
  from before, because the client is read-only until it is told a role. Losing
  Read closes the connection as today. Clients ignore text messages they do not
  know, so a client from before this change keeps working.
- The page starts with the role of the document response, and the `access` messages
  replace it. The web provider sends local state only after an `access` message of
  `editor` or above. If none came before the first state, the document's role
  decides. A server from before this change gives neither, and the page stays
  read-only, so the web app is not deployed with an API older than itself.
- Until the role is known, and below `editor`, nothing in the page is editable:
  title, text, gutter, "Add a block", drag, paste, slash menu, and no empty
  paragraph is added to an empty document. The same holds for what writes to the
  document from beside it: inserting from the agent panel, restoring a version.
- Whiteboards, drawings and databases write to the document as they open. For
  someone who may not edit they get a copy that follows the document and is never
  sent, and blocks open again when the level changes.
- Edits made offline by someone who lost Write are not sent. They stay on screen
  with a notice and a "Copy text" action, and are dropped on reload. To find them,
  the provider compares its document with the state the server sends on connecting,
  because edits written to a connection that was already dead look sent. The same
  notice covers edits refused before the new role was told. If Write comes back
  while the page is still open, the edits are sent.
- When Read is lost the page closes the document and says so. Only with edits that
  were not saved does it stay on screen, so that they can be copied.
- Someone who lost all access gets no state to compare with. The server sends every
  stored update to all clients, also to the one it came from, so the provider keeps
  the last local update until it comes back. If access ends before that, the notice
  is shown.
- An empty document gets its paragraph after the first state of the current
  connection, because after a reconnect the local copy may be old.
- A title that could not be saved stays in the field, and leaving the field tries
  again. Only a refusal puts the old title back.
- When the token cannot be refreshed because the server cannot be reached, the
  session is kept and the connection is tried again. Only a refused refresh ends it.

The server check on every update stays. The client state is only for display.

### D-9: Annotations

```sql
CREATE TABLE annotations (
    id          TEXT PRIMARY KEY,
    document_id TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    author_id   TEXT NOT NULL,
    anchor      JSONB NOT NULL,
    colour      TEXT NOT NULL CHECK (colour IN ('yellow','green','blue','pink')),
    note        TEXT,
    created_at  TIMESTAMPTZ NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL
);
CREATE INDEX annotations_document_idx ON annotations (document_id, created_at, id);
```

An annotation is a highlight, with an optional note. Everyone who can read the
document sees it, like comments. Annotators and above create; the author changes
their own while still an annotator; the author or an owner deletes. An author who
can only read by now may still delete. Discussion stays in comments, so notes have
no replies.

**Anchor**

```json
{"block_id": "b1", "start": 12, "end": 27,
 "quote": "selected source", "prefix": "up to 32 before", "suffix": "up to 32 after"}
```

Offsets count Unicode code points of `data.text`, the stored source with its inline
markup, so Rust and the browser agree. A selection lies in one block and holds 1
to 1,000 characters.

On creation the server reads the block. The quote must be there: if it occurs
elsewhere in the block than at `start`, the server stores the corrected offsets; if it does not occur, or the block is gone or has no text, it answers 409
and the client selects again. Among several occurrences it takes the one whose
surroundings match prefix and suffix best, then the nearest, then the first. The one
at `start` gets no preference, since inserted text can bring another one there. When
the surroundings fit two equally well, as within "go go go", the server cannot tell
which was meant. Prefix and suffix may be left out of a request. The server stores the
surroundings that the text has at that moment, not those that were sent. An `end`
that is not `start` plus the length of the quote is 422, which catches clients that
count UTF-16 units. Attaching an annotation to a new selection makes the same
checks.

**Finding the text again.** The client resolves anchors whenever blocks change:

1. The quote in the block, choosing the occurrence whose surroundings match prefix
   and suffix best, then the nearest. The stored offsets do not win by themselves:
   inserted text can bring another occurrence exactly there.
2. That occurrence counts only when something shows that it is the selected one, as the
   same words can remain elsewhere when the selected ones are gone. Enough is one side
   that matches whole or for 8 characters, but at least 3. With less, it counts when
   the record shows that the words were not repeated nearby, and it holds the whole
   block or the surroundings match as far as the block reaches.
3. Otherwise the text between prefix and suffix in that block, when both are there
   in order and the gap is at most twice the quote's length. Shown as "text
   changed". This keeps a highlight when a word inside it is corrected. An empty
   side stands for the edge of the block. When both are empty the whole block was
   selected and any text would do, so its start and end must agree with at least
   half of the quote.
4. Otherwise the quote in another block, only when the surroundings match as far as
   that block reaches and it is the single match. This covers splitting and joining
   paragraphs. When fewer than 3 characters match on both sides, as for a heading that
   was highlighted whole, the words prove little: then the old block must be empty or
   gone, or end where the text was cut off, and nothing new may follow the quote. A
   heading that is deleted while another block ends with the same words still goes there.
5. Otherwise the annotation is detached: listed in the side panel with its quote,
   and never deleted by the system. Its author can attach it to a new selection.

Nothing is written when an anchor resolves differently, so readers cause no writes
and two people never race. The original anchor stays, which also makes undo and
restoring a version re-attach it. Resolution is a pure function with a shared set
of test cases.

*Alternatives.* Marks inside the CRDT need Write. Yjs relative positions need the
text to be `Y.Text`, which would mean converting every document.

**Display.** The highlight is painted over the rendered text through a map from
source offsets to rendered nodes, produced by the inline renderer. It is a
display layer: no change to block data. The map also turns a selection in a
read-only rendered block into source offsets, which today's selection menu cannot.
The CSS Custom Highlight API paints it, so that no element is added to the editable
text. A browser without that API (before Chrome 105, Safari 17.2 and Firefox 140)
still lists the annotations in the side panel. A formula is highlighted as a whole.
A note that is being written stays open where it is when its text goes or comes back.
Only blocks with `data.text` can be annotated, so not code, tables or drawings.

**Live refresh.** After a change the use case publishes a control frame with
`{"type":"annotations_changed"}` on the document's channel, without the note.
Clients then fetch the list again, and also when they connect. Older clients ignore
unknown messages. When the message cannot be published, the change is kept and the
failure is logged: an error would make the client repeat a stored change.

Limits: note 8 KiB, 1,000 annotations per document, colours `yellow`, `green`,
`blue`, `pink`. A blank note is stored as none. The number is counted before the
insert, so requests at the same moment can pass it by a few. Copies, templates and
exports do not carry annotations; purging a document deletes them.

### D-10: One evaluation, for one or many

`AccessControl::document_roles(caller, &[Document]) -> Vec<Option<Role>>` runs at
most five queries for any number of documents, and `document_role` calls it with
one:

1. workspace roles of the caller (`= ANY`)
2. teamspace roles
3. document grants
4. usable opened links
5. folders above the documents' folders, in one recursive query that also returns
   the caller's grants and the private owner

Pull request 1 has the first four; the folders come with their grants. Folders are
only asked for when a document has one. Links are
only asked for where they could add to the role. `folder_roles` uses 1, 2 and 5.

Combining the rows is a pure function in the domain crate, `DocumentAccess::role`,
which the next change also uses to compare answers. It is the only place that says
how a grant and the other sources combine, so D-2 changes that function. Lists,
search, trash, children, links, favourites and shared-with-me use the bulk form.
Loops over `document_role` are removed. The ids go in one array parameter, not in
batches, as batches would make the number of queries grow with the list.

Two things still grow, and neither decides access: full-text search and backlinks
read the content of each document they look into, and shared-with-me asks once per
level of parent documents.

Measured for `document_roles` with a release build, a local PostgreSQL 200 times
each, 50,000 folders in chains of 10 and a grant on the outermost (median, 95th
percentile):

| Documents | In no folder | All in one folder, 10 deep | Each in its own chain of 10 |
|---|---|---|---|
| 1 | 0.1 ms, 0.2 ms | 0.4 ms, 0.5 ms | |
| 500 | 0.3 ms, 0.4 ms | 0.5 ms, 0.7 ms | 21 ms, 26 ms |

The last case reads 5,000 folders. A list from few folders costs little more than one
from none.

Title search across workspaces asks for candidates in batches until the page is
full or 1,000 candidates were looked at, so hidden matches do not leave a page
short. The searches within a workspace, full-text included, already load all its
documents, so they decide access for all of them at once and need no such limit.

### D-11: Files of a document

`GET /documents/{id}/files/{file_id}` needs Read on the document, and that its
stored blocks refer to that file; otherwise 404. `POST /documents/{id}/files`
needs Write on the document and stores the file in its workspace. The workspace
endpoints stay. The web app loads and uploads through the document, translating
the stored workspace address, so existing documents need no rewrite. When the
document does not serve a file, the web app tries the stored address, which helps
members of the workspace with content that came from another one. An image that was
just added is asked for again after a moment, because its block may not be stored yet.

Someone with Write could add a reference to a file of the workspace whose id they
know. Ids are random and only seen by people who could open the file, so this is
accepted. The check reads the blocks, so a reference that was found is kept for 30 s
per document and file. That it is missing is not kept, since the block of an image
that was just uploaded may be stored a moment later. Access to the document is
checked on every request.

### D-12: What a person with only a share sees

- "Shared with me" lists shared folders (topmost ones only) and documents with a
  direct share or usable link. A document reached through a shared folder is found
  in that folder and not listed twice.
- `/share/{id}` opens a link and goes to its document. Someone who is not signed in
  does that first and comes back; only addresses of the app itself are accepted for that.
- The breadcrumb leaves out everything the caller cannot read: the workspace without
  a role in it, the teamspace, folders above a shared one, and parent documents.
- A mention notifies a person of the document's organization who can read the
  document, whatever gives them access.
- Pages of a workspace where the caller has no role show the shared items, and leave
  out what needs a role: creating, search, chat, collections, private space, trash.
  No answer of the API tells the caller's role in a workspace, so the web app asks
  for the tree and takes a 403 as having none.
- The private space lists only what the caller owns. A private item of someone else
  that is shared with them is found under "Shared with me".
  It lists documents below a parent in another container too, since nothing else would
  show them; the web app puts them at the top.
- Folders inside a shared folder of the open workspace come with the folder list. Of
  another workspace they are read level by level as the folders are opened.
- Workspace search, chat and the knowledge base keep needing a workspace role.

## HTTP contract

All paths start with `/api/v1`. Errors keep the form `{"error","detail"}`: 401, 403
`NotAuthorized`, 404 `NotFound`, 409 `Conflict`, 422 `ValidationFailed`, 503
`UpstreamUnavailable`. An item the caller cannot read answers as today for
documents. `role` is one of `viewer`, `commenter`, `annotator`, `editor`, `owner`.

| Request | Needs | Answer |
| --- | --- | --- |
| `GET /folders/{id}` | Read | 200 folder with `role`, `owner_id` |
| `GET /folders/{id}/folders` | Read | 200 `[folder with role]`, direct children |
| `GET /workspaces/{id}/folders` | signed in | as today, with `role` |
| `GET /folders/{id}/documents` | Read | as today |
| `GET /folders/{id}/grants` | Owner | 200 `[{user_id, role, granted_by, granted_at}]`, oldest first |
| `POST /folders/{id}/grants` `{user_id, role}` | Owner | 201 grant; repeating changes the role; 422 not a member; 503 directory |
| `DELETE /folders/{id}/grants/{user_id}` | Owner | 204; 404 when there is none |
| `GET /folders/{id}/access`, `GET /documents/{id}/access` | Owner | 200 `[{user_id, role, sources: [{kind, id, name, role}]}]` |
| `POST /folders/{id}/location` `{parent_folder_id?, teamspace_id?}` | D-4 | 200 folder; neither field: private space; both: 422 |
| `POST /documents/{id}/location` `{folder_id?, teamspace_id?}` | D-4 | as today, with the new checks |
| `POST /documents` with `folder_id` | D-4 | 201 document; a `teamspace_id` that differs from the folder's: 422 |
| `POST /documents/{id}/grants` | Owner | as today, plus 422 not a member and 503 directory |
| `GET /documents/{id}` | Read | adds `role`, `owner_id` |
| `GET /shared/folders` | signed in | 200 `[folder with role]` |
| `GET /documents/{id}/files/{file_id}` | Read | 200 bytes; 404 |
| `POST /documents/{id}/files` | Write | 201, as the workspace upload |
| `GET /documents/{id}/annotations` | Read | 200 `[annotation]`, oldest first |
| `POST /documents/{id}/annotations` `{anchor, colour, note?}` | Annotate | 201; 409 quote not found; 422 limits |
| `PATCH /documents/{id}/annotations/{aid}` `{colour?, note?, anchor?}` | author with Annotate | 200; `note: null` clears it |
| `DELETE /documents/{id}/annotations/{aid}` | author, or Owner | 204 |

`sources.kind` is `workspace`, `teamspace`, `folder`, `document`, `private_owner`
or `link`. `name` is null when the caller cannot read that source. The folder
object is today's plus `owner_id`, and `role` where stated. Every document and
folder answer has `owner_id`, null for items in a teamspace. Lists of folders carry
`role`, because a folder inside a shared one can have a stronger share of its own.
Lists of documents do not.

An annotation is `{id, document_id, author_id, anchor, colour, note, created_at,
updated_at}`.

## Risks / Trade-offs

- [People gain access when lowering ends] → report first, and a separate pull
  request that needs the product owner's agreement.
- [Directory outage blocks new shares] → accepted as the meaning of "cannot be
  invited"; removing and lowering still work.
- [Moving out of a teamspace now needs Owner, where Editor was enough] → product
  owner decision; it can be relaxed for teamspaces alone.
- [A heavily rewritten paragraph detaches annotations] → visible with their quote,
  and attachable by hand.
- [Widening role checks locks three small tables for a moment] → `NOT VALID` then
  `VALIDATE` is not needed at this size; check row counts first.
- [The recursive query on every check] → indexed by primary key, at most 10 steps;
  measured in D-10.

## Migration Plan

1. `0023_annotator_role.sql`, `0024_annotations.sql`, `0025_item_owners.sql`,
   `0026_folder_grants.sql`, each with the pull request that needs it. Renumber if
   others land first.
2. Each step can be rolled back by deploying the previous version; columns and
   tables stay unused. Two exceptions: `annotator` rows (D-1), and the previous
   version ignores `folder_grants`, so people lose shared folders until the new
   version is back. The previous version also judges private items by `created_by`,
   so going back past 0025 needs the step in `docs/deployment.md` first.
3. Going back to the retired Python backend ends with the first migration after
   0021, as `docs/deployment.md` says.

## Open Questions

Decided by the product owner on 2026-12-24:

- Decision 1: the strongest access always wins (D-2).
- Decision 2: only an owner of an item may move it out of a shared folder or a
  teamspace (the table of moves above).
- Share links open only for people of the document's organization.

Open:

- Decision 3: what happens to people outside the organization who already hold a
  direct grant, among them those who opened a link before migration 0022.
