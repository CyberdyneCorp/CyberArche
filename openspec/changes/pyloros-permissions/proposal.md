# Proposal: pyloros-permissions

## Why

After `share-folders-and-documents`, who may do what is decided by CyberArche's own
queries. The organization's other applications decide it in Pyloros, the identity
service, as a graph of relationships. Moving the checks there gives one place to
ask, explain and audit access, and lets later features such as groups build on it.

## What Changes

- CyberArche installs a relationship model in Pyloros and keeps the graph in step
  with its own rows through a durable queue.
- Checks for people of the organization are answered by Pyloros. Share links,
  their expiry and the limit to the organization stay in CyberArche, because
  relationships cannot express them.
- One setting chooses who answers: `local`, `compare` (local answers, Pyloros is
  asked as well and differences are recorded) or `pyloros`.
- When Pyloros gives no answer, the request is refused with 503. Access is never
  granted or denied on an unknown answer.
- A change of access reaches open live connections at once instead of at the next
  20 s check.
- CyberArche's rows stay the record of who was given what. Going back is setting
  `local` and restarting.

## Capabilities

### New Capabilities

- `relationship-permissions`: the graph, its synchronization, decisions,
  comparison, failure behaviour and the way back.

### Modified Capabilities

- `permissions-sharing`: enforcement when the decision service gives no answer.
- `realtime-collaboration`: immediate re-check after a change of access.
- `auth-integration`: permissions of the service client for relationships.

## Non-goals

- New sharing features. Results are the same as with local rules.
- Removing the local rules. They are the comparison and the way back; a later
  change can remove them after a quiet period.
- Groups or whole-organization shares.
- Moving links, comments, annotations or API key rules into Pyloros.

## Impact

- **Database**: additive tables `access_changes`, `access_delivered` and triggers
  on seven tables.
- **Backend**: a relationship port with an HTTP and an in-memory adapter, a relay,
  a second evaluator behind `AccessControl`, a cache, and operator commands.
- **Operations**: the identity service in production must be a Pyloros version
  with relationship permissions, and the service client needs `rebac:manage`,
  `rebac:check` and `rebac:read`. Every document request then depends on Pyloros.
- **HTTP**: no new endpoints. More requests can answer 503.
- **Depends on**: `share-folders-and-documents` pull requests 1 to 6.
