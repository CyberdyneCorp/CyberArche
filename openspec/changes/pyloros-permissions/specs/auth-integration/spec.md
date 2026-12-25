# auth-integration Specification (delta)

## ADDED Requirements

### Requirement: Relationship calls use the service identity
The system SHALL call the relationship endpoints of Pyloros with its own client
credentials and the scopes `rebac:manage`, `rebac:check` and `rebac:read`, and
SHALL NOT forward a user's token to them. The user a check is about SHALL come from
the verified token or API key of the caller.

#### Scenario: A check for a caller
- **WHEN** a signed-in user opens a document
- **THEN** Pyloros SHALL be asked with the service token about the user id of the
  verified credential

#### Scenario: Another service gets a service token
- **GIVEN** a client with the scopes of relationships and others
- **WHEN** CyberArche calls the interpreter or RAG as itself
- **THEN** the token SHALL have the other scopes of the client and none of `rebac:*`

#### Scenario: A client with nothing but relationships
- **WHEN** the client has only `rebac:*` scopes
- **THEN** there SHALL be no token for other services

#### Scenario: A scope is missing
- **WHEN** the client lacks one of the scopes
- **THEN** the setup check SHALL name it and exit with an error
