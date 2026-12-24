# Tasks: fix-sharing-access

## 1. Access through links

- [x] 1.1 Migration `0022_share_link_openings`
- [x] 1.2 `ShareLinkRepository`: record openings, and list them by document and by user; memory and PostgreSQL adapters, contract tests
- [x] 1.3 `AccessControl::document_role`: the stronger of the standing role and the usable opened links
- [x] 1.4 Opening a link records an opening and writes no grant
- [x] 1.5 "Shared with me" includes documents reached through usable links, once each
- [x] 1.6 Regression tests: revoked and expired links, own link, link next to a grant, HTTP and MCP

## 2. Grants

- [x] 2.1 `MembershipRepository`: list and remove the grants of a document; both adapters, contract tests
- [x] 2.2 `GET /documents/{id}/grants` and `DELETE /documents/{id}/grants/{user_id}`, owner only, and their API description

## 3. Live connections

- [x] 3.1 Check access with every ping; close with 4403, 4404, or 1013 when the check fails or takes too long
- [x] 3.2 Regression tests: revoked link, removed member, trashed document, failing and hanging check

## 4. Listings

- [x] 4.1 Children and trash return only what the caller may view; positions still count every sibling

- [x] 4.2 Breadcrumbs leave out hidden folders and ancestors
- [x] 4.3 "Shared with me" lists private documents that the workspace tree hides

## 5. Web

- [x] 5.1 The Share dialog of a document grants a role on that document instead of inviting to the workspace
- [x] 5.2 The Share dialog lists the grants and lets the owner change and remove them

- [x] 5.3 A token refresh keeps the sharing view model; confirmations take the focus

## 6. Closing related gaps

- [x] 6.1 Moving a document between containers needs a role that is not from a link or grant, and edit rights on a target in its workspace
- [x] 6.2 New roles on documents, workspaces and teamspaces only within the organization, refused while the directory cannot answer; no lowering of one's own role, manageable in the trash
- [x] 6.3 Mentions notify only members who may view the document

## 7. Docs

- [x] 7.1 `docs/deployment.md`: going back to the Python backend after `0022`
