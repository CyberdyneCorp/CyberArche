## ADDED Requirements

### Requirement: Tool calls with OpenAI reasoning models

With the provider `openai` and no base URL, the system SHALL use the Responses API, so
that models that reason can call tools. It SHALL return the model's own output items,
including its reasoning, together with the results of the tool calls, and SHALL ask OpenAI
not to store the response. With a base URL it SHALL use Chat Completions, which
OpenAI-compatible servers offer.

#### Scenario: A reasoning model uses a tool

- **WHEN** the model answers with reasoning and a tool call
- **THEN** the next request SHALL contain both unchanged, followed by the tool's result

#### Scenario: An OpenAI-compatible server

- **WHEN** a base URL is configured
- **THEN** the system SHALL send Chat Completions requests to it

#### Scenario: No answer

- **WHEN** the model fails, or reaches the token limit before it said anything
- **THEN** the request SHALL fail instead of returning an empty answer

## MODIFIED Requirements

### Requirement: Per-request reasoning effort

The chat window SHALL let the user toggle reasoning for a message. When enabled,
the agent SHALL request deeper reasoning from the model; when disabled, it SHALL
request low reasoning for a fast, cheap response. The reasoning setting SHALL
apply to that request's model calls, and SHALL be a no-op for models that do not
support reasoning effort (so it never breaks a non-reasoning model).

#### Scenario: Reasoning on requests deeper thinking

- **WHEN** the user sends a message with the reasoning toggle on
- **THEN** the agent SHALL call the model with a higher reasoning effort

#### Scenario: Reasoning off is fast

- **WHEN** the user sends a message with the reasoning toggle off
- **THEN** the agent SHALL call the model with the reasoning effort `low`
