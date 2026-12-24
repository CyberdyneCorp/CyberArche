# block-editor Specification (delta)

## ADDED Requirements

### Requirement: The editor follows the caller's level
The editor SHALL be read-only until it knows the caller's role, and while that role
is below `editor`. Read-only SHALL cover the title, block text, block controls,
adding, moving and deleting blocks, pasting, dropping and shortcuts. Actions for
comments and annotations SHALL be offered from `commenter` and `annotator`.

#### Scenario: A reader cannot type
- **WHEN** a user with `viewer` opens a document
- **THEN** the title and blocks SHALL NOT accept input
- **AND** the controls that change content SHALL NOT be shown

#### Scenario: No change before the role is known
- **WHEN** an empty document is opened and the role has not arrived
- **THEN** the editor SHALL NOT add a paragraph or send an update

#### Scenario: Write is given while the reader is offline
- **GIVEN** an empty document that got content meanwhile
- **WHEN** the reader reconnects as an editor
- **THEN** the editor SHALL NOT add a paragraph before it has that content

#### Scenario: The title cannot be saved
- **WHEN** saving a title fails for another reason than a refusal
- **THEN** the typed title SHALL stay in the field

#### Scenario: A block that prepares its content
- **WHEN** a user with `viewer` opens a document with a whiteboard, a drawing or a
  database
- **THEN** its content SHALL be shown
- **AND** nothing SHALL be written to the shared document

#### Scenario: Write is taken away while editing
- **WHEN** the role of someone editing drops below `editor`
- **THEN** open inputs and menus SHALL close and the document SHALL be read-only

#### Scenario: An annotator selects text
- **WHEN** a user with `annotator` selects text in a block
- **THEN** the menu SHALL offer highlight and note, and no formatting
