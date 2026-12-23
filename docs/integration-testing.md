# Integration Testing

The unit suite runs everything against in-memory fakes. Two extra layers
verify the real adapters; both are opt-in via environment variables and
are skipped otherwise (locally and in CI).

## 1. PostgreSQL and Redis

Tests that need a server run when `TEST_DATABASE_URL` or `TEST_REDIS_URL` is set,
as in CI. Every test creates a database of its own on that server and drops it;
the database in the URL is not touched. Redis keys get random names.

```bash
docker run -d --name cyberarche-pg \
  -e POSTGRES_USER=cyberarche -e POSTGRES_PASSWORD=cyberarche \
  -e POSTGRES_DB=cyberarche -p 5544:5432 postgres:16
docker run -d --name cyberarche-redis -p 6399:6379 redis:7

export TEST_DATABASE_URL="postgresql://cyberarche:cyberarche@localhost:5544/cyberarche"
export TEST_REDIS_URL="redis://localhost:6399"
cargo test --workspace
```

## 2. Live CyberdyneAuth pass

`crates/server/tests/server/integration_live.rs` runs the real token verifier
against the auth service's JWKS and drives the full HTTP + realtime vertical on
Postgres with a real bearer token. Requires a test user; credentials are
passed via environment only — never commit them.

```bash
TEST_DATABASE_URL="postgresql://cyberarche:cyberarche@localhost:5544/cyberarche" \
CYBERARCHE_IT_AUTH_URL="https://auth.backend.coolify.cyberdynecorp.ai" \
CYBERARCHE_IT_EMAIL="<test-user-email>" \
CYBERARCHE_IT_PASSWORD="<test-user-password>" \
  cargo test -p cyberarche-server integration_live
```

What it verifies:

- Login against the live auth service returns an RS256 JWT
- Our verifier accepts it via the live JWKS (and the personal-tenant
  fallback applies — the current tokens carry no `org_id` claim)
- A tampered signature is rejected
- Workspace → document → snapshot → trash/restore over real Postgres
- Two WebSocket clients converge through the Postgres-persisted update log

## 3. Live CyberdyneRAG pass

`crates/server/tests/server/integration_rag_live.rs` drives the real RAG adapter
against the live RAG service. It authenticates with a CyberdyneAuth user
token (the RAG API accepts them as bearer tokens), works only inside a
disposable `cyberarche-it-<random>` project, and hard-deletes it on the
way out — existing projects are never touched.

```bash
CYBERARCHE_IT_AUTH_URL="https://auth.backend.coolify.cyberdynecorp.ai" \
CYBERARCHE_IT_EMAIL="<test-user-email>" \
CYBERARCHE_IT_PASSWORD="<test-user-password>" \
CYBERARCHE_IT_RAG_URL="https://cyberrag.coolify.cyberdynecorp.ai" \
  cargo test -p cyberarche-server integration_rag_live
```

What it verifies:

- `ensure_project` creates when missing and is idempotent
- Upload → task polling → `completed`; retrieval answers are grounded in
  the ingested content (hybrid mode)
- `delete_datasource` cascade
- The full `KnowledgeUseCases` flow (provision → ingest → track → query →
  delete) over the live service, exactly as the API runs it

## 4. Parity with the Python backend

Until the Python backend is removed, these compare the two. They need
`TEST_DATABASE_URL`, `TEST_REDIS_URL`, `uv sync` and
`cargo build --release -p cyberarche-server`:

```bash
uv run python scripts/parity/test_manifest.py --strict   # every test is ported
uv run python scripts/parity/black_box.py                # same answers to the same requests
uv run python scripts/parity/handover.py                 # each reads what the other wrote
```

## Known limitations

- RLS policies exist in the schema but the app connects as the table
  owner, so they are defense-in-depth only once a dedicated non-owner app
  role (with `SET app.tenant_id`) is provisioned.
