//! Tool calls look the same whichever provider is used.

use crate::support::{Request, Server, http};
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::{Llm, LlmMessage, LlmResponse, ToolCall, ToolSpec};
use cyberarche_providers::{
    Anthropic, LlmConfig, OpenAiCompatible, OpenAiResponses, RESPONSES_TIMEOUT, client,
};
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
            original: Vec::new(),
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
    for model in [
        "gpt-5-mini",
        "GPT-5",
        "gpt-5.1",
        "gpt-6-luna",
        "o1",
        "o3-mini",
        "o4-mini",
    ] {
        let body = ask_openai(model, Some("medium")).await.json();
        assert_eq!(body["reasoning_effort"], "medium", "{model}");
    }
    for model in [
        "gpt-4.1-mini",
        "gpt-4o",
        "gpt-oss-20b",
        "o2",
        "o10",
        "ollama-x",
        "o3x",
    ] {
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
    let responses = OpenAiResponses::new(config(&server, "m", "k"), http()).unwrap();
    for llm in [&openai as &dyn Llm, &anthropic, &responses] {
        let error = llm.complete(&messages, &[], None).await.unwrap_err();
        assert_eq!(error.upstream_status(), Some(429));
    }
}

fn luna(server: &Server) -> OpenAiResponses {
    OpenAiResponses::new(config(server, "gpt-6-luna", "k"), http()).unwrap()
}

/// Answers a question with the output and reads it.
async fn read_output(status: &str, output: Value) -> AppResult<LlmResponse> {
    let details = json!({"reason": "max_output_tokens"});
    let body = json!({
        "model": "gpt-6-luna",
        "status": status,
        "incomplete_details": details,
        "error": {"message": "overloaded"},
        "output": output,
    });
    let server = Server::json(200, body).await;
    let messages = [LlmMessage::User("hi".into())];
    luna(&server).complete(&messages, &[], None).await
}

#[tokio::test]
async fn responses_maps_history_and_normalizes_tool_calls() {
    let output = json!([
        {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "e"},
        {"type": "message", "role": "assistant", "content": [
            {"type": "output_text", "text": "checking", "annotations": []},
        ]},
        {"type": "function_call", "id": "fc_1", "call_id": "c2", "name": "rag_query",
            "arguments": "{\"query\": \"more\"}"},
    ]);
    let body = json!({"model": "gpt-6-luna", "status": "completed", "output": output});
    let server = Server::json(200, body).await;
    let response = luna(&server)
        .complete(&history(), &[tool()], Some("low"))
        .await
        .unwrap();

    assert_eq!(response.text, "checking");
    assert_eq!(response.tool_calls, [call("c2", "more")]);
    assert_eq!(response.model, "gpt-6-luna");
    assert_eq!(json!(response.original), output);
    let request = server.request();
    assert_eq!(request.path, "/responses");
    assert_eq!(request.header("authorization"), "Bearer k");
    let expected = json!({
        "model": "gpt-6-luna",
        "max_output_tokens": 25_000,
        "store": false,
        "reasoning": {"effort": "low"},
        "input": [
            {"role": "system", "content": "be helpful"},
            {"role": "user", "content": "find the spec"},
            {"type": "function_call", "call_id": "c1", "name": "rag_query",
                "arguments": "{\"query\":\"spec\"}"},
            {"type": "function_call_output", "call_id": "c1", "output": "found it"},
        ],
        "tools": [{
            "type": "function",
            "name": "rag_query",
            "description": "search",
            "parameters": tool().parameters,
            "strict": false,
        }],
    });
    assert_eq!(request.json(), expected);
}

#[tokio::test]
async fn responses_returns_the_models_own_items_unchanged() {
    let original = vec![
        json!({"type": "reasoning", "id": "rs_1", "encrypted_content": "e"}),
        json!({"type": "function_call", "id": "fc_1", "call_id": "c1", "name": "rag_query",
            "arguments": "{}"}),
    ];
    let messages = [LlmMessage::Assistant {
        content: "ignored".into(),
        tool_calls: vec![call("c1", "ignored")],
        original: original.clone(),
    }];
    let server = Server::json(200, json!({"output": []})).await;
    luna(&server).complete(&messages, &[], None).await.unwrap();
    let request = server.request().json();
    assert_eq!(request["input"], json!(original));
    assert_eq!(request.get("reasoning"), None);
    assert_eq!(request.get("tools"), None);
}

#[tokio::test]
async fn responses_reads_refusals_and_answers_that_were_cut() {
    let message = |part: Value| json!([{"type": "message", "content": [part]}]);
    let refusal = message(json!({"type": "refusal", "refusal": "I cannot"}));
    assert_eq!(
        read_output("completed", refusal).await.unwrap().text,
        "I cannot"
    );
    let cut = message(json!({"type": "output_text", "text": "half an"}));
    assert_eq!(
        read_output("incomplete", cut).await.unwrap().text,
        "half an"
    );
}

#[tokio::test]
async fn responses_without_an_answer_are_errors() {
    let reasoning = json!([{"type": "reasoning", "id": "rs_1"}]);
    let error = read_output("incomplete", reasoning).await.unwrap_err();
    assert!(
        format!("{error:?}").contains("max_output_tokens"),
        "{error:?}"
    );
    let error = read_output("failed", json!([])).await.unwrap_err();
    assert!(format!("{error:?}").contains("overloaded"), "{error:?}");
}

/// Runs against OpenAI when `CYBERARCHE_IT_OPENAI_KEY` is set, see
/// `docs/integration-testing.md`.
#[tokio::test]
async fn the_default_model_calls_a_tool_and_uses_its_result() {
    let Ok(api_key) = std::env::var("CYBERARCHE_IT_OPENAI_KEY") else {
        return;
    };
    let model = std::env::var("CYBERARCHE_IT_LLM_MODEL");
    let config = LlmConfig {
        model: model.unwrap_or_else(|_| "gpt-6-luna".into()),
        api_key,
        ..LlmConfig::default()
    };
    let llm = OpenAiResponses::new(config, client(RESPONSES_TIMEOUT).unwrap()).unwrap();
    for effort in ["low", "medium"] {
        let mut messages = vec![
            LlmMessage::System("Always look facts up with rag_query.".into()),
            LlmMessage::User("What is the code name of the project?".into()),
        ];
        let asked = llm.complete(&messages, &[tool()], Some(effort)).await;
        let asked = asked.unwrap();
        assert!(!asked.tool_calls.is_empty(), "{asked:?}");
        let results = asked.tool_calls.iter().map(|call| LlmMessage::ToolResult {
            call_id: call.id.clone(),
            content: "The code name is Bluebird.".into(),
        });
        let results: Vec<_> = results.collect();
        messages.push(LlmMessage::Assistant {
            content: asked.text,
            tool_calls: asked.tool_calls,
            original: asked.original,
        });
        messages.extend(results);
        let answer = llm.complete(&messages, &[tool()], Some(effort)).await;
        let answer = answer.unwrap();
        assert!(answer.text.contains("Bluebird"), "{answer:?}");
    }
}
