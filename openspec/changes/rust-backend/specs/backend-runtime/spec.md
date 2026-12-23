## ADDED Requirements

### Requirement: Single binary with roles
The backend SHALL ship as one `cyberarche` executable whose subcommands run the
API, the MCP server, the workers, and the migrations.

#### Scenario: Run a role
- **WHEN** an operator starts the executable with the `api`, `mcp`, `workers` or
  `migrate` subcommand
- **THEN** only that role SHALL run, configured by the `CYBERARCHE_*` environment

### Requirement: Contract compatibility
The backend SHALL preserve the HTTP, WebSocket and MCP contracts, so existing
clients work without modification.

#### Scenario: Existing web client
- **WHEN** the unmodified web application is served by the Rust backend
- **THEN** every request it makes SHALL receive the same status code and payload
  shape as from the previous backend

### Requirement: Stored data compatibility
The backend SHALL operate on data written by the previous backend without a
conversion step, including encrypted credentials, API key hashes, CRDT updates,
blobs, and the applied-migrations table.

#### Scenario: Adopt an existing deployment
- **WHEN** the Rust backend starts on a database and blob volume used by the
  previous backend
- **THEN** no applied migration SHALL run again
- **AND** existing documents, connectors and API keys SHALL remain usable

#### Scenario: Roll back
- **WHEN** an operator returns to the previous backend after running the new one
- **THEN** data written by the new backend SHALL be readable by the previous one

### Requirement: Measured resource use
Memory use and latency SHALL be measured for both backends with the same
workload before cut-over, and the results SHALL be recorded in the documentation.

#### Scenario: Cut-over evidence
- **WHEN** cut-over is proposed
- **THEN** idle memory, memory under load, throughput and latency percentiles for
  both backends SHALL be documented
