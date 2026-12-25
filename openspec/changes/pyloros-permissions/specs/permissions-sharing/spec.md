# permissions-sharing Specification (delta)

## MODIFIED Requirements

### Requirement: Enforcement across all surfaces
Permission checks SHALL be enforced uniformly across the HTTP API, the realtime
CRDT channel, and the MCP tools, so no surface can bypass access control. When no
decision can be reached, every surface SHALL refuse with an answer that says to
try again and that differs from a denial.

#### Scenario: Consistent denial
- **WHEN** a caller lacks edit permission
- **THEN** edit attempts SHALL be denied whether made via HTTP, realtime, or MCP

#### Scenario: Consistent answer during an outage
- **WHEN** the decision service gives no answer
- **THEN** HTTP SHALL answer 503, MCP tools SHALL report a temporary failure, and
  live connections SHALL close with a code that makes the client try again
