# permissions-sharing Specification (delta)

## ADDED Requirements

### Requirement: Sharing a document reaches only that document
Sharing a document with a user SHALL give them a role on that document and SHALL
NOT make them a member of its workspace.

#### Scenario: Share a document from its dialog
- **WHEN** an owner shares a document with a user as `viewer`
- **THEN** the user SHALL be able to view that document
- **AND** the user SHALL NOT gain a role on the workspace or its other documents

### Requirement: Owners manage document grants
An owner of a document SHALL be able to list its document-level grants, oldest
first, to change their roles, and to remove them. Nobody else SHALL be able to. A
grant that a share link created in the past SHALL be listed like any other.
Removing a grant SHALL leave the access the user inherits or has through a usable
link. Grants and links of a document in the trash SHALL be manageable in the same
way. An owner SHALL NOT be able to lower their own role with a grant.

#### Scenario: List grants
- **WHEN** an owner lists the grants of a document
- **THEN** each grant SHALL show its user, role, and time

#### Scenario: Remove a grant
- **GIVEN** a user whose only access to a document is a grant
- **WHEN** an owner removes the grant
- **THEN** the user SHALL no longer have access to the document

#### Scenario: Remove a grant that does not exist
- **WHEN** an owner removes the grant of a user who has none
- **THEN** the system SHALL answer that it was not found

#### Scenario: Only owners manage grants
- **WHEN** an editor of the document lists or removes its grants
- **THEN** the system SHALL deny it

#### Scenario: End access to a trashed document
- **GIVEN** a trashed document that a user may restore through an `edit` link
- **WHEN** an owner revokes the link
- **THEN** the user SHALL no longer be able to restore or purge the document

#### Scenario: An owner picks themselves
- **WHEN** an owner grants themselves `editor` on their document
- **THEN** the system SHALL refuse it, and they SHALL still be its owner

### Requirement: Access is given only within the organization
The system SHALL give a new role on a document, workspace, or teamspace only to a
user whom the user directory lists as active in the caller's organization. While
the directory cannot answer, or when the caller has no organization, the system
SHALL refuse and store nothing. Changing or removing the role of someone who
already has one SHALL NOT need the directory. Share links SHALL NOT be restricted
this way.

#### Scenario: Invite someone outside the organization
- **WHEN** an owner gives a role on a document, workspace, or teamspace to a user
  id that the directory does not list
- **THEN** the system SHALL refuse it with a validation error

#### Scenario: The directory is unavailable
- **WHEN** an owner invites somebody new while the directory cannot answer
- **THEN** the system SHALL refuse with `503` and store nothing

#### Scenario: Lower a role while the directory is unavailable
- **GIVEN** a user with `editor` on a document
- **WHEN** an owner changes it to `viewer` while the directory cannot answer
- **THEN** the system SHALL change it

## MODIFIED Requirements

### Requirement: Roles on workspaces and documents
The system SHALL support the roles `owner`, `editor`, `commenter`, and `viewer`
on workspaces, teamspaces, and documents. For a document in a teamspace, a
user's effective role SHALL be the strongest of their workspace role, their role
in the document's teamspace, and any document-level grant, except that a
document-level grant SHALL always override the inherited roles. A document with
no teamspace SHALL be private: its effective role SHALL be any document-level
grant, otherwise `owner` for the document's creator, otherwise none — a
workspace role SHALL NOT grant access to a teamspace-less document.

When the user has opened share links to the document that are usable, meaning
neither revoked nor expired, their effective role SHALL be the stronger of the
role above and the strongest permission among those links.

#### Scenario: Inherited access within a teamspace
- **WHEN** a user has `editor` on a workspace and no document-level override
- **AND** the document belongs to a teamspace
- **THEN** the user SHALL have `editor` on that document

#### Scenario: A private document is creator-only
- **GIVEN** a document with no teamspace created by user A
- **WHEN** user B, an editor of the workspace, accesses it
- **THEN** user B SHALL have no access
- **AND** user A SHALL have owner access

#### Scenario: A grant reaches a private document
- **WHEN** the creator grants user B `viewer` on a private document
- **THEN** user B SHALL have `viewer` on it

#### Scenario: Document-level override
- **WHEN** a document grants a user `viewer` while the workspace grants `editor`
- **THEN** the more specific document grant SHALL apply for that document

#### Scenario: Teamspace membership grants access
- **WHEN** a user has no workspace role but is an `editor` of the document's teamspace
- **THEN** the user SHALL have `editor` on that document

#### Scenario: A link adds to a document-level override
- **GIVEN** a user whom a document grant limits to `viewer`
- **WHEN** the user opens a usable `edit` link to that document
- **THEN** the user SHALL have `editor` on it for as long as the link is usable
- **AND** `viewer` afterwards

### Requirement: Shareable links
The system SHALL support shareable links scoped to a permission level
(`view`, `comment`, `edit`), which MAY be revoked and MAY expire. Opening a
usable link SHALL give the user its permission on the document for as long as the
link is usable, and SHALL NOT create a document-level grant. Opening a link SHALL
NOT lower the access the user has otherwise. Opening the same link again SHALL
change nothing. Links SHALL work for users of other organizations.

#### Scenario: Open a view link
- **WHEN** a recipient opens a valid `view` share link
- **THEN** the system SHALL grant read-only access to the shared document

#### Scenario: Revoke a link
- **WHEN** an owner revokes a share link
- **THEN** subsequent use of that link SHALL be denied

#### Scenario: Revoking a link ends the access it gave
- **GIVEN** a user whose only access to a document is a link they opened
- **WHEN** an owner revokes the link, or it expires
- **THEN** the next access check for that user SHALL fail, on every surface

#### Scenario: A creator opens their own link
- **GIVEN** a private document and a `view` link to it
- **WHEN** the creator of the document opens the link
- **THEN** the creator SHALL still be its owner

### Requirement: Shared-with-me listing
The system SHALL list, for the calling user, every document reachable only
through a document-level grant or a usable share link they opened — that is,
documents the user can open but which are not in a workspace or teamspace they
belong to. A private document of another user in the caller's own workspace SHALL
be listed too when the tree of that workspace does not show it to the caller,
because an ancestor or the folder of the document is hidden from them. Each document SHALL be listed once, the latest shared first. Trashed
documents SHALL be excluded. The listing SHALL be scoped to the caller: a grant issued
to another user SHALL NOT appear.

#### Scenario: A grant surfaces the document
- **GIVEN** a document in a workspace the user is not a member of
- **WHEN** the owner grants that user `viewer` on the document
- **THEN** the document SHALL appear in the user's shared-with-me listing

#### Scenario: Workspace members do not see their own documents as shared
- **GIVEN** a user with a workspace role covering a document
- **WHEN** the user requests the shared-with-me listing
- **THEN** the document SHALL NOT appear, because access is inherited, not granted

#### Scenario: A document below a hidden one
- **GIVEN** a private document of user A with a child, in a workspace of user B
- **WHEN** user A grants user B `viewer` on the child only
- **THEN** the child SHALL appear in user B's shared-with-me listing

#### Scenario: Revoked and trashed documents disappear
- **WHEN** a granted document is trashed
- **THEN** it SHALL NOT appear in the shared-with-me listing

#### Scenario: Grants are per-user
- **GIVEN** a document granted to user A
- **WHEN** user B requests the shared-with-me listing
- **THEN** the document SHALL NOT appear for user B

#### Scenario: An opened link surfaces the document
- **GIVEN** a document in a workspace the user is not a member of
- **WHEN** the user opens a usable link to it
- **THEN** the document SHALL appear in the user's shared-with-me listing
- **AND** it SHALL disappear when the link is revoked or expires, unless a grant remains

### Requirement: Comment mentions notify workspace members

The system SHALL create a `mention` notification when a comment mentions a user
who is a member of the document's workspace and may view the document,
identifying the comment's author and the document. A mention is written in the
comment body as an at-sign followed by the user id in brackets. The system SHALL
NOT notify the author for mentioning themselves, and SHALL NOT create a
notification for a mentioned user who is not a member of the document's workspace
or may not view the document.

#### Scenario: A mention notifies a member

- **WHEN** a member adds a comment that mentions another workspace member who may
  view the document
- **THEN** the mentioned member SHALL receive a mention notification for that
  document

#### Scenario: Non-members and self-mentions are ignored

- **WHEN** a comment mentions the author, or a user who is not a workspace member
- **THEN** no notification SHALL be created for that mention

#### Scenario: Members without access to the document are ignored

- **WHEN** a comment on a private document mentions a workspace member who may not
  view it
- **THEN** no notification SHALL be created for that mention
