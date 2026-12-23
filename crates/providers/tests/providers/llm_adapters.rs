//! Tool calls look the same whichever provider is used.

use crate::support::{Request, Server, http};
use cyberarche_application::ports::llm::{Llm, LlmMessage, ToolCall, ToolSpec};
use cyberarche_providers::{Anthropic, LlmConfig, OpenAiCompatible};
use serde_json::{Value, json};

fn tool() -> ToolSpec {
    ToolSpec {
        name: "rag_query".into(),
        description: "search".into(),
        parameters: json!({"type": "object", "properties": {"query": {"type": "string"}}}),
    }
}

fn call(id: &str, query: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: "rag_query".into(),
        arguments: json!({"query": query}).as_object().unwrap().clone(),
    }
}

fn history() -> Vec<LlmMessage> {
    vec![
        LlmMessage::System("be helpful".into()),
        LlmMessage::User("find the spec".into()),
        LlmMessage::Assistant {
            content: String::new(),
            tool_calls: vec![call("c1", "spec")],
        },
        LlmMessage::ToolResult {
            call_id: "c1".into(),
            content: "found it".into(),
        },
    ]
}

fn config(server: &Server, model: &str, api_key: &str) -> LlmConfig {
    LlmConfig {
        model: model.into(),
        api_key: api_key.into(),
        base_url: server.url.clone(),
        max_tokens: 1234,
    }
}

#[tokio::test]
async fn anthropic_maps_history_and_normalizes_tool_use() {
    let content = json!([
        {"type": "text", "text": "checking"},
        {"type": "tool_use", "id": "c2", "name": "rag_query", "input": {"query": "more"}},
        // Some proxies send the arguments as text.
        {"type": "tool_use", "id": "c3", "name": "rag_query", "input": "{\"query\": \"x\"}"},
    ]);
    let body = json!({"model": "claude-sonnet-5", "content": content});
    let server = Server::json(200, body).await;
    let llm = Anthropic::new(config(&server, "claude-sonnet-5", "k"), http()).unwrap();
    let response = llm
        .complete(&history(), &[tool()], Some("high"))
        .await
        .unwrap();

    assert_eq!(response.text, "checking");
    assert_eq!(response.tool_calls, [call("c2", "more"), call("c3", "x")]);
    assert_eq!(response.model, "claude-sonnet-5");
    let request = server.request();
    assert_eq!(request.path, "/v1/messages");
    assert_eq!(request.header("x-api-key"), "k");
    assert_eq!(request.header("anthropic-version"), "2023-06-01");
    let expected = json!({
        "model": "claude-sonnet-5",
        "max_tokens": 1234,
        "system": "be helpful",
        "messages": [
            {"role": "user", "content": "find the spec"},
            {"role": "assistant", "content": [
                {"type": "tool_use", "id": "c1", "name": "rag_query", "input": {"query": "spec"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "c1", "content": "found it"},
            ]},
        ],
        "tools": [
            {"name": "rag_query", "description": "search", "input_schema": tool().parameters},
        ],
    });
    assert_eq!(request.json(), expected);
}

#[tokio::test]
async fn openai_compatible_maps_history_and_normalizes_tool_calls() {
    let function = json!({"name": "rag_query", "arguments": "{\"query\": \"more\"}"});
    let calls = json!([{"id": "c2", "type": "function", "function": function}]);
    let message = json!({"content": null, "tool_calls": calls});
    let body = json!({"model": "gpt-test", "choices": [{"message": message}]});
    let server = Server::json(200, body).await;
    let llm = OpenAiCompatible::new(config(&server, "gpt-test", ""), http()).unwrap();
    let response = llm.complete(&history(), &[tool()], None).await.unwrap();

    assert_eq!((&*response.text, &*response.model), ("", "gpt-test"));
    assert_eq!(response.tool_calls, [call("c2", "more")]);
    let request = server.request();
    assert_eq!(request.path, "/chat/completions");
    assert!(!request.headers.contains_key("authorization"));
    let function = json!({"name": "rag_query", "arguments": "{\"query\":\"spec\"}"});
    let calls = json!([{"id": "c1", "type": "function", "function": function}]);
    let function = json!({
        "name": "rag_query",
        "description": "search",
        "parameters": tool().parameters,
    });
    let expected = json!({
        "model": "gpt-test",
        "max_completion_tokens": 1234,
        "messages": [
            {"role": "system", "content": "be helpful"},
            {"role": "user", "content": "find the spec"},
            {"role": "assistant", "content": null, "tool_calls": calls},
            {"role": "tool", "tool_call_id": "c1", "content": "found it"},
        ],
        "tools": [{"type": "function", "function": function}],
    });
    assert_eq!(request.json(), expected);
}

async fn ask_openai(model: &str, effort: Option<&str>) -> Request {
    let body = json!({"model": "m", "choices": [{"message": {"content": "hi"}}]});
    let server = Server::json(200, body).await;
    let llm = OpenAiCompatible::new(config(&server, model, "k"), http()).unwrap();
    let response = llm
        .complete(&[LlmMessage::User("hi".into())], &[], effort)
        .await
        .unwrap();
    assert_eq!((&*response.text, response.tool_calls.len()), ("hi", 0));
    server.request()
}

#[tokio::test]
async fn openai_uses_max_completion_tokens_not_legacy_max_tokens() {
    let request = ask_openai("gpt-4.1-mini", None).await;
    assert_eq!(request.header("authorization"), "Bearer k");
    let body = request.json();
    assert_eq!(body["max_completion_tokens"], 1234);
    // Reasoning models refuse `max_tokens`.
    assert_eq!(body.get("max_tokens"), None);
    assert_eq!(body.get("tools"), None);
}

#[tokio::test]
async fn openai_sends_reasoning_effort_only_for_reasoning_models() {
    for model in ["gpt-5-mini", "GPT-5", "gpt-5.1", "o1", "o3-mini", "o4-mini"] {
        let body = ask_openai(model, Some("medium")).await.json();
        assert_eq!(body["reasoning_effort"], "medium", "{model}");
    }
    for model in ["gpt-4.1-mini", "gpt-4o", "o2", "o10", "ollama-x", "o3x"] {
        let body = ask_openai(model, Some("medium")).await.json();
        assert_eq!(body.get("reasoning_effort"), None::<&Value>, "{model}");
    }
}

#[tokio::test]
async fn a_refused_request_carries_the_status() {
    let server = Server::json(429, json!({"error": {}})).await;
    let messages = [LlmMessage::User("hi".into())];
    let openai = OpenAiCompatible::new(config(&server, "m", "k"), http()).unwrap();
    let anthropic = Anthropic::new(config(&server, "m", "k"), http()).unwrap();
    for llm in [&openai as &dyn Llm, &anthropic] {
        let error = llm.complete(&messages, &[], None).await.unwrap_err();
        assert_eq!(error.upstream_status(), Some(429));
    }
}
