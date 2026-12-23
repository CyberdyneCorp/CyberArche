## RENAMED Requirements

- FROM: `### Requirement: FastMCP server surface`
- TO: `### Requirement: MCP server surface`

## MODIFIED Requirements

### Requirement: MCP server surface
The system SHALL expose an MCP server that publishes tools operating over the
caller's own and shared documents, sharing the same application use cases and
composition root as the HTTP API.

#### Scenario: List available tools
- **WHEN** an authenticated MCP client connects
- **THEN** the server SHALL advertise the CyberArche document and knowledge tools
