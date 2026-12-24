# teamspaces Specification (delta)

## MODIFIED Requirements

### Requirement: Teamspace membership grants document access
A user's effective role on a document in a teamspace SHALL be the strongest of
their workspace role, their teamspace role, their grants on the folders that
contain it, their document-level grant and the usable share links they opened.

#### Scenario: Teamspace member reads a document they could not otherwise see
- **WHEN** a user has no workspace role but is a teamspace `editor`
- **THEN** the user SHALL be able to view and edit documents in that teamspace

#### Scenario: Non-member is denied
- **WHEN** a user is neither a workspace member, a teamspace member, nor the
  holder of a folder grant, document grant or usable link that covers the document
- **THEN** access to the teamspace's documents SHALL be denied

#### Scenario: A folder share gives no access to the rest of the teamspace
- **GIVEN** a user whose only access is a grant on one folder of a teamspace
- **WHEN** the user lists the teamspace or opens a document outside that folder
- **THEN** the system SHALL refuse the request
