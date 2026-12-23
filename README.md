# CyberArche

AI-centric, real-time collaborative document platform — a Notion/Confluence
alternative where math, diagrams, whiteboards, code, and an AI agent are
first-class, and multiple people (and the AI) edit the same document live.

Three differentiators:

1. **Rich technical blocks first-class** — LaTeX math, a native
   Excalidraw-style whiteboard (mind maps included), Mermaid diagrams, code
   blocks with syntax highlighting, tables, and databases with
   table/board/gallery/calendar views — both as an inline block and as
   full-page **collections** whose rows are their own documents.
2. **AI at the center** — every document has an agent that can summarize,
   draft, restructure, ingest files (PDF/CSV/Excel), search the web, run
   Python, generate images, read meeting transcripts, and edit the document as
   a first-class CRDT collaborator, grounded in the workspace via RAG. In the
   editor, select text to **Ask AI** (rewrite/shorten/expand/fix/translate) or
   accept inline **continue-writing** suggestions, and turn a meeting
   transcript into a structured notes document. Agents have per-workspace
   personas, persistent memory, saved skills, and can run autonomously on a
   schedule.
3. **MCP-native** — CyberArche ships its own MCP server exposing tools
   over the user's documents, and users can attach external MCP servers so
   their agent gains extra capabilities. Google Workspace
   (Gmail/Calendar/Docs) is the only first-party SaaS connector; everything
   else goes through generic external MCP connectors.

## Capabilities

Current behavior is spec-driven; each item below maps to a capability under
`openspec/specs/`.

- **Editing & blocks** — block editor with a slash menu, drag-reorder, and a
  bubble menu; text/headings/lists/to-dos/quotes/callouts, code, LaTeX (inline +
  block), Mermaid, tables, images/files/embeds, an inline database block, and an
  Excalidraw-style whiteboard/mind-map. Inline **Ask AI** on a selection and
  **continue-writing** ghost text.
- **Collections (databases)** — workspace-level collections whose rows are full
  documents with typed properties (text, number, select, multi-select, date,
  checkbox, url); **Table, Board, Gallery, and Calendar** views with per-view
  **filters and sorts**.
- **AI agent** — per-document agent (summarize/draft/rewrite, file ingestion,
  web search, Python, image generation, meeting transcripts), grounded via RAG,
  with personas, persistent memory, saved skills, run history, and scheduled
  autonomous runs. **Meeting notes → document** turns a transcript into a
  structured page.
- **Knowledge & search** — a per-workspace RAG knowledge base, full-text
  **search** (⌘K), and **workspace chat** (Q&A grounded in the workspace).
- **Collaboration** — realtime CRDT editing, live cursors/presence, comments,
  **version history** with diff/restore, sharing & permissions (Owner/Editor/
  Commenter/Viewer + shareable links), teamspaces, folders, favorites, and a
  **breadcrumb path** (workspace / teamspace / folder / parent documents) for
  navigating an open document's location.
- **Notifications** — an in-app inbox with per-user preferences, delivery
  channels (webhook, **web-push** via VAPID), and a scheduled **email digest**
  of unread notifications.
- **Platform** — the MCP server + external MCP connectors, the Google
  Workspace connector, file uploads and document **export** (PDF/Markdown/CSV),
  and an installable **PWA** with an offline app shell.

## Stack

- **Backend** — Rust, axum (HTTP) + rmcp (MCP), Hexagonal Architecture,
  PostgreSQL (sqlx), Redis, Yjs/CRDT realtime relay (yrs). One binary runs the
  API, the MCP server, the workers and the migrations.
- **Frontend** — Svelte 5 (runes) + SvelteKit + TypeScript, strict MVVM.
- **LLM** — provider-agnostic behind an `LLMPort` (Anthropic/OpenAI-compatible
  via config).

## Repository layout

```
crates/                   # backend: domain, application, adapters, server
apps/cyberarche/web/      # SvelteKit frontend
db/migrations/            # SQL migrations (built into the binary)
scripts/parity/           # comparison of the Rust and the Python backend
docs/                     # deployment, performance, integration testing, design brief
libs/, services/, tests/  # previous Python backend, kept as reference until removal
openspec/                 # living specs (specs/) and change history (changes/archive/)
```

The dependency rule is `domain <- application <- adapters`; inbound adapters
never import outbound. Each layer is a crate, and `scripts/check_layers.py`
checks which crates may depend on which.

## Development

Backend (`rustup` installs the version in `rust-toolchain.toml`):

```bash
cargo test --workspace             # PostgreSQL and Redis tests are skipped, see docs
cargo clippy --workspace --all-targets -- -D warnings   # includes complexity <= 15
python3 scripts/check_layers.py    # architecture contracts
cargo run -- migrate               # apply migrations (needs CYBERARCHE_DATABASE_URL)
cargo run -- api                   # also: mcp, workers
```

`crates/http/openapi.json` describes the HTTP API and is served at
`/openapi.json`. Update it when you change a route.

Frontend:

```bash
cd apps/cyberarche/web
npm install
npm run dev      # vite dev server on :5173
npm run check    # svelte-check
npm run test     # vitest
npm run e2e      # playwright
```

Full stack via Docker Compose: `docker compose up --build` (postgres, redis,
api, mcp, workers, web). See `docs/deployment.md` for the Coolify production
setup and environment variables, and `docs/integration-testing.md` for the
opt-in integration test layers.

## Specs

The product is spec-driven with [OpenSpec](https://github.com/Fission-AI/OpenSpec).
Current behavior lives in `openspec/specs/` (one folder per capability);
shipped changes are archived under `openspec/changes/archive/`. Medium/large
features and anything touching auth, security, or data models go through an
OpenSpec change first.
