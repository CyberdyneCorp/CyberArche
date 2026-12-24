# realtime-collaboration Specification (delta)

## ADDED Requirements

### Requirement: The connection tells the caller's level
After accepting a connection and before sending document state, the server SHALL
send the caller's role on the document. It SHALL send the role again when a
periodic check finds that it changed or that an edit was refused since. A client
that ignores these messages SHALL keep working. A client SHALL send edits only
while its role is `editor` or `owner`. The server SHALL still check every edit.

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

#### Scenario: Write is taken away and given back between two checks
- **GIVEN** an editor whose edit was refused meanwhile
- **WHEN** the next check finds that they may edit
- **THEN** the client SHALL receive the role
- **AND** SHALL send the refused edits

#### Scenario: All access is taken away before an edit arrived
- **GIVEN** a user who typed over a connection that was already dead
- **WHEN** they reconnect and are refused as forbidden
- **THEN** the client SHALL tell the user of the unsaved edits

#### Scenario: Write is taken away while offline
- **GIVEN** a user who edited offline and lost Write meanwhile
- **WHEN** they reconnect as a reader
- **THEN** the client SHALL NOT send those edits
- **AND** SHALL tell the user and let them copy the text

#### Scenario: A reader reconnects
- **GIVEN** a reader who changed nothing
- **WHEN** the connection drops and comes back
- **THEN** the client SHALL NOT tell of unsaved edits

## MODIFIED Requirements

### Requirement: Realtime sessions survive access-token expiry
Access tokens are short-lived. A realtime client SHALL obtain a current access
token for each connection attempt rather than reusing one captured when the
document was opened. When the server rejects the connection as unauthenticated,
the client SHALL refresh its token at most once and retry with the new one, and
SHALL NOT retry using a token the server has already rejected. When the server
rejects the connection as forbidden, the client SHALL NOT retry. A refresh that
could not be answered, because of the network or an outage, SHALL NOT count as
failed: the client SHALL keep the session and try again with growing delays.

#### Scenario: An expired token is refreshed and the session continues
- **GIVEN** an editor whose access token expired while the document was open
- **WHEN** the realtime connection is refused as unauthenticated
- **THEN** the client SHALL refresh its token
- **AND** SHALL reconnect using the refreshed token

#### Scenario: A failed refresh ends the session
- **WHEN** the connection is refused as unauthenticated and the refresh is
  refused
- **THEN** the client SHALL stop reconnecting
- **AND** SHALL surface the loss of access rather than retrying the dead token

#### Scenario: A forbidden document is not retried
- **WHEN** the connection is refused because the user has no role on the document
- **THEN** the client SHALL NOT attempt a refresh
- **AND** SHALL NOT reconnect

#### Scenario: A burst of rejections triggers one refresh
- **WHEN** several connection attempts are refused as unauthenticated at once
- **THEN** the client SHALL refresh exactly once

#### Scenario: The token expires while offline
- **GIVEN** an editor who types offline for longer than the token is valid
- **WHEN** the network returns
- **THEN** the client SHALL refresh the token, reconnect and send the edits
- **AND** SHALL NOT have told the user that access was taken away
