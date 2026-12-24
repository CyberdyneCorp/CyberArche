# document-model Specification (delta)

## MODIFIED Requirements

### Requirement: Soft delete and trash
Deleting a document SHALL move it to a trash state rather than erasing it, and
trashed documents SHALL be restorable until permanently purged. The system
SHALL allow permanently purging a trashed document, which SHALL remove the
document, its descendant documents, and everything they own (CRDT updates,
snapshots, comments, share links, grants, and favourites), and SHALL make them
unrestorable. A descendant that belongs to another teamspace, folder or owner
than the purged document SHALL be kept, without its parent, and so SHALL everything
below it. Purging SHALL be permitted only for a document already in the
trash, and SHALL need `editor` on the teamspace or folder the document belongs to,
or `owner` on the document.

#### Scenario: Trash then restore
- **WHEN** a user deletes a document
- **THEN** the document SHALL be marked trashed and hidden from normal listings
- **AND** the user SHALL be able to restore it to its previous parent

#### Scenario: Purge removes a trashed document permanently
- **GIVEN** a document in the trash
- **WHEN** an editor of its teamspace purges it
- **THEN** the document SHALL no longer appear in any listing, including the trash
- **AND** it SHALL NOT be restorable

#### Scenario: Purge cascades to the document's subtree and owned data
- **GIVEN** a trashed document with a child document, snapshots, and comments
- **WHEN** the document is purged
- **THEN** the child document SHALL also be removed
- **AND** the snapshots and comments SHALL be removed

#### Scenario: Purge spares what was moved elsewhere
- **GIVEN** a trashed teamspace document, and a sub-document that its owner moved to
  their private space
- **WHEN** an editor of the teamspace purges the document
- **THEN** the sub-document SHALL still exist for its owner, at the top of their
  private space

#### Scenario: A live document cannot be purged
- **WHEN** an editor attempts to purge a document that is not in the trash
- **THEN** the system SHALL reject the request
- **AND** the document SHALL be unchanged

#### Scenario: Purge requires edit permission
- **WHEN** a user without the editor role attempts to purge a trashed document
- **THEN** the system SHALL reject the request
- **AND** the document SHALL remain in the trash

#### Scenario: A document share does not allow purging
- **GIVEN** a trashed document and a user whose only access is `editor` on it
- **WHEN** the user purges it
- **THEN** the system SHALL deny the request and keep the document in the trash

### Requirement: Documents may belong to a teamspace
A document SHALL optionally reference a teamspace it belongs to, and SHALL
optionally reference a folder that groups it. A document with no teamspace is
private and SHALL have an owner: the owner of the private folder it was created or
placed in, otherwise the user who created it or moved it to their private space.
Placing a document in a folder SHALL set the document's teamspace to the folder's,
so its access follows the container; moving a document directly to a teamspace
SHALL set its teamspace and clear any folder reference; moving it to the private
space SHALL clear both and make the caller its owner. Sub-documents in the same
container SHALL move with their document. Listing a workspace SHALL surface a
teamspace's documents to that teamspace's members, and a private document only to
its owner and the people it is shared with.

#### Scenario: A workspace lists teamspace documents to members
- **WHEN** a member lists a teamspace's documents
- **THEN** the documents belonging to that teamspace SHALL be returned

#### Scenario: Private documents are listed only to their creator
- **WHEN** a user lists their private documents
- **THEN** only the teamspace-less documents they own SHALL be returned, which are
  the ones they created unless ownership changed with the container
- **AND** those below a document in another place SHALL be among them

#### Scenario: Placing a document in a folder adopts the folder's scope
- **WHEN** a document is placed in a folder that belongs to a teamspace
- **THEN** the document SHALL belong to that teamspace

#### Scenario: A document created in someone's private folder belongs to them
- **GIVEN** a private folder of user A shared with user B as `editor`
- **WHEN** B creates a document in it
- **THEN** A SHALL own the document and B SHALL have `editor` on it
- **AND** B SHALL lose access to it when the grant is removed

#### Scenario: Moving a document directly to a teamspace clears its folder
- **GIVEN** a document that lives in a folder
- **WHEN** an authorized user moves the document to a teamspace
- **THEN** the document SHALL belong to that teamspace
- **AND** the document SHALL no longer reference any folder

#### Scenario: Moving a foldered document to the private space clears its teamspace
- **GIVEN** a document that lives in a folder within a teamspace
- **WHEN** an owner of the document moves it to the private space
- **THEN** the document SHALL have no teamspace and no folder
- **AND** it SHALL belong to the user who moved it

#### Scenario: Sub-documents follow
- **GIVEN** a document with a sub-document in the same folder
- **WHEN** the document is moved to another folder
- **THEN** both SHALL be in the new folder

### Requirement: Document breadcrumb path

The system SHALL provide the ancestor path of a document as an ordered list of
crumbs so the client can show where the document lives and let the user navigate
upward. The path SHALL begin with the document's workspace, then its teamspace
when it belongs to one, then its folders from the outermost to the innermost when
it is filed in a folder, then its ancestor documents from the topmost ancestor
down to its immediate parent, and finally the document itself. Each crumb SHALL
carry a kind (workspace, teamspace, folder, or document), an id, and a label.
Requesting the path SHALL require view access to the document. Crumbs for elements
the caller cannot open SHALL be left out.

#### Scenario: Path of a nested document

- **GIVEN** a document filed in a folder within a teamspace and nested under a
  parent document
- **WHEN** its path is requested by a member with view access
- **THEN** the crumbs SHALL be ordered workspace, teamspace, folder(s), ancestor
  document(s), then the document, each with its label

#### Scenario: Path of a root document

- **GIVEN** a document at the workspace root with no teamspace or folder
- **WHEN** its path is requested by a workspace member
- **THEN** the crumbs SHALL be the workspace followed by the document

#### Scenario: Path for a person with a folder share

- **GIVEN** folder Outer with folder Inner with a document, and a user who only
  has a grant on Inner
- **WHEN** that user requests the document's path
- **THEN** the crumbs SHALL be Inner followed by the document

#### Scenario: Access required

- **WHEN** a caller without view access requests a document's path
- **THEN** the system SHALL refuse the request

## ADDED Requirements

### Requirement: Placement respects both places
Creating a document in a folder or below another document SHALL need Write there.
Creating below a private document that is in no folder SHALL need Owner on it.
Moving an item within a teamspace, or between folders of one owner, SHALL need
Write on the container it enters and either Owner on the item, or Write on both the
item and the container it leaves. Moving it
to another teamspace, another owner's folder or the private space SHALL need Owner
on the item and Write on the destination. Source and destination SHALL be in the
same workspace. Direct grants and links SHALL stay with the item, and access that
came from the old container SHALL end, also when the item or its new container is
changed by someone else at the same time.

#### Scenario: A title is saved during a move
- **GIVEN** a teamspace document whose title a member keeps changing
- **WHEN** its owner moves it to their private space
- **THEN** it SHALL stay there, and the member SHALL lose access to it

#### Scenario: Creating in a folder that is moved away
- **GIVEN** a folder in a teamspace that its owner moves to their private space
- **WHEN** a member creates a document or folder in it at the same time
- **THEN** the new item SHALL either move with the folder or be refused with a
  conflict

#### Scenario: A destination the caller cannot see
- **WHEN** a user files their document in a private folder of someone else that is
  not shared with them
- **THEN** the system SHALL answer that the folder was not found
- **AND** the document SHALL be unchanged

#### Scenario: A folder of another workspace
- **WHEN** a user files a document in a folder of another workspace
- **THEN** the system SHALL answer with a validation error

#### Scenario: Write on one document does not allow taking it away
- **GIVEN** a user whose only access is `editor` on a document
- **WHEN** the user moves it to their private space
- **THEN** the system SHALL deny the request

#### Scenario: Create in a shared folder without a workspace role
- **GIVEN** a user with `editor` on a folder and no workspace role
- **WHEN** the user creates a document in that folder
- **THEN** the document SHALL be created in the folder in one step

#### Scenario: Access follows the new place
- **GIVEN** folder A shared with user X and folder B shared with user Y
- **WHEN** a document is moved from A to B
- **THEN** Y SHALL have access to it and X SHALL NOT
