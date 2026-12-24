# realtime-collaboration Specification (delta)

## MODIFIED Requirements

### Requirement: Authorized realtime access
The realtime connection SHALL be authenticated and authorized: a client SHALL
only join a document it is permitted to view, and SHALL only apply edits if it
has edit permission. While a connection is open, the system SHALL check at least
every 20 seconds that its user may still view the document, and SHALL close the
connection when they may not. When the check cannot be completed, the system SHALL
close the connection rather than keep it, with a code after which the client may
connect again.

#### Scenario: Reject unauthorized editor
- **WHEN** a client with view-only permission attempts to send an update
- **THEN** the server SHALL reject the update and not broadcast it

#### Scenario: Access is lost while connected
- **GIVEN** a user with an open connection to a document
- **WHEN** they lose access to it, for example because a share link is revoked
- **THEN** the connection SHALL be closed with code 4403 at the next check

#### Scenario: The document is trashed while connected
- **WHEN** a document with open connections is moved to the trash
- **THEN** they SHALL be closed with code 4404 at the next check

#### Scenario: Access cannot be determined
- **WHEN** the check of an open connection fails or does not finish in time
- **THEN** the connection SHALL be closed with code 1013
