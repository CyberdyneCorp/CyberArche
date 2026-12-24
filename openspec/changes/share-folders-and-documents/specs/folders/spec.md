# folders Specification (delta)

## MODIFIED Requirements

### Requirement: Folders group documents within a workspace
The system SHALL let an authorized user create a folder in a workspace, inside a
teamspace, inside another folder on which they have Write, or in their private
space, and SHALL allow folders to nest up to 10 levels. A folder in a teamspace
SHALL be visible to that teamspace's members. A private folder SHALL be visible to
its owner. Any folder SHALL also be visible to the people it, or a folder that
contains it, is shared with. A folder created in a private folder SHALL belong to
that folder's owner.

#### Scenario: Create a folder in a teamspace
- **WHEN** a teamspace member creates a folder in that teamspace
- **THEN** the folder SHALL be listed for the teamspace's members

#### Scenario: Create a private folder
- **WHEN** a user creates a folder with no teamspace
- **THEN** the folder SHALL be visible only to that user until it is shared

#### Scenario: Folders nest
- **WHEN** a folder is created inside another folder
- **THEN** it SHALL be listed as a child of that folder

#### Scenario: The nesting limit
- **WHEN** a folder is created or moved so that a folder would be at level 11
- **THEN** the system SHALL answer with a validation error and change nothing

### Requirement: Folder lifecycle
The system SHALL let a user with Write on a folder rename it, and SHALL let a user
with Write on what contains a folder, or its owner, delete it. Deleting a
folder SHALL move the folder's documents — across the folder and its
sub-folders — to Trash, where they remain recoverable rather than being purged.
Nested folders SHALL be removed with their parent. Grants on a deleted folder
SHALL end, and its private documents SHALL keep their owner.

#### Scenario: Deleting a folder moves its documents to Trash
- **GIVEN** a folder containing a document
- **WHEN** the folder is deleted
- **THEN** the document SHALL be moved to Trash
- **AND** the document SHALL still exist and be restorable

#### Scenario: Deleting a folder removes its sub-folders
- **GIVEN** a folder containing a sub-folder
- **WHEN** the parent folder is deleted
- **THEN** the sub-folder SHALL also be removed
- **AND** documents in the sub-folder SHALL be moved to Trash

#### Scenario: A person with a share cannot delete the shared folder
- **GIVEN** a private folder shared with a user as `editor`
- **WHEN** that user tries to delete it
- **THEN** the system SHALL deny the request
- **AND** the user SHALL be able to delete a folder inside it

#### Scenario: Former participants do not regain access
- **GIVEN** a private folder owned by A with a document created by B, whose grant
  was removed
- **WHEN** A deletes the folder
- **THEN** the trashed document SHALL be visible to A and not to B

## ADDED Requirements

### Requirement: Move a folder
The system SHALL let a user move a folder, with everything inside it, into another
folder, a teamspace or their private space of the same workspace, under the same
rules as documents. The move SHALL happen completely or not at all, and SHALL NOT
place a folder inside itself, also when two moves run at the same time.

#### Scenario: Contents follow the folder
- **WHEN** a folder is moved into a teamspace
- **THEN** every folder and document inside it SHALL belong to that teamspace

#### Scenario: A folder cannot contain itself
- **WHEN** a folder is moved into one of its own sub-folders
- **THEN** the system SHALL answer with a validation error and change nothing

#### Scenario: Grants inside the folder stay
- **GIVEN** a document in the folder with its own grant
- **WHEN** the folder is moved
- **THEN** that grant SHALL still apply
