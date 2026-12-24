## Why

The backend runs as three Python processes (API, MCP, workers). Each loads the
full dependency tree, and CRDT merges, search scans and view queries run on a
single interpreter thread. Moving the backend to Rust lowers memory use and
latency, and aligns it with our other Rust services (rustdrive, pyloros).

## What Changes

- The API, MCP server, workers and migration runner are reimplemented in Rust as
  one `cyberarche` binary with a subcommand per role.
- The external contract does not change: HTTP routes, payloads, status codes and
  headers, the realtime WebSocket protocol, MCP tools, `CYBERARCHE_*` settings,
  the PostgreSQL schema, Redis messages, blob layout, and stored ciphertext.
- Every backend test is ported or run against the Rust service. The Python
  backend stays in the repository as the parity reference until cut-over, and is
  removed only once every test has a passing Rust counterpart.
- The Svelte frontend is not changed.

## Capabilities

### New Capabilities
- `backend-runtime`: how the backend is packaged and run, the compatibility it
  guarantees across the rewrite, and how its resource use is measured.

### Modified Capabilities

- `architecture-quality`: names the new boundary check.
- `mcp-server`: no longer names FastMCP.

Existing product requirements stay as they are; they are the acceptance criteria
for this change.

## Impact

- New `crates/` Cargo workspace; at cut-over, removal of `libs/`, `services/`,
  `scripts/migrate.py`, `pyproject.toml` and `uv.lock`.
- `docker/backend.Dockerfile`, `docker-compose.yml` (commands, health checks) and
  the backend CI job.
- Documentation: `README.md`, `docs/`, `openspec/project.md`.
