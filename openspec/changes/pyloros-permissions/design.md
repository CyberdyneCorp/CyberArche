# Design: pyloros-permissions

## Context

Pyloros keeps one graph per client: a model (types, relations, permissions),
relationships ("user U is `viewer` of folder F", "folder F has `parent` folder G")
and checks. What matters here:

- A permission is the union of its proofs. Nothing can deny.
- A check follows up to 16 relationships and 1,024 work units. Past that it gives
  no answer (503), which is not a denial.
- `check/bulk` takes one user and up to 100 items and evaluates them one after the
  other. An item can be `unavailable` on its own.
- `relationships/batch` applies up to 100 writes and deletes atomically. Repeating
  one is harmless. An unknown user makes the batch 422.
- After a successful write, a new check sees it.
- Relationships do not expire.
- Users are account UUIDs. Deleting an account removes its relationships.

Rustdrive runs on the same service: grants queued in the same transaction, bulk
checks of 25, a 5 s cache, 503 on no answer. It has no second evaluator, so its
request path has to undo a grant it cannot deliver. CyberArche has working local
rules, which allow a simpler and safer path.

## Goals / Non-Goals

**Goals**

- The same answers as the local rules, shown before switching.
- A removal of access takes effect at once, whether or not Pyloros has it yet.
- No access on an unknown answer.
- Going back without data work.

**Non-Goals**: see the proposal.

## Decisions

### D-1: Model

`deploy/pyloros/rebac-model.json`:

| Type | Roles | `parent` is a | `teamspace` is a |
| --- | --- | --- | --- |
| `workspace` | `owner`, `editor`, `annotator`, `commenter`, `viewer` | | |
| `teamspace` | the same | `workspace` | |
| `folder` | the same | `folder` | `teamspace` |
| `document` | the same | `folder` | `teamspace` |

Each type has the permissions `read`, `comment`, `annotate`, `write`, `manage`. A
permission is proved by its own role, by any stronger role, or by what the item is in:

```json
"annotate": [
  {"relation": "owner"}, {"relation": "editor"}, {"relation": "annotator"},
  {"via": "parent", "permission": "annotate_inside"},
  {"via": "teamspace", "permission": "annotate"}
]
```

`workspace` has no `via` proofs, and `teamspace` asks its workspace for the same
permission.

**What a folder passes on.** A folder also has `read_inside` to `manage_inside`: what it
gives on everything inside it. They are proved by the roles on the folder, its private
owner included, and by the same permission on the folder above, but not by its teamspace.
The local rules work the same way: grants reach down through folders, while the roles of a
teamspace and its workspace count only for the items that are in it themselves.

This matters for items in a folder of another teamspace or owner, which exist from before
places were checked (`db/reports/misplaced_items.sql`). If a folder passed on the roles of
its teamspace, those people could read a colleague's private document in it. A folder
nested in one of another teamspace would lose its own members.

| Row | Relationship |
| --- | --- |
| `workspace_memberships`, `teamspace_memberships`, `folder_grants`, `document_grants` | user is `<role>` of the object |
| teamspace | `parent` its workspace |
| folder or document in a folder | `parent` that folder |
| folder or document in a teamspace | `teamspace` that teamspace, also when it is in a folder |
| private folder or document | its owner (`owner_id`) is `owner` |

So the relationships of an object follow from its own row and its own grants alone. A
private item has no `teamspace`, so a workspace role does not reach it. Object ids are
CyberArche's own. They are never reused.

The longest path, a document 10 folders deep to a person with a grant on the outermost
folder, has 11 relationships. Folders deeper than 10 from before the limit must be gone before
switching (the check in D-8 fails otherwise).

### D-2: What stays in CyberArche

`AccessControl::document_roles` remains the only entry point:

```
same organization:   strongest of Pyloros's answer and usable opened links
other organization:  no access
```

Links expire and can be revoked for everyone at once; a relationship can do
neither. Someone of another organization has no access, whatever relationship they
hold, so Pyloros is not asked for them.

The tenant of the item is read from CyberArche's row before any check.

What is known of a role has a lower and an upper end. They differ when a check got no
answer. A rule is met when the lower end meets it, denied when the upper end does not, and
otherwise there is no answer. So a link that suffices works without Pyloros (D-7), and a
role that is not known for certain is never taken for a lower one.

Which list shows an item ("shared with me" or the tree) still follows from the rows, since
the graph does not tell where access comes from. Whether it is shown at all does not.

### D-3: Changes are queued as "this object changed"

```sql
CREATE TABLE access_changes (
    object_type TEXT NOT NULL,
    object_id   TEXT NOT NULL,
    version     BIGINT NOT NULL DEFAULT 1,
    priority    SMALLINT NOT NULL DEFAULT 0,
    changed_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    lease_until TIMESTAMPTZ,
    lease_token TEXT,
    attempts    INTEGER NOT NULL DEFAULT 0,
    retry_at    TIMESTAMPTZ,
    last_error  TEXT,
    PRIMARY KEY (object_type, object_id)
);
CREATE TABLE access_delivered (
    object_type   TEXT NOT NULL,
    object_id     TEXT NOT NULL,
    relationships JSONB NOT NULL,
    is_confirmed  BOOLEAN NOT NULL,
    PRIMARY KEY (object_type, object_id)
);
```

Triggers on the four grant and membership tables and on `teamspaces`, `folders`
and `documents` add or bump the object's row, in the transaction of the change.
On `documents` and `folders` only insert, delete and changes of folder, teamspace
or owner count, so saving a title or trashing queues nothing. No trigger looks at other
rows, so a change of many rows stays about as fast as without them.

The relay handles one object at a time:

1. Lease the object for 30 s and note `version`.
2. Read its rows and compute the relationships it should have (none if deleted). What
   was there comes from `access_delivered`, or from Pyloros if there is no row.
3. Store in `access_delivered` the union of what was there and what will be
   written, **before** sending, so a crash cannot leave a relationship nobody
   remembers. It is stored as not confirmed, since a crash can also leave some of it
   unwritten.
4. Send the difference, removals first, in batches of up to 100, renewing the lease
   before each. After an attempt that was not confirmed, send everything it should have.
5. Store what was sent as delivered and confirmed, and delete the queue row if `version`
   is unchanged. Otherwise the object is handled again.

Every attempt starts from the current rows, so order between changes does not
matter and a repeated delivery is harmless.

*Why triggers.* Deleting a folder, teamspace or workspace removes grants through
foreign keys, which application code does not see, and the repositories have no
shared transaction in which to queue. These are the first triggers in this
database, so they contain one insert each and are covered by port-contract tests.
*Alternative*: a log of operations as in Rustdrive. It needs commit order per
object, undoing, and a separate backfill and repair. Here all of them are "queue
the object".

A failed attempt sets `retry_at` only if `version` is unchanged. A change made during it
is due at once, since nobody has tried it yet.

**Errors.** No connection, 5xx or 429: retry after 1 s, doubling up to 5 min. A 422
naming one relationship: that person has no account; it is left out, logged with
ids and tried again by the daily comparison. Any other 4xx: retry at the slowest
pace and raise an alert, never drop. If it concerns the client or the model and not one
object, all deliveries pause for 5 min.

**Metrics.** The backend has no endpoint for metrics. The relay logs the state of the
queue each minute as fields of one line, as an error when a change waits for more than
5 min.

### D-4: What a request does

After the change is committed, the request tries to deliver its own object for up
to 2 s and then answers with success either way. It does not undo: the row is the
truth and the relay continues every second. A new document is the exception, see below.

- Each use case calls `AccessControl::changed` with the object right after it stored a
  change, before anything else that needs access. The limit is per change, so an import of
  many documents waits for each. What belongs to the change and needs no access is stored
  before the wait, since a client that gives up ends the request.
- A move among the siblings changes no access, so nothing is delivered or announced.
- A failed attempt is not repeated in the request, except for a new object: nobody has
  access to it yet, so its creator could not go on. If a relay has the object leased, the
  request waits for it.
- A new document that is not delivered in time is removed again, and the request ends with
  503. Otherwise its creator would be refused (403) until the relay has delivered it:
  imports, templates, meeting notes and agents would stop halfway, leave an empty document,
  and leave another one when they are repeated. New workspaces, teamspaces and folders stay.
- An attempt that takes longer goes on after the answer. Stopped halfway it would keep the
  relay from the object until its lease ends.
- What else a change queues, such as the documents of a teamspace that is deleted, is left
  to the relay.
- Checks and deliveries of a process share the count of failures (D-7), so a request does
  not wait for a Pyloros that is known to be down.

While any row of `access_changes` with `priority = 0` exists for an object or
something above it, the answer is **the lower of Pyloros's and the local role**.

- Access removed: the local role is lower, so it takes effect at once.
- Access given: Pyloros is lower until it has the relationship, normally before
  the request returns.

A trigger that finds a backfill entry (`priority = 1`) sets it to 0.

The look-up is a query of its own for each decision, before Pyloros is asked. Afterwards
would be too late: a change delivered in between would be neither in the queue nor in the
answer. Only if any change is queued at all, a second query follows the folders above the
items: PostgreSQL needs 17 ms to prepare it for a list of 200 documents. The
local rules are read only for the items that a change concerns, and after Pyloros. Share
links are added after lowering, since Pyloros does not know them.

### D-5: Asking efficiently

- For one document, one bulk call with the five permissions gives the role.
- To filter a list, only the needed permission is asked. First the distinct
  containers of the list: teamspaces for the permission itself, folders for the one that
  ends in `_inside`. A document in a permitted container needs no question of
  its own. Of the rest, only private documents of the caller and documents with a
  grant to the caller are asked, which CyberArche knows from its rows. All others
  have no relationship that could give access.
- A list of folders shows a role for each, so the five permissions are asked, in the same
  way.
- 25 items per call, at most 4 calls at once for a request, 32 for the process.
- `lookup-resources` is not used in requests: it gives no answer for people with
  more than 10,000 objects.
- Timeouts: 1 s for a call, 3 s for all checks of one decision or list. After a failed
  call the rest of them is not asked, since the answer is 503 anyway.

A list of 200 documents in 10 folders of one teamspace costs one call.

### D-6: Cache

Each process remembers allow and deny for 5 s, by user, object and permission,
with at most 100,000 entries. No answer is never remembered.

After every change of access the process publishes `access_changed` with the
workspace id on Redis. Every process then drops that workspace's entries, and for
3 s does not store new ones, since a check may still be reading the old graph. A
counter keeps an answer that was under way during a drop from being stored. If the
Redis subscription breaks, everything is dropped and nothing is stored until it is
back.

Not cached: live connection checks, sharing and moving, and everything while a
change is queued (D-4). In the worst case, a lost Redis message, a removed grant
works for 5 s more on another process for reading and editing over HTTP.

- The cache and the messages exist only while `pyloros` decides.
- The 5 s count from before the question, not from the answer, and entries belong to the
  workspace of the object that was asked about.
- A process applies its own change directly and not through Redis, so it knows of it even
  if Redis is down. Publishing takes 1 s at most, and a failure is only logged.
- A change of a folder or teamspace names the workspace of everything inside it, since old
  items can be in a folder of another workspace. For a deletion this is looked up before,
  for a teamspace also in the folders that are deleted with it.
- The message is sent when the delivery is done, but after 250 ms at the latest: access that
  is removed ends without the delivery (D-4). After a longer delivery it is sent once more,
  since given access works only then. What the relay delivers later is not announced.
- Revoking a share link is announced as well. Opening one is not, nor is putting a document
  in the trash, which concerns no role. A new object is not either: nothing was decided
  about it yet, and an import would have all connections checked for each document.
- Sharing, moving, managing members and deleting containers ask anew for the right to do so.
- Not named: the documents of another workspace below a moved document, and items in the
  trash. For them the 5 s and the 20 s of D-10 apply.

### D-7: No answer

| Situation | Result |
| --- | --- |
| Pyloros unreachable, timeout, 5xx, `unavailable`, model missing | 503 `UpstreamUnavailable`; nothing cached |
| Some items of a list have no answer | 503 for the list, never a shorter list |
| Opening a live connection | close with "try again" |
| Open live connection at its check | close with "try again" (1013); the client keeps its edits and reconnects |
| Client credentials refused | the same, and an alert |
| Access already sufficient through a link | allowed, since CyberArche knows it |
| A change is queued and the local rules deny | denied: the lower of both is known |
| MCP tool | an error result that says to try again |
| Comment that mentions people | 503 before it is stored, so that repeating it leaves one comment |
| Creating a document that Pyloros does not take within 2 s | 503, and the document is removed (D-4) |
| A user id that is no UUID, as in a comment that mentions nobody | no access: Pyloros refuses the question, since no account can have the id |
| Scheduled agent, before it starts or while its new document cannot be delivered | the run waits 5 minutes and is not used up |
| Agent that is already running | its tool reports the error; a run that cannot go on is recorded as failed |
| Job of a worker | queued again and tried every 5 s, for a day at least |
| Reminders, digests, own notifications, list and names of workspaces | need no decision and go on |
| The answer tells the caller's role: `GET /documents/{id}`, a live connection | 503 or "try again", also with a link: the person may have more than the link gives |

There is no automatic fallback to the local rules. It would be a second
authority that takes over at an unplanned moment, and it would hide the failure.
Falling back is a decision of an operator (D-9). After 5 failures in a row a
process stops asking for 2 s, so that requests fail fast.

A check that has no service token waits for one within its own limit of 1 s. The token is
fetched on its own for up to 10 s and kept, however many checks give up meanwhile. It is
replaced from 30 s before it ends, during which the old one is still used.

Consequence: while Pyloros is down, documents cannot be opened. Nobody can give or remove
access either, since the right to do so is a decision itself. Only what is stored before
the outage, or by the database itself, takes effect during it. Signed-in sessions
already depend on it for new tokens. The product owner accepted this on 2026-12-25.

### D-8: Backfill and comparison

**Backfill.** `cyberarche access sync` queues every object with
`priority = 1`, after which the relay works through them behind normal changes.
For these objects it forgets what was delivered, so that the relay asks Pyloros.
It can be repeated or interrupted at any time. Priority 1 rows do not trigger D-4,
since the mode is not `pyloros` yet; the switch check requires none left.

**Daily comparison.** At 03:00 UTC one process reads the relationships of each object
from Pyloros, compares them with the rows and queues the ones that differ, as the
backfill does. It finds late writes of timed-out requests and manual changes.

**`compare` mode.** The local rules answer. For 10 % of checks (configurable), and
every check that a change request makes, Pyloros is asked afterwards without
delaying the response. A difference is asked again after 3 s and skipped while
something is queued. What remains is logged with ids, both roles and the sources
of the local role, never titles or emails. Metrics count equal, different and no
answer, with the time taken.

- A change request is an HTTP request with a method other than `GET`, `HEAD` or `OPTIONS`,
  or an MCP tool that writes. Live connections are compared by chance.
- Both sides are compared without share links, which would hide differences.
- The second look reads the rows, the queue for the object and all that gives access to it,
  the graph, and the rows again. A change is queued as it is stored and leaves the queue
  once it is delivered, so in this order a difference is not a change under way.
- Requests leave a note for 4 workers and never wait. At most 10,000 objects wait; a
  decision that finds no room is counted and not compared.
- A process logs at most 100 differences a minute, and its counts once a minute. Why there
  is no answer is logged once a minute for a refusal and once for a failure.
- The checks of people whom a changing request mentions belong to that request.

**Full comparison.** `cyberarche access verify` compares both answers for
every pair of a person with any access and an object in their workspaces, plus as
many random pairs elsewhere in the organization. The people are those of the rows and
those that Pyloros has on the objects, so it also finds someone whose removal did not
arrive. What is in a folder or teamspace that a person has a role on counts as theirs in
any workspace. It asks about every object itself, so it also finds relationships that no
row calls for. It exits 1 on any difference, and when something stays queued, gets no
answer or cannot be read. User ids that are no UUID are listed and
not compared.

**Switching needs all of these**

- `access verify` has no differences, with nothing queued.
- 7 days in `compare` with no unexplained difference.
- Fewer than 1 in 10,000 checks without an answer.
- 95 % of single checks below 50 ms, measured from the production host.
- No folder deeper than 10; every stored user id is a UUID, or is listed and
  accepted.

### D-9: The setting and the way back

`ACCESS_DECISIONS=local|compare|pyloros`, `local` by default. Without Pyloros
configured, or with the backend in memory, `compare` and `pyloros` stop the start with a
clear message. Pyloros being down does not. `pyloros` with `ACCESS_SYNC_ENABLED=false` is
logged as an error, since changes that a request cannot deliver would then wait forever.

To go back, set `local` and restart. The rows were never moved, so nothing has to
be copied, and changes made meanwhile are there. The queue keeps running, so a
second attempt needs no backfill. To stop it too, set
`ACCESS_SYNC_ENABLED=false`; the next activation starts with `access sync`.

During a rolling restart both modes answer side by side. That is safe, since both
follow the same rows and D-4 covers the delay. A process with `local` announces no changes,
so until it is gone the others notice them within the 5 s of D-6 and the 20 s of D-10.

### D-10: Live connections

The 20 s check of the running change stays. In addition each process listens to
`access_changed` and checks its connections of that workspace again, spread over
1 s. The checks bypass the cache. A connection that lost access closes with
"forbidden"; one whose level changed gets the `access` message. If the message is
lost, the 20 s check does it.

- Changes that arrive before that extra check are covered by it.
- Each edit that a client sends is such a check too, so it asks Pyloros. Its delay is
  measured in `docs/deployment.md`.
- The web client needs no change for 1013: it goes offline, keeps the document with the
  edits that were not confirmed, connects again with growing pauses and then sends them.

### D-11: Setup

`cyberarche access setup` installs the model and reads it back. With
`--check` it changes nothing and exits 1 when the installed model differs, the
client lacks a permission, or relationships are not supported. A process in
`compare` or `pyloros` mode runs the check at start and logs an error; it does not
install.

Model changes are ordered: add types, relations and permissions first, then deploy
code that uses them, then write relationships. Removing goes the other way round.
Pyloros refuses a model that existing relationships do not fit, but does not
protect a permission that the code still asks for. `--check` does.

CyberArche uses the client credentials it already has for the directory. The model
belongs to that client, so staging and production need different clients.

### D-12: Tests

The port-contract suite runs against the in-memory evaluator and, when
`PYLOROS_TEST_URL` is set, a real Pyloros. The whole use-case suite runs a second
time over the graph evaluator fed by the relay (`tests/use_cases_over_the_graph.rs`), so
every rule of the first change is tested on both. A property test creates random trees,
grants, links and moves in two organizations and compares both evaluators, also over a
real Pyloros with `PYLOROS_TEST_URL`.

## Risks / Trade-offs

- [Pyloros becomes a dependency of every document request] → fast failure, alert,
  documented switch back; accepted by the product owner on 2026-12-25.
- [Two evaluators can drift apart] → both suites and the comparison run until the
  local rules are removed.
- [Slower requests] → containers first, 5 s cache, measured in `compare` before
  switching. Published figures are around 5 ms on a local connection; the network
  between the two servers is not measured.
- [Triggers are invisible in application code] → one file, one test per table, and
  a note in `docs/deployment.md`.
- [A long outage grows the queue] → at most one row per object.
- [A backlog of one large move: thousands of documents] → only a change of
  teamspace or owner queues the contents. Each document then needs a call, because it has
  its own relationship to the teamspace. The relay may combine them in batches of 100.

## Migration Plan

1. Give the production client `rebac:manage`, `rebac:check` and `rebac:read`. The
   production identity service has the endpoints and lists these scopes (checked on
   2026-12-25, without signing in).
2. Deploy pull requests 1 and 2, run `access setup`, then `access sync`.
3. Deploy pull request 3 and set `compare`. Fix what it finds.
4. Deploy pull request 4. When D-8 is met, set `pyloros` first in staging, then in
   production, and watch refusals and 503 for a day.
5. Way back at any point: D-9.
