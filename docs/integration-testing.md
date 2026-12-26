# Integration Testing

The unit suite runs everything against in-memory fakes. Extra layers
verify the real adapters; all are opt-in via environment variables and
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

## 4. Relationships in a real Pyloros

`crates/providers/tests/providers/relationships_contract.rs` checks that the in-memory
relationships and the adapter for Pyloros behave the same, and that the graph gives the
same access as the local rules for random rows. Without further settings the adapter runs
against a local server that speaks the interface of Pyloros.

To run it against a real one, use a test installation and a client of its own with the
scopes `rebac:manage`, `rebac:check` and `rebac:read`: the test replaces the model of
that client. It writes relationships of new objects and deletes them again. Never use the
client of a deployment.

```bash
PYLOROS_TEST_URL="http://127.0.0.1:8000" \
PYLOROS_TEST_CLIENT_ID="<client id>" \
PYLOROS_TEST_CLIENT_SECRET="<client secret>" \
PYLOROS_TEST_USERS="<account uuid>,<another account uuid>" \
  cargo test -p cyberarche-providers relationships_in_a_real_pyloros -- --nocapture
```

## 5. Tool calls with the real OpenAI

`the_default_model_calls_a_tool_and_uses_its_result` lets the model call a tool and
answer with its result, with both reasoning efforts the agent uses. It is skipped without
a key. `CYBERARCHE_IT_LLM_MODEL` replaces the default `gpt-6-luna`.

```bash
CYBERARCHE_IT_OPENAI_KEY="<key>" \
  cargo test -p cyberarche-providers the_default_model_calls_a_tool
```

## Browser test with two people

`apps/cyberarche/web/e2e/09-access-levels.spec.ts` changes what one person may do
while both have a document open, and `11-folder-sharing.spec.ts` shares a folder and
a link with someone who has no role in the workspace. They need a second account in
the same organization, in `CYBERARCHE_IT_OTHER_EMAIL` and
`CYBERARCHE_IT_OTHER_PASSWORD`, and are skipped without it.

## Known limitations

- RLS policies exist in the schema but the app connects as the table
  owner, so they are defense-in-depth only once a dedicated non-owner app
  role (with `SET app.tenant_id`) is provisioned.
