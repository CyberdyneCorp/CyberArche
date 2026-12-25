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

#### Scenario: A scope is missing
- **WHEN** the client lacks one of the scopes
- **THEN** the setup check SHALL name it and exit with an error
