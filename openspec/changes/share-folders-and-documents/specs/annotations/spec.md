# annotations Specification (delta)

## Purpose

Highlights and notes on selected text: who may add them, how they stay attached when the text changes, and how they stay apart from the document content.

## ADDED Requirements

### Requirement: Highlight and annotate selected text
A user with Annotate or higher SHALL be able to highlight selected text of a
document in one of the offered colours, with an optional note. Everyone who can
read the document SHALL see its annotations. Creating, changing or deleting an
annotation SHALL NOT change the document's content, its versions or its update
stream. The author, while they still have Annotate, SHALL be able to change an
annotation; the author or an owner of the document SHALL be able to delete it.

#### Scenario: Highlight with a note
- **WHEN** an annotator selects text in a block and saves a note
- **THEN** other readers SHALL see the highlight and its note
- **AND** the document's update stream SHALL have no new entry

#### Scenario: A commenter cannot annotate
- **WHEN** a commenter tries to create an annotation
- **THEN** the system SHALL deny the request

#### Scenario: Only the author changes a note
- **WHEN** an editor who is not the author tries to change a note
- **THEN** the system SHALL deny the request

#### Scenario: An owner removes an annotation
- **WHEN** an owner of the document deletes someone's annotation
- **THEN** it SHALL no longer be listed

### Requirement: Annotations are anchored to the selected text
An annotation SHALL record the block, the position in Unicode code points, the
selected text and up to 32 characters before and after it. A selection SHALL be
within one block and hold 1 to 1,000 characters. When creating, the system SHALL
check the selected text against the stored block, correct the position when the
text is elsewhere in that block, prefer the occurrence whose surroundings match those
that were sent, and refuse with a conflict when it is not there.

#### Scenario: The text moved while selecting
- **GIVEN** another user typed before the selection
- **WHEN** the annotation is saved
- **THEN** it SHALL be stored with the position of the selected text

#### Scenario: Another occurrence came to the sent position
- **GIVEN** the selected words occur more than once with different surroundings
- **WHEN** text that was typed meanwhile brings another occurrence to the sent position
- **THEN** the annotation SHALL be stored at the occurrence with the sent surroundings

#### Scenario: The text is gone
- **WHEN** an annotation is saved for text that is no longer in the block
- **THEN** the system SHALL answer with a conflict and store nothing

#### Scenario: Characters outside the basic plane
- **GIVEN** a block with emoji before the selection
- **WHEN** the selection is annotated
- **THEN** the highlight SHALL cover exactly the selected text

### Requirement: Annotations stay attached when the text changes
The client SHALL show an annotation at its text after edits: where the same text
occurs in the block with the best matching surroundings, provided that these show it
to be the selected text, else on the changed text between the
recorded surroundings, else in the only other block where text and surroundings
match. When none applies, the annotation SHALL be shown as detached with its original text. The system SHALL NOT
delete or rewrite an annotation because the text changed, and its author SHALL be
able to attach it to a new selection.

#### Scenario: Text is typed before the highlight
- **WHEN** an editor types at the start of the paragraph
- **THEN** the highlight SHALL stay on the same words

#### Scenario: A word inside the highlight is corrected
- **WHEN** an editor corrects one word inside the highlighted text
- **THEN** the highlight SHALL stay and be marked as changed text

#### Scenario: The paragraph is split
- **WHEN** an editor splits the paragraph before the highlighted text
- **THEN** the highlight SHALL appear in the new block

#### Scenario: The same words occur twice
- **GIVEN** the highlighted words occur twice in the block
- **WHEN** text is inserted before both
- **THEN** the highlight SHALL stay on the originally selected occurrence

#### Scenario: Only the other occurrence is left
- **GIVEN** the highlighted words also occur elsewhere in the block or the document
- **WHEN** the highlighted ones are deleted
- **THEN** the annotation SHALL be listed as detached, not moved to the others

#### Scenario: The text goes while a note is being written
- **WHEN** an editor removes the highlighted text while its author is typing a note
- **THEN** the note SHALL stay open with what was typed, and SHALL be possible to save

#### Scenario: The text is deleted and restored
- **WHEN** the highlighted text is deleted
- **THEN** the annotation SHALL be listed as detached with its original text
- **AND** it SHALL be attached again when the text is restored

### Requirement: Annotations refresh for connected readers
The system SHALL tell the clients connected to a document that its annotations
changed, without including their content.

#### Scenario: A reader sees a new highlight
- **GIVEN** two users have the document open
- **WHEN** one adds a highlight
- **THEN** the other SHALL see it without reloading

### Requirement: Annotation limits
The system SHALL limit a note to 8 KiB and a document to 1,000 annotations.

#### Scenario: A note that is too long
- **WHEN** a note larger than 8 KiB is saved
- **THEN** the system SHALL answer with a validation error and store nothing
