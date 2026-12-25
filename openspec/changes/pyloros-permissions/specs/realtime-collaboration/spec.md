# realtime-collaboration Specification (delta)

## ADDED Requirements

### Requirement: Changed access reaches open connections at once
When access in a workspace changes, the system SHALL check the open connections to
its documents again within 2 seconds, on every process, in addition to the
periodic check. These checks SHALL use current decisions.

#### Scenario: A grant is removed
- **GIVEN** a user editing a document through a folder grant
- **WHEN** the owner removes the grant
- **THEN** the connection SHALL be closed as forbidden within 2 seconds

#### Scenario: The notification is lost
- **WHEN** a process does not receive the notification
- **THEN** its connections SHALL be checked by the next periodic check

#### Scenario: No answer
- **WHEN** the check of an open connection gets no answer
- **THEN** the connection SHALL be closed with a code that makes the client try
  again
- **AND** the client SHALL keep its unsent edits
