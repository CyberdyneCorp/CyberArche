# file-uploads Specification (delta)

## ADDED Requirements

### Requirement: Files of a shared document
The system SHALL serve a file to anyone who can read a document whose stored
content refers to it, through that document, also without a workspace role. A user
with Write on a document SHALL be able to upload an image through it, under the
same type and size rules.

#### Scenario: A person with a share sees the images
- **GIVEN** a document with an image, and a user whose only access is a grant on
  its folder
- **WHEN** the user opens the document
- **THEN** the image SHALL be shown

#### Scenario: A file of another document
- **WHEN** a user requests, through a document they can read, a file which that
  document does not refer to
- **THEN** the system SHALL answer that it was not found

#### Scenario: A reader cannot upload
- **WHEN** a user without Write uploads an image through the document
- **THEN** the system SHALL deny the request
