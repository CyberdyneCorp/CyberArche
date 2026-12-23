## MODIFIED Requirements

### Requirement: Enforced hexagonal boundaries
The codebase SHALL enforce the dependency rule `domain <- application <-
adapters` (inbound never importing outbound) with an automated check in CI, so a
new feature cannot couple layers or leak infrastructure into the domain.

#### Scenario: Boundary violation fails CI
- **WHEN** a change makes a crate depend on one that its layer may not use
- **THEN** the CI boundary check (`scripts/check_layers.py`) SHALL fail the build

#### Scenario: Feature added without touching the domain
- **WHEN** a feature is added that only needs a new adapter or use case
- **THEN** it SHALL be addable without modifying domain code
