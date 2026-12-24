# document-model Specification (delta)

## ADDED Requirements

### Requirement: Listings show only viewable documents
Listing the child documents of a workspace or document, and listing the trash of a
workspace, SHALL return only documents that the caller may view. Positions SHALL
still count every sibling, including those the caller may not view.

#### Scenario: Another member's private document is not listed
- **GIVEN** a private document of user A at the root of a workspace
- **WHEN** user B, an editor of the workspace, lists its root documents
- **THEN** the private document SHALL NOT be returned

#### Scenario: Another member's trashed private document is not listed
- **GIVEN** a private document of user A in the trash
- **WHEN** user B, an editor of the workspace, lists the trash
- **THEN** the private document SHALL NOT be returned

#### Scenario: Moving a document past a hidden sibling
- **GIVEN** a sibling that the caller may not view
- **WHEN** the caller moves a document in front of it
- **THEN** both SHALL have distinct positions in the new order

### Requirement: Moving a document to another container
Placing a document in a folder, moving it to a teamspace, and moving it to the
private space change who has access to it. Each SHALL require being an owner of
the document, or an editor of it through its teamspace or workspace; the editor
role from a share link or a document-level grant SHALL NOT be enough. The target
SHALL be in the document's workspace, and the caller SHALL be able to edit it. A
folder the caller may not see SHALL be reported as not found.

#### Scenario: An editor through a link cannot move the document
- **GIVEN** a user who is an editor of a document only through a share link
- **WHEN** they move it to a folder or teamspace of their own
- **THEN** the system SHALL deny it

#### Scenario: A folder of another workspace
- **WHEN** an owner places a document in a folder of another workspace
- **THEN** the system SHALL refuse it

## MODIFIED Requirements

### Requirement: Document breadcrumb path

The system SHALL provide the ancestor path of a document as an ordered list of
crumbs so the client can show where the document lives and let the user navigate
upward. The path SHALL begin with the document's workspace, then its teamspace
when it belongs to one, then its folders from the outermost to the innermost when
it is filed in a folder, then its ancestor documents from the topmost ancestor
down to its immediate parent, and finally the document itself. Each crumb SHALL
carry a kind (workspace, teamspace, folder, or document), an id, and a label.
Folders and ancestor documents that the caller may not view SHALL be left out.
Requesting the path SHALL require view access to the document and be scoped to
the caller's tenant.

#### Scenario: Path of a nested document

- **GIVEN** a document filed in a folder within a teamspace and nested under a
  parent document
- **WHEN** its path is requested by a member with view access
- **THEN** the crumbs SHALL be ordered workspace, teamspace, folder(s), ancestor
  document(s), then the document, each with its label

#### Scenario: Path of a root document

- **GIVEN** a document at the workspace root with no teamspace or folder
- **WHEN** its path is requested
- **THEN** the crumbs SHALL be the workspace followed by the document

#### Scenario: Access required

- **WHEN** a caller without view access requests a document's path
- **THEN** the system SHALL refuse the request

#### Scenario: A hidden ancestor

- **GIVEN** a private document whose child is shared with another user
- **WHEN** that user requests the path of the child
- **THEN** the path SHALL NOT contain the parent document
