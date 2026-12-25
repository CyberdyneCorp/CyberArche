# Tasks: pyloros-permissions

Each section is one pull request that can ship on its own, in this order. Until
section 5 nothing changes for users.

## 1. Pull request: port, model and setup

- [x] 1.1 Relationship port: write batch, check, bulk check, read relationships, read and write model; typed results that tell "denied" from "no answer"
- [x] 1.2 `deploy/pyloros/rebac-model.json` and the function that turns rows into relationships, with a test for each row of the table in the design
- [x] 1.3 In-memory evaluator with the limits of Pyloros (16 relationships, 100 items)
- [x] 1.4 HTTP adapter with timeouts, limited concurrency and fast failure; tests against a fake server for 401, 403, 409, 422, 429, 5xx, timeout and partial answers
- [x] 1.5 Port-contract suite for both, and for a real Pyloros when `PYLOROS_TEST_URL` is set
- [x] 1.6 `access setup` and `access setup --check`
- [x] 1.7 Deployment docs: permissions of the client, settings, order of model changes

## 2. Pull request: synchronization

- [ ] 2.1 Migration: `access_changes`, `access_delivered`, triggers
- [ ] 2.2 Contract test for each table: insert, update, delete, cascade from folder, teamspace and workspace; saving a title queues nothing
- [ ] 2.3 Relay in the background process with lease, difference, retry and handling of unknown accounts
- [ ] 2.4 Tests that stop the relay after each step and check the final graph; two relays at once; a change during delivery; an object with more than 100 people
- [ ] 2.5 `access sync` and the daily comparison
- [ ] 2.6 Metrics and alert: age of the oldest queued change, attempts, refused relationships
- [ ] 2.7 Without Pyloros configured, the relay does not run and `ACCESS_SYNC_ENABLED` is off

## 3. Pull request: second evaluator and comparison

- [ ] 3.1 Graph evaluator behind `AccessControl`, with containers first and links and the limit to the organization decided locally
- [ ] 3.2 `ACCESS_DECISIONS` with `local` and `compare`; `pyloros` is refused at start until section 4
- [ ] 3.3 Comparison after the response, second look after 3 s, logs without personal data, metrics
- [ ] 3.4 `access verify`
- [ ] 3.5 Run the use-case suite over both evaluators; property test over random trees
- [ ] 3.6 Test that a failing or slow Pyloros changes neither answers nor response times in `compare`

## 4. Pull request: cache, queue rule and live connections

- [ ] 4.1 Cache with expiry, drop by workspace, quiet period and counter
- [ ] 4.2 `access_changed` on Redis after grants, memberships, moves, ownership changes and deletions
- [ ] 4.3 Lower of both answers while a change is queued; test removal of access with Pyloros unreachable and with the relay stopped
- [ ] 4.4 Delivery within the request, up to 2 s
- [ ] 4.5 503 for no answer over HTTP and MCP; a list never answers partially
- [ ] 4.6 Immediate check of live connections; tests for lost access, changed level, lost Redis message and no answer
- [ ] 4.7 Allow `pyloros` as a setting; load test for opening, listing 200 documents and 100 live connections

## 5. Pull request: switch (needs decision 4)

- [ ] 5.1 Record in the pull request that each condition of design D-8 is met, with numbers
- [ ] 5.2 Try the way back in staging: switch, change grants, stop Pyloros, set `local`, check access
- [ ] 5.3 Operator instructions for an outage and for going back in `docs/deployment.md`
- [ ] 5.4 Set `pyloros` in the deployment configuration
