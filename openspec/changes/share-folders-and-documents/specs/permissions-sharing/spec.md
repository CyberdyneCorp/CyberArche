# permissions-sharing Specification (delta)

## MODIFIED Requirements

### Requirement: Roles on workspaces and documents
The system SHALL support the roles `viewer`, `commenter`, `annotator`, `editor`
and `owner`, shown as Read, Comment, Annotate, Write and Owner, on workspaces,
teamspaces, folders and documents. Each role SHALL include the previous ones. A
user's effective role on a document SHALL be the strongest of: their workspace
role and their role in the document's teamspace, when it has one; `owner`, when
the document has no teamspace and the user owns it; their grants on the folders
that contain it, at any depth; `owner`, when a private folder that contains it is
theirs; their document-level grant; and the usable share links they opened. No
source SHALL lower the access that another gives. A document with no teamspace
SHALL be private: a workspace role SHALL NOT grant access to it. On a document
of another organization a user SHALL have no role, whatever grant or link they
hold.

#### Scenario: Inherited access within a teamspace
- **WHEN** a user has `editor` on a workspace and no document-level grant
- **AND** the document belongs to a teamspace
- **THEN** the user SHALL have `editor` on that document

#### Scenario: A private document is creator-only
- **GIVEN** a document with no teamspace and no folder, created and owned by user A
- **WHEN** user B, an editor of the workspace, accesses it
- **THEN** user B SHALL have no access
- **AND** user A SHALL have owner access

#### Scenario: A grant reaches a private document
- **WHEN** the owner grants user B `viewer` on a private document
- **THEN** user B SHALL have `viewer` on it

#### Scenario: Document-level override
- **WHEN** a document grants a user `viewer` while the workspace or a folder that
  contains it gives `editor`
- **THEN** the grant SHALL NOT reduce access and the user SHALL have `editor` on
  that document

#### Scenario: A higher document grant raises access
- **WHEN** a user has `viewer` from a folder and `editor` from a document grant
- **THEN** the user SHALL have `editor` on that document
- **AND** `viewer` on the other documents of the folder

#### Scenario: Teamspace membership grants access
- **WHEN** a user has no workspace role but is an `editor` of the document's teamspace
- **THEN** the user SHALL have `editor` on that document

#### Scenario: Annotator sits between commenter and editor
- **WHEN** a user has `annotator` on a document
- **THEN** the user SHALL be able to read, comment and annotate
- **AND** SHALL NOT be able to change its content, title or place

### Requirement: Shared-with-me listing
The system SHALL list, for the calling user, the documents they can open through a
document-level grant or a usable share link, and the topmost folders they can open
through a folder grant, leaving out what they reach through a workspace or
teamspace role or own. A document inside a listed folder SHALL NOT be listed on
its own. Trashed documents SHALL be excluded. The listing SHALL be scoped to the
caller: a grant issued to another user SHALL NOT appear.

#### Scenario: A grant surfaces the document
- **GIVEN** a document in a workspace the user is not a member of
- **WHEN** the owner grants that user `viewer` on the document
- **THEN** the document SHALL appear in the user's shared-with-me listing

#### Scenario: A shared folder is listed once
- **GIVEN** a folder with a sub-folder and documents
- **WHEN** the owner shares the folder with a user
- **THEN** the folder SHALL appear in that user's listing
- **AND** its sub-folder and documents SHALL be reached by opening it

#### Scenario: Workspace members do not see their own documents as shared
- **GIVEN** a user with a workspace role covering a document
- **WHEN** the user requests the shared-with-me listing
- **THEN** the document SHALL NOT appear, because access is inherited, not granted

#### Scenario: Revoked and trashed documents disappear
- **WHEN** a granted document is trashed, or its grant is removed
- **THEN** it SHALL NOT appear in the shared-with-me listing

#### Scenario: Grants are per-user
- **GIVEN** a document granted to user A
- **WHEN** user B requests the shared-with-me listing
- **THEN** the document SHALL NOT appear for user B

### Requirement: Shareable links
The system SHALL support shareable links scoped to a permission level
(`view`, `comment`, `edit`), which MAY be revoked and MAY expire. Opening a
usable link SHALL give the user its permission on the document for as long as the
link is usable, and SHALL NOT create a document-level grant. Opening a link SHALL
NOT lower the access the user has otherwise. Opening the same link again SHALL
change nothing. Links SHALL work only for users of the document's organization,
including links that others opened before this rule.

#### Scenario: Open a view link
- **WHEN** a recipient in the organization opens a valid `view` share link
- **THEN** the system SHALL grant read-only access to the shared document

#### Scenario: A link does not open outside the organization
- **WHEN** a user of another organization opens a usable link
- **THEN** the system SHALL refuse as for an invalid link and store nothing

#### Scenario: A link opened outside the organization before
- **GIVEN** a user of another organization who opened a link while that was possible
- **WHEN** they access the document
- **THEN** they SHALL have no access, on every surface

#### Scenario: A grant held outside the organization
- **GIVEN** a user of another organization who holds a document-level grant
- **WHEN** they access the document, whatever the role of the grant
- **THEN** the system SHALL answer as for a document that does not exist
- **AND** an owner SHALL still see the grant and be able to remove it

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

### Requirement: Comment mentions notify workspace members

The system SHALL create a `mention` notification when a comment mentions a user
who can read the document, identifying the comment's author and the document. A
mention is written in the comment body as an at-sign followed by the user id in
brackets. The system SHALL NOT notify the author for mentioning themselves, and
SHALL NOT create a notification for a mentioned user who cannot read the document.

#### Scenario: A mention notifies a member

- **WHEN** a member adds a comment that mentions another user who can read the
  document
- **THEN** the mentioned user SHALL receive a mention notification for that
  document

#### Scenario: A person with only a share is notified

- **WHEN** a comment mentions a user whose only access is a folder grant above the
  document
- **THEN** that user SHALL receive a mention notification

#### Scenario: Non-members and self-mentions are ignored

- **WHEN** a comment mentions the author, or a user who cannot read the document
- **THEN** no notification SHALL be created for that mention

## ADDED Requirements

### Requirement: Invite members of the organization
An authorized user SHALL invite members of their organization to a workspace,
teamspace, folder or document with a chosen role. Before giving a user access or a
higher role, the system SHALL verify with the organization directory that the user
is an active member of the caller's organization, whatever the client sent. The
invite UI SHALL let the inviter pick the user by searching for an email. It SHALL
NOT offer to enter a user id. Lowering or removing access SHALL NOT need the
directory.

#### Scenario: Invite as commenter
- **WHEN** an owner invites a member of the organization as `commenter`
- **THEN** the invited user SHALL be able to view and comment but not edit

#### Scenario: Invite by picking from the directory
- **WHEN** an owner searches the org directory in the share dialog and selects
  a user
- **THEN** the invite SHALL target the selected user's id without the inviter
  typing it

#### Scenario: Someone outside the organization is refused
- **WHEN** an owner sends an invitation for a user id that is not an active member
- **THEN** the system SHALL answer with a validation error and store nothing
- **AND** the answer SHALL be the same whether or not such an account exists

#### Scenario: The directory cannot be reached
- **WHEN** an owner invites a user and the directory gives no answer
- **THEN** the system SHALL answer 503 and store nothing

#### Scenario: Access is removed during an outage
- **GIVEN** the directory cannot be reached
- **WHEN** an owner lowers a role or removes a grant
- **THEN** the change SHALL be made

#### Scenario: A role is raised
- **GIVEN** a user with `viewer` who is no longer an active member
- **WHEN** an owner gives them `editor`
- **THEN** the system SHALL answer with a validation error and keep `viewer`

#### Scenario: An owner of another organization
- **GIVEN** a user of another organization who holds an `owner` grant on a document
- **WHEN** they invite someone of their own organization
- **THEN** the system SHALL answer as for a document that does not exist

#### Scenario: Personal account
- **WHEN** a user without an organization invites someone
- **THEN** the system SHALL answer with a validation error

### Requirement: Share a folder
An owner of a folder SHALL be able to give a member of the organization a role on
it, change that role, remove it and list the grants. A folder grant SHALL apply to
the folder and to every folder and document inside it, at any depth, including
those added later and the sub-documents of its documents. A person who is not an
owner SHALL NOT share a folder or see its grants. Removing a grant SHALL take
effect at the next check on every surface.

#### Scenario: Nested content is covered
- **GIVEN** a folder that contains a folder with a document
- **WHEN** the owner shares the outer folder with a user as `editor`
- **THEN** the user SHALL be able to edit the document over HTTP, the live
  connection and MCP

#### Scenario: Content added later is covered
- **GIVEN** a folder shared with a user
- **WHEN** a document is created in it
- **THEN** the user SHALL have the folder's role on that document

#### Scenario: Access ends with the grant
- **GIVEN** a user whose only access to a document is a folder grant
- **WHEN** the owner removes the grant
- **THEN** the next request for the document SHALL be refused
- **AND** an open live connection to it SHALL be closed at its next check

#### Scenario: An editor cannot share
- **WHEN** a user with `editor` on a folder tries to share it
- **THEN** the system SHALL deny the request

### Requirement: Owners see who has access
An owner of a folder or document SHALL be able to list the people with access to
it and, for each, every source of that access with its role. The name of a source
the caller cannot read SHALL be withheld.

#### Scenario: Remaining access is visible
- **GIVEN** a user with `editor` from a folder and `viewer` on a document in it
- **WHEN** the document's owner lists who has access
- **THEN** the user SHALL appear with `editor` and both sources

### Requirement: Filtering lists costs a fixed number of queries
The system SHALL decide access for a list of documents or folders with a number of
database queries that does not grow with the length of the list.

#### Scenario: Long and short lists
- **WHEN** access is decided for 1 document and for 200 documents
- **THEN** both SHALL use the same number of queries

### Requirement: A document carries the caller's role
Reading a document SHALL return the caller's own effective role on it, so a client
can offer only what the caller may do.

#### Scenario: Different people read the same document
- **GIVEN** a document that one user owns and another may only view
- **WHEN** each of them reads it
- **THEN** the first SHALL receive `owner` and the second `viewer`

## REMOVED Requirements

### Requirement: Invite collaborators
**Reason**: It allowed any user id, also as a fallback when the directory failed. People
outside the organization cannot be invited.
**Migration**: Replaced by "Invite members of the organization". Existing
grants to them stay stored and give no access.
