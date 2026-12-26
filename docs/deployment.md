# Deployment (Coolify)

CyberArche runs as a Docker Compose application on Coolify.

| Service  | Image                     | Port | Public URL |
|----------|---------------------------|------|------------|
| web      | `apps/cyberarche/web`     | 80   | https://cyberarche.coolify.cyberdynecorp.ai |
| api      | `docker/backend.Dockerfile` | 8000 | https://cyberarche.backend.coolify.cyberdynecorp.ai |
| mcp      | same image, `cyberarche mcp` | 8100 | https://cyberarche.mcp.coolify.cyberdynecorp.ai |
| workers  | same image, `cyberarche workers` | — | internal |
| postgres | `postgres:16-alpine`      | 5432 | internal |
| redis    | `redis:7-alpine`          | 6379 | internal |

**Coolify app:** `ree00p47nytm4iajiqv34u8i` in project *CyberArche* /
environment *production*. Build pack `dockercompose`, source
`CyberdyneCorp/CyberArche@main` via the `leocoolify` GitHub App. Domains are
mapped per compose service (`docker_compose_domains`).

Migrations run in the api container's entrypoint before the API starts; the
mcp and workers services wait for `api: service_healthy`.

## Environment variables (set in Coolify, never committed)

```
POSTGRES_USER / POSTGRES_PASSWORD / POSTGRES_DB          # PASSWORD is REQUIRED (no default)
CYBERARCHE_AUTH_BASE_URL / _CLIENT_ID / _CLIENT_SECRET   # cyberarche-backend client (needs the directory:read grant, see below)
CYBERARCHE_RAG_BASE_URL / _RAG_API_TOKEN / _RAG_WEBHOOK_SECRET
CYBERARCHE_LLM_PROVIDER / _MODEL / _API_KEY / _BASE_URL  # openai + gpt-6-luna; _BASE_URL only for OpenAI-compatible servers
CYBERARCHE_MEETINGS_URL                                  # Cyberflies transcripts; defaults to prod URL
CYBERARCHE_CONNECTOR_SECRET_KEY                          # REQUIRED on postgres: Fernet key for connector/OAuth creds
CYBERARCHE_MCP_ALLOWED_HOSTS=cyberarche.mcp.coolify.cyberdynecorp.ai
CYBERARCHE_CORS_ORIGINS=["https://cyberarche.coolify.cyberdynecorp.ai"]  # literal; MUST NOT be "*"
VITE_API_URL=https://cyberarche.backend.coolify.cyberdynecorp.ai         # BUILD arg
NPM_GITHUB_TOKEN                                         # BUILD arg: private npm registry (web)
```

**Fail-closed / hardening (security audit).** The API refuses to start if
`POSTGRES_PASSWORD` or (on the postgres backend) `CYBERARCHE_CONNECTOR_SECRET_KEY`
is unset — an empty connector key would otherwise store connector and Google
OAuth credentials without real encryption. `CYBERARCHE_CORS_ORIGINS` must be an
explicit origin list, never `"*"` (a credentialed wildcard is rejected at
startup). The SPA refresh token is set as an HttpOnly cookie by the API, so no
extra config is needed, but the API must be reached over https in production for
the cookie's `Secure` flag to apply (it keys off the forwarded scheme).

`VITE_API_URL` and `NPM_GITHUB_TOKEN` are consumed at **build** time —
changing them requires a rebuild, not a restart.

**Org user directory (`directory:read`).** The share-dialog user picker and
the workspace Members tab list the organization's users through CyberdyneAuth's
`GET /api/v1/orgs/{org_id}/members` endpoint, called with the
`cyberarche-backend` client-credentials token. That client must hold the
`directory:read` grant on CyberdyneAuth (granted by an auth admin). Without it
— or while CyberdyneAuth is unreachable or does not know the organization —
`GET /api/v1/org/users` returns 503. Nobody can then be given access to a
document, workspace or teamspace, or a higher role there, because the backend
cannot check that they belong to the organization. Existing access keeps working
and can be lowered and removed.

CyberdyneAuth cannot be asked for one user, so the check reads the list, 200 users
at a time and at most 5,000. In a larger organization somebody further down gets
503 unless the inviter found them by searching for their email in the minute
before. Each api process remembers the members it has seen for 60 seconds, so for
that long somebody who has just left can still be invited.

The backend settings surface (`crates/server/src/settings.rs`, prefix
`CYBERARCHE_`, the same for all roles) is larger than the list above. Settings not mapped in
`docker-compose.yml`'s `environment:` block fall back to their in-code
defaults and **cannot be overridden from Coolify** until a mapping is added:

- `CYBERARCHE_DAO_URL` — DAO backend for agent web search + YouTube tools
  (defaults to the production URL; caller-token forwarded, works out of the box).
- `CYBERARCHE_INTERPRETER_URL` — Cyberdyne Python interpreter for the agent's
  `run_python` tool (defaults to the production URL).
- `CYBERARCHE_IMAGE_API_KEY / _MODEL / _BASE_URL` — agent `generate_image`
  tool. Default empty = **disabled**; enabling requires adding these to the
  compose `environment:` block.
- `CYBERARCHE_ENABLE_SCHEDULER` / `_SCHEDULER_INTERVAL_SECONDS` — autonomous
  scheduled agents (default on, 60 s).
- `CYBERARCHE_ENABLE_DIGEST` / `_DIGEST_INTERVAL_SECONDS` — scheduled email
  digest of unread notifications (default on, daily).
- `CYBERARCHE_ENABLE_REMINDERS` / `_REMINDER_INTERVAL_SECONDS` — scheduled sweep
  that fires collection date-property reminders (default on, every 5 min).
- `CYBERARCHE_AUTH_AUDIENCE` / `_AUTH_TENANT_CLAIM` — token validation tuning
  (defaults: none / `org_id`).

## Relationships in Pyloros

Preparation for deciding access through relationships in the identity service
(`openspec/changes/pyloros-permissions`). Access is decided by CyberArche's own rules.
The workers can already keep the relationships up to date, and every process can compare
its decisions with what the relationships would give. Both are off by default.

**Permissions of the client.** The `cyberarche-backend` client needs these scopes in
addition to `directory:read`, granted by an administrator of the identity service:

| Scope | For |
| --- | --- |
| `rebac:manage` | installing the model, writing relationships |
| `rebac:check` | asking who may do what |
| `rebac:read` | reading the model and relationships back |

Only calls about relationships use a token with these scopes. The token that goes to the
Python interpreter, to RAG without `CYBERARCHE_RAG_API_TOKEN`, and to the other parts of
the identity service has the remaining scopes of the client, so those services cannot
change relationships. Deploy a version that does this before granting `rebac:manage`:
`0027` was released with one token for everything.

**Settings.** Everything here uses `CYBERARCHE_AUTH_BASE_URL`, `CYBERARCHE_AUTH_CLIENT_ID`
and `CYBERARCHE_AUTH_CLIENT_SECRET`. The model belongs to the client, so staging and
production need different clients. `CYBERARCHE_ACCESS_SYNC_ENABLED` (default `false`)
makes the workers write relationships.

| Setting | Default | Meaning |
| --- | --- | --- |
| `CYBERARCHE_ACCESS_DECISIONS` | `local` | `local`, `compare` or `pyloros`. Keep `local` or `compare`: see "Letting Pyloros decide". |
| `CYBERARCHE_ACCESS_COMPARE_PERCENT` | `10` | How many of 100 checks are compared, from 0 to 100, besides those of requests for changes. |

**Installing the model.** The model is `deploy/pyloros/rebac-model.json` and is built
into the binary. In a container of the version that is deployed:

```bash
docker exec <api container> cyberarche access setup --check   # changes nothing
docker exec <api container> cyberarche access setup           # installs, then checks
```

Both end with status 1 and one line for each problem: a missing scope, a missing or
different model, or an identity service without relationships. Installing can be
repeated. Nothing installs the model by itself.

**Changing the model.** The order matters, because Pyloros refuses a model that stored
relationships do not fit, but does not notice when a permission goes that running code
still asks for:

1. Adding: install the model with the new types, relations and permissions, then deploy
   the code that asks for them, then write relationships that use them.
2. Removing: stop writing the relationships and delete them, then deploy code that no
   longer asks for the permissions, then install the smaller model.

A command has the model of its own version. To install one before its code runs, start
the new image once with the settings of the api and the command `cyberarche access setup`.
Until the new version runs, `--check` of the old one reports the additions as different.

### Keeping the relationships up to date

Since migration `0027`, triggers on `workspace_memberships`, `teamspace_memberships`,
`folder_grants`, `document_grants`, `teamspaces`, `folders` and `documents` note in
`access_changes` which object had its access changed. They are the only triggers in the
database, and they run whether the relay is on or not. The table has at most one row for
each object.

To turn it on, with the permissions and the model above in place:

1. Set `CYBERARCHE_ACCESS_SYNC_ENABLED=true` and restart the workers. They log `access
   relay started`, or an error if the client credentials are missing. The other jobs run
   either way.
2. Queue what was there before the migration:

   ```bash
   docker exec <api container> cyberarche access sync
   ```

   It prints how many objects it added, and can be repeated or interrupted. The relay
   works through them behind current changes, comparing each with Pyloros.

To turn it off, set the variable to `false` and restart the workers. Changes stay queued.
Run `access sync` again after turning it back on. It is safe to stop the workers at any
moment; an object that was being delivered goes on after at most 30 seconds.

**What to watch.** The backend has no endpoint for metrics. While something is queued or
refused the workers log a line each minute with these fields:

| Field | Meaning |
| --- | --- |
| `changes` | objects with a change of access that is not delivered |
| `looked_at_again` | objects from `access sync` or the daily comparison |
| `oldest_seconds` | how long the oldest of `changes` has waited |
| `attempts` | the most attempts that one object had |
| `refused` | relationships left out in the last minute, because Pyloros has no such account |

Set an alert on these messages, which have the level `ERROR`:

- `changes of access are not delivered in time`: something waits for more than 5 minutes.
  This is expected right after turning it on, for changes made since the migration.
- `access cannot be delivered`: Pyloros refuses an object or the client. The reason is in
  the line and in `access_changes.last_error`. After a refusal of the client all
  deliveries pause for 5 minutes. `access setup --check` names what is missing.

Without an answer from Pyloros an object is tried again after 1 second, doubling up to 5
minutes. `access is not delivered: the identity service has no such account` names an
object, a user id and a role; nobody can sign in with that id, so usually nothing needs to
be done. The daily comparison tries it again.

**Daily comparison.** At 03:00 UTC one worker process reads the relationships of every
object from Pyloros and queues those that differ from the rows, each with a warning
`relationships differ from the stored access`. If it fails it starts again after an hour.
A process that is not running at that time skips the day.

### Comparing the decisions

With `CYBERARCHE_ACCESS_DECISIONS=compare` the stored rows still decide. The api, the mcp
server and the workers ask Pyloros as well in the background, about 10 % of the checks and
about every check of an HTTP request other than `GET` or of an MCP tool that writes. This
delays no answer and changes none, also when Pyloros is slow or down. Share links are left
out, because Pyloros does not know them.

To turn it on, keep `CYBERARCHE_ACCESS_SYNC_ENABLED=true`, wait until everything from
`access sync` is delivered, set the variable and restart. The start fails if the client
credentials are missing or the backend is not `postgres`. A missing model or scope does not
stop it, but is logged as the error `relationships are not ready`.

When the answers differ, the process looks again after 3 seconds. A difference counts only
if nothing is queued for the object or for what gives access to it, and nobody changed the
access meanwhile. It is then logged as a warning `access decisions differ` with
`object_type`, `object`, `user`, `local`, `graph` and `sources`, the stored roles that reach
the object. A process logs 100 of them in a minute at most.

Each process that compared something logs `access comparison` every minute, with counts
since the line before. A list is one decision.

| Field | Meaning |
| --- | --- |
| `equal`, `different` | decisions that agree, and that do not |
| `different_objects` | objects in `different`; more than there are warnings if over 100 |
| `no_answer` | decisions without an answer from Pyloros |
| `unsettled` | they differed, but access was changing or the object was deleted |
| `dropped` | not compared, because 10,000 objects were waiting already |
| `single`, `single_within_50_ms` | answered decisions about one object, and how many of them were fast |
| `slowest_ms` | the longest time for a decision |

While Pyloros refuses to decide, a process logs the error `access cannot be decided` with
the reason once a minute, and while it does not answer the warning `no decision about
access`. `left_out` tells how many calls failed without a line since the one before.

**Everything at once.** This compares both for every person on everything in the
workspaces where they have any access and in folders that are shared with them, and on as
many objects elsewhere in the organization, chosen at random. It includes people who have a
role only in Pyloros, for which it reads the relationships of every object. It changes
nothing:

```bash
docker exec <api container> cyberarche access verify
```

It ends with status 1 and a line for each difference or missing answer, also while objects
are queued for more than 10 seconds or relationships cannot be read. On a local Pyloros the
comparison took 3 seconds for 1,000 pairs of a person and an object; it asks for 20 objects
at a time. Before that it reads the relationships of one object after another.

- `not compared, because the id is no UUID` names people whom Pyloros cannot know. This
  alone is no failure, but they will lose access when Pyloros decides. In `compare` they
  are logged as a difference wherever the rows give them a role.
- A person whose account was deleted in Pyloros shows up as different wherever the rows
  still give them a role. Remove those roles.
- `access sync` repairs relationships that were changed by hand.

To stop comparing, set `local` and restart.

### Letting Pyloros decide

`CYBERARCHE_ACCESS_DECISIONS=pyloros` exists but is not to be used yet. It may only be set
once every condition under "Switching needs all of these" in design D-8 of the OpenSpec
change `pyloros-permissions` is met and recorded. The deployment configuration keeps
`local`.

With it Pyloros decides instead of the stored rows, which stay the record of who was given
access:

- It needs `CYBERARCHE_ACCESS_SYNC_ENABLED=true` for the workers, and the same start
  conditions as `compare`. A missing model or scope is logged as the error `relationships
  are not ready`, and every request about a document then fails.
- While Pyloros gives no answer, documents are unavailable: 503 over HTTP, an error of the
  tool over MCP, close code 1013 for live connections. There is no automatic return to the
  local rules. Access can be neither given nor removed during that time.
- A request that changes access waits up to 2 seconds for its delivery and succeeds either
  way. `a change of access is left to the relay` is logged when that did not work. Until
  the relay delivers it, removed access has ended and new access does not work yet.
- Creating a document is the exception: when Pyloros does not take it within 2 seconds, the
  request answers 503 and the document is removed again. `a new document is left over` is
  logged if that fails.
- Service tokens are fetched in the background and replaced 30 seconds before they end. If
  that takes longer than a second, only checks of a process without a token are affected,
  until it arrives.
- Scheduled agents wait 5 minutes for the next attempt, and uploaded files are processed
  later.
- Each API and MCP process remembers decisions for 5 seconds. A change of access is told to
  the other processes over Redis (`cyberarche:access_changed`, with ids of workspaces only),
  so removed access ends there at once, and within 5 seconds if the message is lost. Without
  a connection to Redis nothing is remembered, and Pyloros is asked for each decision.
- Open documents of a workspace are checked again within about a second after a change of
  access in it, besides every 20 seconds. Access given while Pyloros was slow or down shows
  in open documents at the regular check.

**What it costs.** Measured on 2026-12-26 on one machine (24 cores, shared with other work,
load average 9 to 12) with release builds of CyberArche and Pyloros, one API process, and
PostgreSQL and Redis in local containers. Milliseconds, median / 95 %; the lists are of 12
requests, so theirs is the slowest one:

| | `local` | `pyloros`, first | `pyloros`, again within 5 s |
| --- | --- | --- | --- |
| Open a document (200) | 0.6 / 0.8 | 2.3 / 2.8 | 0.6 / 0.9 |
| List a folder of 200 documents | 1.7 / 2.9 (first: 44) | 2.4 / 4.1 | 1.4 / 2.2 |
| List 200 documents, each shared by itself | 3.1 / 3.5 | 13.0 / 14.7 | 4.4 / 5.3 |
| 100 live connections opened at once | 85 / 91 | 85 / 100 | |
| An edit over a live connection until it comes back | 0.9 / 1.2 | 3.3 / 4.5 | |

With 100 live connections open, a removed person's 10 were closed after 525 ms at the
latest, and 90 of a deleted folder after 994 ms. Opening a document meanwhile took 3.1 / 4.0.
Nobody was disconnected by a change that did not concern them, or by the regular checks.

A second run, with more other work on the machine, had single requests of 0.6 to 2.3 seconds
in `pyloros`. In another, at a load average of about 20, calls to Pyloros took more than the
second they may take, and live connections were refused with 1013 while 100 were opened at
once. The web client tries again by itself.

These numbers do **not** tell how production will behave: there every question also crosses
the network between two servers, Pyloros serves other applications, its database and the one
of CyberArche hold more, several people work at once, and the hardware differs. The
condition of 95 % below 50 ms in design D-8 has to be measured from the production host with
`compare`.

To go back, set `local` and restart. Every change made meanwhile is in the rows.

## Enabling the Google Workspace connector (optional)

Disabled by default (the Integrations tab shows "not enabled"). To turn it on,
set all three env vars in Coolify; they are already mapped in `docker-compose.yml`:

- `CYBERARCHE_GOOGLE_CLIENT_ID`, `CYBERARCHE_GOOGLE_CLIENT_SECRET` — from a Google
  Cloud OAuth 2.0 **Web application** client.
- `CYBERARCHE_GOOGLE_REDIRECT_URI` — must exactly match an *Authorized redirect
  URI* on that client, pointing at the API's callback:
  `https://cyberarche.backend.coolify.cyberdynecorp.ai/api/v1/google/callback`
  (locally, your API origin + `/api/v1/google/callback`).

In the [Google Cloud Console](https://console.cloud.google.com/): create/select a
project → **APIs & Services → Enable APIs**: Gmail, Google Calendar, Google
Drive, Google Docs, Google Sheets, Google Slides → **OAuth consent screen**
(add your users as test users, or publish) → **Credentials → Create OAuth client
ID → Web application** → add the redirect URI above → copy the client id/secret.
The connector requests only least-privilege scopes: `gmail.readonly`,
`calendar.events` + `calendar.freebusy`, `drive.readonly` + `documents.readonly`,
`spreadsheets.readonly`, `presentations.readonly` (read-only everywhere except
creating Calendar events).

## Enabling Web Push notifications (optional)

Disabled by default (the "Push notifications" toggle stays inert, and
`GET /api/v1/push/vapid-public-key` returns `""`, which the web app reads as
"push not available"). To turn it on, set all three env vars in Coolify:

- `CYBERARCHE_PUSH_VAPID_PUBLIC_KEY`, `CYBERARCHE_PUSH_VAPID_PRIVATE_KEY` — a
  VAPID (RFC 8292) keypair. Generate one with `web-push generate-vapid-keys`
  (npm's `web-push`), or `vapid --gen` / `py-vapid` from the `py-vapid` package.
  The public key is handed to the browser to subscribe; the private key signs the
  encrypted pushes and must stay secret.
- `CYBERARCHE_PUSH_VAPID_SUBJECT` — a contact `mailto:` (e.g.
  `mailto:admin@cyberdynecorp.ai`) required by push services in the VAPID claim.

With the keys set, the app builds a `push` notification channel: when a user
enables the toggle the browser registers a service worker (`/sw.js`) and stores
its subscription server-side, and enabled notifications (mentions, agent results,
and the digest) are delivered as encrypted Web Push. Subscriptions the push
service reports as expired (404/410) are pruned automatically.

## Deploy

```bash
CLI="python3 ~/.claude/skills/coolify/coolify_cli.py --server cyberdyne"
$CLI deployments ree00p47nytm4iajiqv34u8i --limit 3   # status
curl -s "$COOLIFY_CYBERDYNE_URL/api/v1/deploy?uuid=ree00p47nytm4iajiqv34u8i&force=false" \
  -H "Authorization: Bearer $COOLIFY_CYBERDYNE_TOKEN"
```

## Connecting Claude / ChatGPT to the MCP server

1. Sign in → **Settings & connectors** → create an API key (shown once).
2. In the client's MCP connector config:
   - URL: `https://cyberarche.mcp.coolify.cyberdynecorp.ai/mcp/`
   - Header: `Authorization: Bearer cak_…`

The key authenticates as its owner with exactly that user's permissions and
can be revoked from the same screen.

## Deployment gotchas (learned the hard way)

See the vault note *Infrastructure/Coolify/Coolify Deploy MCP Servers
(FastMCP)* for the full write-up. In short:

- **No `EXPOSE` in the shared backend image.** Docker merges image `EXPOSE`
  with the compose `expose`; the mcp container would advertise two ports and
  Traefik cannot pick one → 502.
- **`CYBERARCHE_MCP_ALLOWED_HOSTS` must not break the health check.** The
  code appends `127.0.0.1[:port]` automatically; without it the DNS-rebinding
  protection refuses the container health check → the container is unhealthy →
  Traefik skips it → 502.
- **The `/mcp/` → `/mcp` redirect is relative on purpose.** An absolute one
  behind Traefik would point at `http://`, and MCP clients strip the
  `Authorization` header on the scheme change: `/health` is green,
  `tools/list` works, but every tool call reports "missing bearer token".
- **The image has uid 1000.** Files in the existing blob volume belong to it.

## Before releasing "the strongest access wins"

A grant on a document used to replace what its user inherits, and could lower it.
It now only adds, so some people gain access with that release. List them first,
with ids and roles only:

```bash
docker exec -i <postgres container> \
  sh -c 'psql -U "$POSTGRES_USER" "$POSTGRES_DB"' < db/reports/grants_below_inherited_role.sql
```

The product owner looks at the result before the release. For a deliberate
restriction, the owner of the document moves it out of the teamspace first. A row
with `inherited_from = creator` gives a creator their own document back, and one
with `may_be_link = t` may only be a leftover of an opened link. The report changes
nothing and the release needs no migration, so going back needs no step: the grants
are still stored and lower access again.

## Migration `0025`: owners of private documents and folders

It adds `owner_id` to `documents` and `folders`, sets it to the creator, and files
sub-documents in the folder of their parent where that changes nobody's access. It
writes every row of both tables in one transaction and keeps them locked meanwhile,
so look at their size first. Rows that other versions insert without an owner
belong to their creator.

Documents and folders that do not fit their folder are left as they are. List them,
with ids only, before or after the migration, with `db/reports/misplaced_items.sql`,
in the same way as the report above. The owner of an item repairs it by moving it.

The web app from before this migration works with the new api. The other way round
is not supported, so deploy the api first or both together.

### Going back past it

Versions from before `0025` run on the migrated database, but judge private items by
`created_by`. Where the owner is someone else, the creator would get access again
and the owner would lose it. Count those items first:

```sql
SELECT 'document' AS item, count(*) FROM documents
WHERE teamspace_id IS NULL AND owner_id <> created_by
UNION ALL
SELECT 'folder', count(*) FROM folders
WHERE teamspace_id IS NULL AND owner_id <> created_by;
```

If there are any, make the owner the creator too. This loses who wrote them, so keep
the list if that matters:

```sql
BEGIN;
UPDATE documents SET created_by = owner_id
WHERE teamspace_id IS NULL AND owner_id <> created_by;
UPDATE folders SET created_by = owner_id
WHERE teamspace_id IS NULL AND owner_id <> created_by;
COMMIT;
```

Do this after stopping the new version, which could otherwise add more. The older
version does not write `owner_id` when it moves something to a private space. Before
the new version comes back, stop the older one and run this, which keeps access as
the older version had it:

```sql
BEGIN;
UPDATE documents SET owner_id = created_by WHERE teamspace_id IS NULL;
UPDATE folders SET owner_id = created_by WHERE teamspace_id IS NULL;
COMMIT;
```

The migration itself stays, and is not applied again.

## Migration `0026`: folder grants

It only adds the table `folder_grants`. A role on a folder covers everything inside
it, and so does owning a private folder: its owner now also has `owner` on items of
other people that were already misfiled inside. Run `db/reports/misplaced_items.sql`
before the release and look at the rows with `other_owner`, whose `folder_owner_id`
gains that access. Rows with `other_teamspace` become readable for the people the
folder is shared with later.

Going back needs no step. Older versions ignore the table, so people lose the shared
folders until the new version is back, when the grants apply again.

## Migration `0027`: queue of access changes

It adds the tables `access_changes` and `access_delivered`, two functions and the
triggers described under "Keeping the relationships up to date". It changes no rows. The
triggers need a short lock on seven tables, so it waits for running transactions.

Going back needs no step. Older versions do not know the tables, and the triggers keep
noting their changes, so nothing is missing when the new version returns. Only the relay
stops, so Pyloros keeps the relationships of that moment until then. No version decides
access by them so far.

If the triggers themselves cause trouble, remove them, with any version running:

```sql
BEGIN;
DROP FUNCTION queue_access_of_row(), queue_access_changes(TEXT, TEXT[]) CASCADE;
DROP TABLE access_changes, access_delivered;
DELETE FROM schema_migrations WHERE name = '0027_access_changes.sql';
COMMIT;
```

Set `CYBERARCHE_ACCESS_SYNC_ENABLED=false` before that. The next start of a version with
the migration applies it again. Then run `access sync`, since changes made in between were
not noted.

## Going back past migration `0023`

Migration `0023` allows the role `annotator`. Versions from before it answer with
an internal error wherever they read such a row, for example in the list of
members. Before deploying one of them, count those rows. Those in `folder_grants`
(migration `0026`) can stay, as these versions do not read that table:

```sql
SELECT 'workspace' AS place, count(*) FROM workspace_memberships WHERE role = 'annotator'
UNION ALL
SELECT 'teamspace', count(*) FROM teamspace_memberships WHERE role = 'annotator'
UNION ALL
SELECT 'document', count(*) FROM document_grants WHERE role = 'annotator';
```

If there are any, turn them into the next lower role, which older versions know:

```sql
BEGIN;
UPDATE workspace_memberships SET role = 'commenter' WHERE role = 'annotator';
UPDATE teamspace_memberships SET role = 'commenter' WHERE role = 'annotator';
UPDATE document_grants SET role = 'commenter' WHERE role = 'annotator';
COMMIT;
```

Count again once the old version runs, since the new one accepts the role until it
stops. Nobody gains access this way, and the roles do not come back by themselves
with the new version. The migration itself can stay: the older versions pass over
its entry in `schema_migrations`, and the wider check does not affect them.

Go back with the api and the web app together. The web app keeps documents
read-only until the api tells it the role, which versions from before `0023` do not.

Migration `0024` needs no step. It only adds the table `annotations`, which older
versions do not read. The annotations are there again with the new version, except
those of documents purged meanwhile.

## Going back to the Python backend

The Python backend is no longer in the repository. Commit `ba683a9` is the last
one that deploys it: set it as the commit of the Coolify app and redeploy.

It reads what the Rust backend wrote: queue, files and encryption are the same,
and so were the migrations up to `0021`. This was tested at commit `1a49af1`
(`scripts/parity/handover.py`), before `0022`.

Migration `0022` does not prevent going back. The old migration script applies
only its own files that `schema_migrations` does not name, so it passes over the
entry for `0022`. That migration only adds the table `share_link_openings`, which
the Python code does not read, and whose rows go when it purges a document. This
follows from the code and has not been tested. Sharing changes, though:

- Whoever has access only because they opened a share link since `0022` loses it
  until they open the link again.
- Opening a link writes a permanent grant again. Revoking the link does not end
  that access, and the Python version cannot list or remove grants. They show up
  in the list of grants after the return to the Rust backend.

Migrations `0023` and `0025` need the steps of the sections above first, and `0024`,
`0026` and `0027` none. This follows from the code and has not been tested either.

This holds until a migration changes or removes something the Python code uses, or
a stored format changes.

## Known follow-ups

- Postgres RLS policies exist but the app connects as the table owner; a
  dedicated non-owner role with `SET app.tenant_id` would make them active
  enforcement rather than defense-in-depth.
- Add the production redirect URI to the `cyberarche-web` OAuth client and
  wire the OIDC auth-code + PKCE flow (password sign-in works today).
- Blob storage is a Docker volume; swap `BlobStoragePort` for S3/MinIO when
  uploads outgrow the host.
