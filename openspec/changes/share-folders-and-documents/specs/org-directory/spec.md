# org-directory Specification (delta)

## ADDED Requirements

### Requirement: A directory outage blocks only new access
The system SHALL return `503` with a typed error body from
`GET /api/v1/org/users` when the CyberdyneAuth directory is unreachable, errors,
or rejects the service token. Directory failures SHALL NOT break membership
listing, removing access or lowering a role. Giving a person access or a higher
role SHALL be refused with `503` during a failure.

#### Scenario: Directory outage
- **WHEN** CyberdyneAuth is unreachable and a user calls
  `GET /api/v1/org/users`
- **THEN** the response SHALL be `503` with a machine-readable error code

#### Scenario: Existing access keeps working during an outage
- **WHEN** the directory is unavailable
- **THEN** listing workspace members, opening shared items and removing access
  SHALL still succeed

#### Scenario: New access waits for the directory
- **WHEN** the directory is unavailable and an owner invites a user
- **THEN** the response SHALL be `503` and nothing SHALL be stored

### Requirement: Verify one member
The system SHALL be able to tell whether a user id is an active member of the
caller's organization. It SHALL tell "not a member" apart from "no answer". It MAY
remember a confirmed member for up to 60 seconds and SHALL NOT remember an
absence. When the organization is too large to search completely, the result SHALL
be "no answer".

#### Scenario: Inactive member
- **WHEN** the directory lists the user as inactive
- **THEN** the user SHALL NOT count as a member

#### Scenario: Partial answer
- **WHEN** a page of the directory cannot be read before the user was found
- **THEN** the result SHALL be "no answer"

#### Scenario: An organization the directory does not know
- **WHEN** the directory answers that it has no such organization
- **THEN** the result SHALL be "no answer"

## REMOVED Requirements

### Requirement: Directory unavailability degrades gracefully
**Reason**: It required inviting by raw user id to keep working during an outage, which
cannot be combined with refusing outsiders.
**Migration**: Replaced by "A directory outage blocks only new access".
