# Proposal: gpt-6-luna

## Why

OpenAI shut `gpt-5-mini`, the configured chat model, down on 2026-12-11. The default in
`docker-compose.yml`, `gpt-4o-mini`, follows on 2027-01-14. Its replacement is
`gpt-6-luna`, which other Cyberdyne projects use already.

Changing the setting is not enough. With Chat Completions, `gpt-6-luna` calls tools only
without reasoning, and it refuses the effort `minimal` that the agent asks for.

## What Changes

- With the provider `openai` and no base URL, the backend uses the Responses API. Servers
  with a base URL, such as Ollama or vLLM, keep Chat Completions. Anthropic is unchanged.
- The agent returns the model's own output, including its reasoning, together with the
  results of tool calls. Nothing is stored at OpenAI (`store: false`).
- Without the reasoning toggle, the agent asks for the effort `low` instead of `minimal`.
- Up to 25,000 output tokens, because reasoning counts towards the limit, and 120 seconds
  to answer instead of 30.
- The default model in `docker-compose.yml` is `gpt-6-luna`.

## Impact

- Deployment: `CYBERARCHE_LLM_MODEL` overrides the default and must become `gpt-6-luna`.
- No migration and no change to the API or the web app.
