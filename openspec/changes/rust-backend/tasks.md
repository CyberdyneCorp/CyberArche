## 1. Foundations

- [x] 1.1 Cargo workspace, pinned toolchain, lints and complexity limit of 15
- [x] 1.2 Dependency-direction check and test-manifest check
- [x] 1.3 Generator for Python reference vectors

## 2. Domain

- [x] 2.1 Entities, value objects and errors
- [x] 2.2 Collections view query, rollups and formulas, with reference vectors
- [x] 2.3 Markdown conversion, cron, Google mapping, secret detection, skills

## 3. Application

- [x] 3.1 Ports, access control and in-memory fakes
- [x] 3.2 Workspaces, members, directory, documents, folders, teamspaces, favorites, sharing
- [x] 3.3 Realtime, snapshots, links, search, templates, files, import
- [x] 3.4 Collections, reminders, notifications, push, digest
- [x] 3.5 Knowledge, connectors, API keys, Google Workspace, meeting notes
- [x] 3.6 Agent, persona, skills, scheduled agents, workspace chat

## 4. Outbound adapters

- [x] 4.1 PostgreSQL repositories and migration runner, with port contract tests
- [x] 4.2 CRDT engine, Redis bus and queue, blob storage, encryption
- [x] 4.3 Auth, directory, RAG, LLM providers, images, interpreter, meetings, web media
- [x] 4.4 MCP client with SSRF guard, Google client, webhook, web push
- [x] 4.5 File extraction, compared with Python on generated and real files

## 5. Inbound adapters and roles

- [x] 5.1 HTTP routes, error mapping, validation errors, middleware
- [x] 5.2 Realtime WebSocket relay
- [x] 5.3 MCP server
- [x] 5.4 `api`, `mcp`, `workers` and `migrate` subcommands, settings, schedulers

## 6. Parity and cut-over

- [x] 6.1 Test manifest complete: every Python test has a passing Rust counterpart
- [x] 6.2 Black-box parity run against both backends, and a handover of data both ways
- [ ] 6.2b Web end-to-end suite against the Rust backend
- [x] 6.3 Memory and latency benchmark recorded in the documentation
- [x] 6.4 Image, compose, CI and documentation switched to Rust
- [ ] 6.5 Remove the Python backend
