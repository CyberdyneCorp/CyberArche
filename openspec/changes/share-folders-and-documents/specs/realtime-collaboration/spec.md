# realtime-collaboration Specification (delta)

## ADDED Requirements

### Requirement: The connection tells the caller's level
After accepting a connection and before sending document state, the server SHALL
send the caller's role on the document. It SHALL send the role again when a
periodic check finds that it changed. A client that ignores these messages SHALL
keep working. A client SHALL send edits only while its
role is `editor` or `owner`. The server SHALL still check every edit.

#### Scenario: A reader connects
- **WHEN** a user with `viewer` opens a document
- **THEN** the client SHALL receive the role before the content
- **AND** SHALL NOT send any update

#### Scenario: Write is given while the document is open
- **GIVEN** a reader with the document open
- **WHEN** an owner gives them Write
- **THEN** the editor SHALL become editable at the next check without reloading

#### Scenario: The level changes without losing access
- **GIVEN** an editor with the document open
- **WHEN** an owner lowers them to Read
- **THEN** the client SHALL receive the new role once, at the next check
- **AND** the connection SHALL stay open

#### Scenario: Write is taken away while offline
- **GIVEN** a user who edited offline and lost Write meanwhile
- **WHEN** they reconnect as a reader
- **THEN** the client SHALL NOT send those edits
- **AND** SHALL tell the user and let them copy the text

#### Scenario: A reader reconnects
- **GIVEN** a reader who changed nothing
- **WHEN** the connection drops and comes back
- **THEN** the client SHALL NOT tell of unsaved edits
