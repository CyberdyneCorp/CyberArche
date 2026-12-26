# relationship-permissions Specification (delta)

## Purpose

Access decisions by the relationship graph in Pyloros: how it follows the stored rows, what happens without an answer, and how to switch to it and back.

## ADDED Requirements

### Requirement: Access is decided by the relationship graph
With `ACCESS_DECISIONS=pyloros` the system SHALL decide access of people of the
item's organization by asking Pyloros, and SHALL combine the answer with their
usable share links. People of other organizations SHALL have no access
and SHALL NOT be asked about. The result SHALL be the same as with the
local rules.

#### Scenario: Folder access reaches a nested document
- **GIVEN** a folder 9 levels above a document, shared with a user as `annotator`
- **WHEN** the user's level on the document is decided
- **THEN** it SHALL be `annotator`

#### Scenario: A private document in a folder of a teamspace
- **GIVEN** a private document that is in a folder of a teamspace
- **WHEN** the level of a member of that teamspace on the document is decided
- **THEN** access SHALL be denied, unless the document or a folder above it is shared
  with them

#### Scenario: A folder in a folder of another teamspace
- **GIVEN** a folder of teamspace A that is in a folder of teamspace B
- **WHEN** the level on the inner folder is decided
- **THEN** members of A SHALL have their role there
- **AND** members of only B SHALL have none

#### Scenario: An expired link
- **GIVEN** a user whose only access is an opened link
- **WHEN** the link expires
- **THEN** the next check SHALL deny access

#### Scenario: A user of another organization
- **GIVEN** a user of another organization with a folder relationship in the graph
- **WHEN** they open a document of that folder
- **THEN** access SHALL be denied

### Requirement: The graph follows the stored rows
Every change of memberships, grants, owners and places, including those made by
cascading deletes, SHALL be queued in the same transaction and delivered to Pyloros
at least once. Delivery SHALL lead to the relationships that the current rows call
for, also after a crash, a repetition or a change during delivery. The stored rows
SHALL remain the record of who was given access.

#### Scenario: A crash during delivery
- **GIVEN** the process stops after Pyloros accepted a change and before it was
  recorded
- **WHEN** the object changes again and the relay continues
- **THEN** the graph SHALL match the rows, with nothing left over

#### Scenario: A change during a failed attempt
- **GIVEN** an attempt to deliver an object is under way
- **WHEN** the object changes and the attempt then fails
- **THEN** the change SHALL be tried without waiting for the next attempt of the old one

#### Scenario: A deleted teamspace
- **WHEN** a teamspace with members and folders is deleted
- **THEN** its relationships and those of its folders SHALL be removed

#### Scenario: A person without an account
- **WHEN** a grant names a user id that Pyloros does not know
- **THEN** the other relationships of the object SHALL be delivered
- **AND** the refused one SHALL be reported

### Requirement: Removed access ends before delivery
While a change of an item or of something that contains it is waiting, the system
SHALL use the lower of the graph's and the local rules' answer. A denial by the local
rules SHALL then count also without an answer of the graph. A request that changes access
SHALL try to deliver the change for at most 2 seconds and SHALL succeed either way. Only a
request that creates a document SHALL answer 503 instead, and SHALL leave no document.

#### Scenario: Removal while deliveries are held up
- **GIVEN** the relay is stopped
- **WHEN** an owner removes a grant
- **THEN** the person's next request SHALL be refused

#### Scenario: Giving access during an outage
- **GIVEN** Pyloros stops answering after it confirmed that a person is an owner
- **WHEN** the owner's request to give access continues
- **THEN** it SHALL succeed, and the grant SHALL be delivered when Pyloros is back

#### Scenario: An import while Pyloros takes no changes
- **WHEN** a user imports a file and the new document cannot be delivered within 2 seconds
- **THEN** the request SHALL answer 503 and no document SHALL be left
- **AND** repeating it later SHALL leave exactly one

#### Scenario: One failed delivery of a new document
- **WHEN** the first attempt to deliver a new document fails and the next one succeeds
- **THEN** the request that created it SHALL succeed

#### Scenario: Removal while Pyloros is unreachable
- **GIVEN** a removed grant that is not delivered
- **WHEN** Pyloros is unreachable and the person opens the document
- **THEN** access SHALL be denied

#### Scenario: A slow delivery
- **WHEN** Pyloros takes longer than 2 seconds to accept a change
- **THEN** the request SHALL answer with success after 2 seconds
- **AND** the change SHALL still be delivered

### Requirement: Unknown answers never decide access
When Pyloros gives no answer, the system SHALL refuse the request with 503, unless
the caller's share links already suffice. An answer that tells the caller's role SHALL
need all of it to be known. It SHALL NOT treat no answer as a denial,
return a shortened list, remember it, or switch to the local rules by itself. Work in
the background SHALL wait for an answer instead of being dropped.

#### Scenario: Pyloros is down
- **WHEN** a user opens a document while Pyloros is unreachable
- **THEN** the system SHALL answer 503

#### Scenario: An owner who has also opened a view link
- **GIVEN** an owner of a document who has opened a view link to it
- **WHEN** Pyloros gives no answer while they have the document open
- **THEN** the connection SHALL close with a code that makes the client try again
- **AND** they SHALL NOT be told that they are a viewer

#### Scenario: A scheduled agent is due while Pyloros is down
- **WHEN** a scheduled agent is due and Pyloros gives no answer about its owner
- **THEN** it SHALL NOT run or be recorded as run, and SHALL be tried again after 5 minutes

#### Scenario: A scheduled agent whose new document cannot be delivered
- **WHEN** a scheduled agent is due and the document for its output cannot be delivered
- **THEN** it SHALL NOT be recorded as run, and SHALL be tried again after 5 minutes

#### Scenario: A mention of nobody
- **WHEN** a comment mentions an id that no account can have
- **THEN** the comment SHALL be stored, and nobody SHALL be notified for that id

#### Scenario: Service tokens take longer than a check
- **GIVEN** a process without a valid service token
- **WHEN** getting one takes longer than a check may
- **THEN** checks SHALL be answered again once the token is there, without asking for another

#### Scenario: An accepted file while Pyloros is down
- **GIVEN** a file that was accepted for processing
- **WHEN** a worker takes it and Pyloros gives no answer
- **THEN** the file SHALL be processed once there are answers again

#### Scenario: One item of a list has no answer
- **WHEN** Pyloros marks one item of a list as unavailable
- **THEN** the list request SHALL answer 503

### Requirement: Decisions are cached briefly
The system SHALL remember a decision for at most 5 seconds and SHALL drop the
decisions of a workspace in every process when access in it changes. Live
connection checks, sharing and moving SHALL NOT use remembered decisions.

#### Scenario: Removal reaches another process
- **GIVEN** two processes, one of which remembers that a user may read a document
- **WHEN** the grant is removed through the other
- **THEN** the first SHALL refuse the user within 5 seconds, also if the
  notification was lost

#### Scenario: A teamspace is deleted
- **GIVEN** a document of another workspace in a folder of a teamspace
- **WHEN** the teamspace is deleted
- **THEN** the decisions about that document SHALL be dropped as well

#### Scenario: Documents are sorted
- **WHEN** a document moves among its siblings within the same place
- **THEN** no decision SHALL be dropped and no connection SHALL be checked for it

### Requirement: Both answers are compared before switching
With `ACCESS_DECISIONS=compare` the local rules SHALL answer, and the system SHALL
ask Pyloros as well and record differences, without changing or delaying a
response. Records SHALL hold ids and roles and no titles, emails or content. An
operator command SHALL compare both for all stored access and for the people whom only
Pyloros has on a stored object.

#### Scenario: The graph differs
- **WHEN** Pyloros denies what the local rules allow and nothing is waiting
- **THEN** the user SHALL get access as before
- **AND** a difference SHALL be recorded

#### Scenario: A removed person is left in the graph
- **GIVEN** a person without any stored role who has a relationship in Pyloros on a workspace
- **WHEN** the operator command runs
- **THEN** it SHALL name the difference and exit with an error

#### Scenario: An item in a folder of another workspace
- **GIVEN** a document in a folder of another workspace, whose place Pyloros lacks
- **WHEN** the operator command runs
- **THEN** it SHALL name the difference for each person with a role on the folder

#### Scenario: Pyloros is slow
- **WHEN** Pyloros takes seconds to answer in `compare`
- **THEN** responses SHALL NOT be slower

### Requirement: Returning to local rules
Setting `ACCESS_DECISIONS=local` SHALL return all decisions to the local rules
after a restart, with every change made meanwhile, without copying data.

#### Scenario: Going back after changes
- **GIVEN** grants were added and removed with Pyloros deciding
- **WHEN** the setting is changed to `local` and the system restarts
- **THEN** access SHALL follow the current grants

### Requirement: The model is installed by an operator
The system SHALL provide a command that installs the relationship model and one
that only checks it. It SHALL NOT change the installed model at start.

#### Scenario: The model differs
- **WHEN** the check runs and the installed model is not the expected one
- **THEN** it SHALL report the difference, exit with an error and change nothing
