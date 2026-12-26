use crate::google_workspace::connect;
use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::SequentialIds;
use cyberarche_application::ports::code_exec::CodeExecutionResult;
use cyberarche_application::ports::crdt::{CrdtEngine, UpdateLog};
use cyberarche_application::ports::llm::{LlmMessage, LlmResponse, ToolCall, ToolSpec};
use cyberarche_application::ports::meetings::MeetingTranscript;
use cyberarche_application::ports::web_media::Transcript;
use cyberarche_application::use_cases::agent::{
    AgentAnswer, AgentUseCases, BackgroundLimits, ChatTurn, Question, RunOutcome, Session,
    SessionOptions, ToolCallLog, ToolKind, answer_blocks, classify_tool, expand_block,
    normalize_block, render, render_block,
};
use cyberarche_application::use_cases::excalidraw_scene::{Branch, build_mindmap, describe_scene};
use cyberarche_application::{AppError, AppResult};
use cyberarche_crdt::YrsEngine;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::workspaces::Workspace;
use serde_json::{Value, json};
use std::collections::HashSet;
use yrs::updates::decoder::Decode;
use yrs::{GetString, ReadTxn, Text, Transact};

pub fn says(text: &str) -> LlmResponse {
    LlmResponse {
        text: text.to_owned(),
        model: "m".to_owned(),
        ..LlmResponse::default()
    }
}

pub fn call(name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: "c1".to_owned(),
        name: name.to_owned(),
        arguments: arguments.as_object().unwrap().clone(),
    }
}

pub fn uses(name: &str, arguments: Value) -> LlmResponse {
    uses_all(vec![call(name, arguments)])
}

fn uses_all(tool_calls: Vec<ToolCall>) -> LlmResponse {
    LlmResponse {
        tool_calls,
        ..LlmResponse::default()
    }
}

pub fn insert_text(text: &str) -> LlmResponse {
    uses(
        "insert_blocks",
        json!({"blocks": [{"type": "paragraph", "data": {"text": text}}]}),
    )
}

pub fn question(instruction: &str) -> Question {
    Question {
        instruction: instruction.to_owned(),
        ..Question::default()
    }
}

fn signed_in(instruction: &str, token: &str) -> Question {
    let mut question = question(instruction);
    question.options.access_token = Some(token.to_owned());
    question
}

pub fn turn(role: &str, content: &str) -> ChatTurn {
    ChatTurn {
        role: role.to_owned(),
        content: content.to_owned(),
    }
}

/// A message's role and text.
pub fn message(message: &LlmMessage) -> (&'static str, &str) {
    match message {
        LlmMessage::System(text) => ("system", text),
        LlmMessage::User(text) => ("user", text),
        LlmMessage::Assistant { content, .. } => ("assistant", content),
        LlmMessage::ToolResult { content, .. } => ("tool", content),
    }
}

/// The messages of the nth request to the model.
pub fn sent(world: &World, request: usize) -> Vec<(&'static str, String)> {
    let request = &world.llm.requests()[request];
    let owned = |sent| {
        let (role, text) = message(sent);
        (role, text.to_owned())
    };
    request.messages.iter().map(owned).collect()
}

pub fn last_sent(world: &World, request: usize) -> String {
    sent(world, request).pop().unwrap().1
}

pub fn roles(messages: &[(&'static str, String)]) -> Vec<&'static str> {
    messages.iter().map(|(role, _)| *role).collect()
}

async fn ask(world: &World, document: &Document, instruction: &str) -> AgentAnswer {
    let question = question(instruction);
    world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap()
}

/// Adds paragraphs `b1`, `b2` and so on.
pub async fn seed(world: &World, document: &Document, texts: &[&str]) {
    let block = |(i, text): (usize, &&str)| paragraph(&format!("b{}", i + 1), text);
    let blocks: Vec<Value> = texts.iter().enumerate().map(block).collect();
    world
        .agent
        .apply_blocks(&alice(), &document.id, &blocks)
        .await
        .unwrap();
}

fn find<'a>(answer: &'a AgentAnswer, name: &str) -> &'a ToolCallLog {
    answer
        .tool_calls
        .iter()
        .find(|call| call.name == name)
        .unwrap()
}

/// Calls tools directly, as the model would on this document.
struct Bench {
    world: World,
    agent: AgentUseCases,
    workspace: Workspace,
    document: Document,
    options: SessionOptions,
}

impl Bench {
    async fn new() -> Self {
        let world = World::default();
        let (workspace, document) = world.shared_document("Doc").await;
        let options = SessionOptions {
            access_token: Some("tok".to_owned()),
            ..SessionOptions::default()
        };
        Self {
            agent: (*world.agent).clone(),
            world,
            workspace,
            document,
            options,
        }
    }

    fn session<'a>(&'a self, caller: &'a CallerContext) -> Session<'a> {
        Session {
            caller,
            workspace: &self.workspace.id,
            document: &self.document.id,
            options: &self.options,
            background: false,
        }
    }

    async fn run_as(&self, caller: &CallerContext, name: &str, arguments: Value) -> String {
        self.agent
            .run_tool(&self.session(caller), &call(name, arguments))
            .await
    }

    async fn run(&self, name: &str, arguments: Value) -> String {
        self.run_as(&alice(), name, arguments).await
    }

    async fn offered(&self) -> HashSet<String> {
        names(self.agent.available_tools(&self.session(&alice())).await)
    }

    /// The result for carol, who may only view.
    async fn run_as_viewer(&self, name: &str, arguments: Value) -> String {
        self.world
            .join(&self.workspace, &carol(), Role::Viewer)
            .await;
        self.run_as(&carol(), name, arguments).await
    }
}

fn names(tools: AppResult<Vec<ToolSpec>>) -> HashSet<String> {
    tools.unwrap().into_iter().map(|tool| tool.name).collect()
}

fn has_all(offered: &HashSet<String>, names: &[&str]) -> bool {
    names.iter().all(|name| offered.contains(*name))
}

fn has_any(offered: &HashSet<String>, names: &[&str]) -> bool {
    names.iter().any(|name| offered.contains(*name))
}

const NO_PERMISSION: &str = "error: you do not have permission to edit this document";
const MEETING_TOOLS: [&str; 3] = ["list_meetings", "get_meeting_transcript", "ask_meetings"];
const WEB_TOOLS: [&str; 3] = ["web_search", "youtube_transcript", "youtube_playlist"];
const MEMORY_TOOLS: [&str; 3] = ["remember", "list_memories", "forget"];

// Answers

#[tokio::test]
async fn answer_is_grounded_in_document_blocks() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["The launch is on March 3."]).await;
    world.llm.script([says("March 3 [block:b1]")]);
    let answer = ask(&world, &document, "When is the launch?").await;
    assert_eq!(answer.text, "March 3 [block:b1]");
    assert_eq!(answer.blocks[0]["type"], "paragraph");
    let prompt = last_sent(&world, 0);
    for part in [
        "The launch is on March 3.",
        document.id.as_str(),
        "[block:b1]",
    ] {
        assert!(prompt.contains(part), "{part} not in {prompt}");
    }
}

#[tokio::test]
async fn ask_includes_recent_conversation_history() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let mut question = question("insert the plot");
    question.history = vec![
        turn("user", "create a plot of 1/x"),
        turn("agent", "here is the plot code"),
    ];
    world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap();
    let sent = sent(&world, 0);
    assert_eq!(roles(&sent), ["system", "user", "assistant", "user"]);
    assert!(sent[1].1.contains("create a plot of 1/x"));
    assert!(sent[2].1.contains("here is the plot code"));
    assert!(sent[3].1.contains("insert the plot"));
}

#[tokio::test]
async fn history_skips_blank_turns_and_clips_long_ones() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let mut question = question("hi");
    question.history = vec![turn("user", "   "), turn("user", &"y".repeat(5000))];
    world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap();
    let sent = sent(&world, 0);
    assert_eq!(roles(&sent), ["system", "user", "user"]);
    assert_eq!(sent[1].1.len(), 4000);
}

#[tokio::test]
async fn only_the_last_ten_turns_are_sent() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let mut question = question("hi");
    question.history = (0..15)
        .map(|i| turn("user", &format!("turn {i}")))
        .collect();
    world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap();
    let sent = sent(&world, 0);
    assert_eq!(sent.len(), 12);
    assert_eq!(sent[1].1, "turn 5");
}

#[tokio::test]
async fn the_model_gets_its_own_answer_back_with_the_tool_results() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let original = vec![json!({"type": "reasoning", "id": "rs_1"})];
    let asks = LlmResponse {
        original: original.clone(),
        ..uses("rag_query", json!({"query": "q"}))
    };
    world.llm.script([asks, says("done")]);
    ask(&world, &document, "find it").await;

    let request = &world.llm.requests()[1];
    let returned = request.messages.iter().find_map(|message| match message {
        LlmMessage::Assistant { original, .. } => Some(original),
        _ => None,
    });
    assert_eq!(returned, Some(&original));
}

#[tokio::test]
async fn tool_loop_executes_rag_query_and_feeds_result_back() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    let file = crate::knowledge::file("specs.md", "# spec");
    world
        .knowledge
        .ingest_file(&alice(), &workspace.id, file, false)
        .await
        .unwrap();
    let arguments = json!({"workspace_id": workspace.id, "query": "spec"});
    world
        .llm
        .script([uses("rag_query", arguments), says("Answer citing specs.md")]);
    let answer = ask(&world, &document, "what spec?").await;
    assert_eq!(answer.text, "Answer citing specs.md");
    let sent = sent(&world, 1);
    assert_eq!(sent.last().unwrap().0, "tool");
    assert!(sent.last().unwrap().1.contains("specs.md"));
    let runs = world
        .agent
        .run_history(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!(runs[0].tools_used, ["rag_query"]);
}

#[tokio::test]
async fn runs_are_audited_with_prompt_model_and_outcome() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let mut response = says("fine");
    response.model = "test-model-1".to_owned();
    world.llm.script([response]);
    ask(&world, &document, "check").await;
    let runs = world
        .agent
        .run_history(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        (runs[0].prompt.as_str(), runs[0].model.as_str()),
        ("check", "test-model-1")
    );
    assert_eq!(runs[0].outcome.as_deref(), Some("fine"));
    assert_eq!(runs[0].user_id, alice().user_id);
}

#[tokio::test]
async fn ask_maps_reasoning_toggle_to_effort() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    for (reasoning, effort) in [(false, "low"), (true, "medium")] {
        let mut question = question("hi");
        question.reasoning = reasoning;
        world
            .agent
            .ask(&alice(), &document.id, &question)
            .await
            .unwrap();
        let request = world.llm.requests().pop().unwrap();
        assert_eq!(request.reasoning_effort.as_deref(), Some(effort));
    }
}

#[tokio::test]
async fn ask_returns_tool_calls_for_the_chat() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    let blocks = json!({"blocks": [{"type": "paragraph", "data": {"text": "hi"}}]});
    world.llm.script([
        uses_all(vec![
            call(
                "rag_query",
                json!({"workspace_id": workspace.id, "query": "specs"}),
            ),
            call("insert_blocks", blocks),
        ]),
        says("done"),
    ]);
    let answer = ask(&world, &document, "do stuff").await;
    let query = find(&answer, "rag_query");
    assert_eq!(query.kind, ToolKind::Builtin);
    assert_eq!(query.arguments["query"], "specs");
    assert!(query.ok, "{}", query.result);
    let insert = find(&answer, "insert_blocks");
    assert_eq!(insert.kind, ToolKind::Editing);
    assert!(
        insert.result.starts_with("inserted 1 block(s): ['id-"),
        "{}",
        insert.result
    );
}

#[tokio::test]
async fn answer_has_no_insert_blocks_when_agent_edited_live() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let diagram = json!({"type": "mermaid", "data": {"source": "graph TD; A-->B"}});
    world.llm.script([
        uses("insert_blocks", json!({"blocks": [diagram]})),
        says("I added the diagram."),
    ]);
    let answer = ask(&world, &document, "draw it").await;
    assert_eq!(answer.text, "I added the diagram.");
    assert!(answer.blocks.is_empty());
    let blocks = world.blocks(&document).await;
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["data"]["source"], "graph TD; A-->B");
}

#[tokio::test]
async fn answer_carries_blocks_when_agent_did_not_edit() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script([says("Here is a summary paragraph.")]);
    let answer = ask(&world, &document, "explain").await;
    assert_eq!(answer.blocks[0]["type"], "paragraph");
}

#[tokio::test]
async fn ask_unknown_document_raises_not_found() {
    let world = World::default();
    let result = world
        .agent
        .ask(&alice(), &"ghost".into(), &question("hi"))
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn ask_trashed_document_raises_not_found() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.documents.trash(&alice(), &document.id).await.unwrap();
    let result = world
        .agent
        .ask(&alice(), &document.id, &question("hi"))
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn ask_without_persona_uses_the_plain_system_prompt() {
    let mut bench = Bench::new().await;
    let (caller, workspace) = (alice(), bench.workspace.id.clone());
    bench
        .world
        .persona
        .add_memory(&caller, &workspace, "a fact")
        .await
        .unwrap();
    bench.agent.persona = None;
    bench
        .agent
        .ask(&caller, &bench.document.id, &question("hi"))
        .await
        .unwrap();
    let sent = sent(&bench.world, 0);
    assert_eq!(sent[0].0, "system");
    assert!(!sent[0].1.contains("Remembered facts"));
}

#[tokio::test]
async fn draft_prefixes_the_instruction_and_returns_blocks() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script([says("A drafted paragraph.")]);
    let blocks = world
        .agent
        .draft(&alice(), &document.id, "a launch plan")
        .await
        .unwrap();
    assert_eq!(blocks[0]["type"], "paragraph");
    let prompt = last_sent(&world, 0);
    assert!(prompt.contains("Draft the following as document content:\na launch plan"));
}

#[tokio::test]
async fn summarize_selection_scopes_the_prompt_to_the_blocks() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["keep this", "and this", "ignore me"]).await;
    let selection = ["b1".to_owned(), "b2".to_owned()];
    world
        .agent
        .summarize(&alice(), &document.id, &selection)
        .await
        .unwrap();
    assert!(
        last_sent(&world, 0)
            .contains("only these blocks, ignoring the rest of the document: b1, b2.")
    );
}

#[tokio::test]
async fn summarize_without_selection_covers_the_whole_document() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world
        .agent
        .summarize(&alice(), &document.id, &[])
        .await
        .unwrap();
    let prompt = last_sent(&world, 0);
    assert!(prompt.contains("Summarize this document"));
    assert!(!prompt.contains("only these blocks"));
}

// Edits

#[tokio::test]
async fn agent_edit_is_a_crdt_peer_edit_attributed_to_agent() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["from the agent"]).await;
    let updates = world
        .update_log
        .list_for_document(&document.id)
        .await
        .unwrap();
    assert_eq!(
        updates.last().unwrap().origin.as_deref(),
        Some("agent:alice")
    );
    assert_eq!(
        block_texts(&world.blocks(&document).await),
        ["from the agent"]
    );
}

#[tokio::test]
async fn agent_edit_merges_with_concurrent_human_edit() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let human = yrs::Doc::new();
    let text = human.get_or_insert_text("text");
    text.push(&mut human.transact_mut(), "human typing");
    let typed = human
        .transact()
        .encode_state_as_update_v1(&yrs::StateVector::default());
    world
        .realtime
        .apply(&alice(), &document.id, &typed, None)
        .await
        .unwrap();
    seed(&world, &document, &["agent block"]).await;

    let state = world
        .realtime
        .current_state(&alice(), &document.id)
        .await
        .unwrap();
    let merged = yrs::Doc::new();
    let text = merged.get_or_insert_text("text");
    let update = yrs::Update::decode_v1(&state).unwrap();
    merged.transact_mut().apply_update(update).unwrap();
    assert_eq!(text.get_string(&merged.transact()), "human typing");
    assert_eq!(
        block_texts(&YrsEngine.read_blocks(&[&state]).unwrap()),
        ["agent block"]
    );
}

#[tokio::test]
async fn agent_rejects_invalid_block_type_insertion() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let block = json!({"id": "x", "type": "hologram", "data": {}});
    let result = world
        .agent
        .apply_blocks(&alice(), &document.id, &[block])
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn viewer_cannot_make_agent_edits() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let block = [paragraph("x", "")];
    let result = world
        .agent
        .apply_blocks(&carol(), &document.id, &block)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn agent_adds_text_to_an_existing_block() {
    let world = World::default();
    let (_, document) = world.shared_document("Test Document").await;
    seed(&world, &document, &["Hi"]).await;
    let arguments = json!({"block_id": "b1", "text": "Hi Hello World"});
    world.llm.script([
        uses("update_block", arguments),
        says("Done — I updated the block."),
    ]);
    let answer = ask(&world, &document, "Add the text Hello World to that block").await;
    assert_eq!(answer.text, "Done — I updated the block.");
    assert_eq!(
        block_texts(&world.blocks(&document).await),
        ["Hi Hello World"]
    );
}

#[tokio::test]
async fn agent_update_merges_data_and_keeps_other_keys() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let elements = json!({"a": {"kind": "rect"}});
    let board = json!({"id": "wb", "type": "whiteboard", "data": {"elements": elements}});
    world
        .agent
        .apply_blocks(&alice(), &document.id, &[board])
        .await
        .unwrap();
    let caption = json!({"caption": "diagram"});
    world
        .agent
        .update_block(&alice(), &document.id, "wb", &caption)
        .await
        .unwrap();
    let data = &world.blocks(&document).await[0]["data"];
    assert_eq!(data["caption"], "diagram");
    assert_eq!(data["elements"], elements);
}

#[tokio::test]
async fn agent_inserts_and_deletes_blocks_via_tools() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["keep", "remove me"]).await;
    let heading = json!({"blocks": [{"type": "heading", "data": {"text": "Goals"}}]});
    world.llm.script([
        uses_all(vec![
            call("insert_blocks", heading),
            call("delete_block", json!({"block_id": "b2"})),
        ]),
        says("ok"),
    ]);
    ask(&world, &document, "restructure").await;
    let blocks = world.blocks(&document).await;
    assert_eq!(block_texts(&blocks), ["keep", "Goals"]);
    assert_eq!(blocks[1]["type"], "heading");
}

#[tokio::test]
async fn agent_inserts_blocks_at_a_position() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["first", "third"]).await;
    let block = [paragraph("mid", "second")];
    let agent = &world.agent;
    agent
        .insert_blocks(&alice(), &document.id, &block, Some("b1"))
        .await
        .unwrap();
    assert_eq!(
        block_ids(&world.blocks(&document).await),
        ["b1", "mid", "b2"]
    );
}

#[tokio::test]
async fn agent_replaces_a_block_keeping_its_id() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["plain paragraph"]).await;
    let heading = json!({"type": "heading", "data": {"text": "Title", "level": 1}});
    world
        .agent
        .replace_block(&alice(), &document.id, "b1", &heading)
        .await
        .unwrap();
    let block = &world.blocks(&document).await[0];
    assert_eq!(
        (&block["id"], &block["type"]),
        (&json!("b1"), &json!("heading"))
    );
    assert_eq!(block["data"]["level"].as_f64(), Some(1.0));
}

#[tokio::test]
async fn viewer_cannot_insert_or_replace() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["only block"]).await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let block = paragraph("x", "hijacked");
    let (agent, id, blocks) = (&world.agent, &document.id, [block.clone()]);
    assert_fails!(
        agent.insert_blocks(&carol(), id, &blocks, Some("b1")).await,
        NotAuthorized
    );
    assert_fails!(
        agent.replace_block(&carol(), id, "b1", &block).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn viewer_agent_edit_is_denied_and_reported_to_the_model() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["original"]).await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let arguments = json!({"block_id": "b1", "text": "sneaky"});
    world.llm.script([
        uses("update_block", arguments),
        says("I cannot edit this document."),
    ]);
    world
        .agent
        .ask(&carol(), &document.id, &question("change it"))
        .await
        .unwrap();
    assert_eq!(last_sent(&world, 1), NO_PERMISSION);
    assert_eq!(block_texts(&world.blocks(&document).await), ["original"]);
}

#[tokio::test]
async fn agent_updates_a_table_block() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let data = json!({"header": ["Name", "Description"], "rows": [["Cyberfluids", "CFD library"]]});
    let table = json!({"id": "t1", "type": "table", "data": data});
    world
        .agent
        .apply_blocks(&alice(), &document.id, &[table])
        .await
        .unwrap();
    let link = "[Cyberfluids](https://github.com/x/cyberfluids)";
    let arguments = json!({
        "block_id": "t1", "header": ["Name", "Description"], "rows": [[link, "CFD library"]],
    });
    world
        .llm
        .script([uses("update_table", arguments), says("Linked the names.")]);
    ask(&world, &document, "link the names").await;
    assert_eq!(world.blocks(&document).await[0]["data"]["rows"][0][0], link);
}

#[tokio::test]
async fn update_table_without_header_keeps_existing_header() {
    let bench = Bench::new().await;
    let data = json!({"header": ["Name"], "rows": [["old"]]});
    let table = json!({"id": "t1", "type": "table", "data": data});
    bench
        .agent
        .apply_blocks(&alice(), &bench.document.id, &[table])
        .await
        .unwrap();
    let result = bench
        .run("update_table", json!({"block_id": "t1", "rows": [["new"]]}))
        .await;
    assert_eq!(result, "updated table t1");
    let data = &bench.world.blocks(&bench.document).await[0]["data"];
    assert_eq!(*data, json!({"header": ["Name"], "rows": [["new"]]}));
}

#[tokio::test]
async fn insert_blocks_tool_requires_blocks() {
    let bench = Bench::new().await;
    let result = bench.run("insert_blocks", json!({"blocks": []})).await;
    assert_eq!(result, "error: no blocks provided");
}

#[tokio::test]
async fn editing_tool_reports_missing_arguments_as_error() {
    let bench = Bench::new().await;
    let result = bench
        .run("update_block", json!({"text": "no block id"}))
        .await;
    assert_eq!(result, "error: block_id required");
}

#[tokio::test]
async fn agent_insert_of_a_sourceless_mermaid_is_not_empty() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let block = json!({"type": "mermaid", "data": {"text": "graph TD; A-->B"}});
    world
        .agent
        .apply_blocks(&alice(), &document.id, &[block])
        .await
        .unwrap();
    let block = &world.blocks(&document).await[0];
    assert_eq!(block["type"], "mermaid");
    assert_eq!(block["data"]["source"], "graph TD; A-->B");
}

// The tools on offer

#[tokio::test]
async fn editing_tools_are_offered_and_bound_to_the_open_document() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    ask(&world, &document, "hello").await;
    let tools = world.llm.requests()[0].tools.clone();
    for name in [
        "insert_blocks",
        "update_block",
        "update_table",
        "delete_block",
    ] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        assert!(
            tool.parameters["properties"].get("document_id").is_none(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn meeting_tools_require_a_caller_token() {
    let mut bench = Bench::new().await;
    assert!(has_all(&bench.offered().await, &MEETING_TOOLS));
    bench.options.access_token = None;
    assert!(!has_any(&bench.offered().await, &MEETING_TOOLS));
}

#[tokio::test]
async fn web_media_tools_require_a_caller_token() {
    let mut bench = Bench::new().await;
    assert!(has_all(&bench.offered().await, &WEB_TOOLS));
    bench.options.access_token = Some(String::new());
    assert!(!has_any(&bench.offered().await, &WEB_TOOLS));
}

#[tokio::test]
async fn background_tool_list_omits_destructive_tools() {
    let bench = Bench::new().await;
    let caller = alice();
    let mut session = bench.session(&caller);
    session.background = true;
    let offered = names(bench.agent.available_tools(&session).await);
    assert!(!offered.contains("delete_block"));
    assert!(has_all(
        &offered,
        &["insert_blocks", "update_block", "update_table"]
    ));
}

#[tokio::test]
async fn available_tools_without_persona_omits_memory_tools() {
    let mut bench = Bench::new().await;
    assert!(has_all(&bench.offered().await, &MEMORY_TOOLS));
    bench.agent.persona = None;
    assert!(!has_any(&bench.offered().await, &MEMORY_TOOLS));
}

const GOOGLE_READ_TOOLS: [&str; 8] = [
    "google_gmail_search",
    "google_gmail_read",
    "google_calendar_list",
    "google_free_busy",
    "google_drive_search",
    "google_import_doc",
    "google_sheets_read",
    "google_slides_read",
];

const GOOGLE_GROUPS: [&str; 5] = ["gmail_read", "calendar", "drive", "sheets", "slides"];

#[tokio::test]
async fn google_tools_offered_match_the_granted_scopes() {
    let bench = Bench::new().await;
    connect(&bench.world, &bench.workspace, &GOOGLE_GROUPS).await;
    let offered = bench.offered().await;
    assert!(has_all(&offered, &GOOGLE_READ_TOOLS));
    assert!(offered.contains("google_calendar_create_event"));
    assert!(!offered.contains("google_gmail_draft"));
}

#[tokio::test]
async fn gmail_only_connection_offers_no_write_tool() {
    let bench = Bench::new().await;
    connect(&bench.world, &bench.workspace, &["gmail_read"]).await;
    let mut offered = bench.offered().await;
    offered.retain(|name| name.starts_with("google_"));
    let expected = ["google_gmail_search", "google_gmail_read"].map(str::to_owned);
    assert_eq!(offered, HashSet::from(expected));
}

#[tokio::test]
async fn tool_registry_rejects_a_duplicate_name() {
    let bench = Bench::new().await;
    connect(&bench.world, &bench.workspace, &GOOGLE_GROUPS).await;
    let tools = bench
        .agent
        .available_tools(&bench.session(&alice()))
        .await
        .unwrap();
    let count = tools.len();
    assert_eq!(names(Ok(tools)).len(), count);
}

#[tokio::test]
async fn tool_registry_dispatch_unknown_tool_reports_error() {
    let bench = Bench::new().await;
    assert_eq!(
        bench.run("nope", json!({})).await,
        "error: unknown tool 'nope'"
    );
}

#[tokio::test]
async fn tool_registry_returns_handler_failures_to_the_model() {
    let bench = Bench::new().await;
    let result = bench
        .run("read_document", json!({"document_id": "ghost"}))
        .await;
    assert_eq!(result, "error: document not found");
}

#[test]
fn classify_tool_distinguishes_mcp_editing_builtin() {
    for name in ["insert_blocks", "generate_image", "create_mindmap"] {
        assert_eq!(classify_tool(name), ToolKind::Editing);
    }
    assert_eq!(classify_tool("rag_query"), ToolKind::Builtin);
    assert_eq!(
        classify_tool("github__create_issue"),
        ToolKind::Mcp("github".to_owned())
    );
}

#[tokio::test]
async fn read_document_tool_reads_another_accessible_document() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let (_, other) = world.shared_document("Roadmap").await;
    seed(&world, &other, &["Q3 goals"]).await;
    world.llm.script([
        uses("read_document", json!({"document_id": other.id})),
        says("ok"),
    ]);
    let answer = ask(&world, &document, "read it").await;
    let call = find(&answer, "read_document");
    assert!(call.ok);
    assert!(call.result.starts_with("# Roadmap\n") && call.result.contains("Q3 goals"));
}

#[tokio::test]
async fn read_document_tool_reports_missing_document_as_error() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script([
        uses("read_document", json!({"document_id": "ghost"})),
        says("ok"),
    ]);
    let answer = ask(&world, &document, "read it").await;
    let call = find(&answer, "read_document");
    assert!(!call.ok && call.result.starts_with("error:"));
}

// Background runs

async fn background(
    world: &World,
    document: &Document,
    limits: BackgroundLimits,
) -> cyberarche_application::use_cases::agent::BackgroundResult {
    let run = world
        .agent
        .run_background(&alice(), &document.id, "work", limits)
        .await;
    run.unwrap()
}

#[tokio::test]
async fn run_background_succeeds_and_reports_workspace() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.llm.script([says("daily report done")]);
    let result = background(&world, &document, BackgroundLimits::default()).await;
    assert_eq!(result.text, "daily report done");
    assert_eq!(result.outcome, RunOutcome::Succeeded);
    assert!(!result.edited && result.tools_used.is_empty());
    assert_eq!(result.workspace_id, workspace.id);
}

#[tokio::test]
async fn run_background_refuses_destructive_tools() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["precious"]).await;
    world.llm.script([
        uses("delete_block", json!({"block_id": "b1"})),
        says("could not"),
    ]);
    let result = background(&world, &document, BackgroundLimits::default()).await;
    assert!(last_sent(&world, 1).contains("destructive tools are disabled"));
    assert_eq!(block_texts(&world.blocks(&document).await), ["precious"]);
    assert_eq!(result.outcome, RunOutcome::Succeeded);
}

#[tokio::test]
async fn run_background_stops_at_the_round_limit() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script(vec![insert_text("x"); 10]);
    let limits = BackgroundLimits {
        tool_rounds: 1,
        ..BackgroundLimits::default()
    };
    let result = background(&world, &document, limits).await;
    assert_eq!(result.outcome, RunOutcome::StoppedRounds);
    assert!(result.edited);
    assert_eq!(result.tools_used, ["insert_blocks"]);
}

#[tokio::test]
async fn run_background_stops_at_the_action_limit_mid_response() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let calls = [insert_text("a"), insert_text("b")].map(|mut r| r.tool_calls.remove(0));
    world
        .llm
        .script([uses_all(calls.to_vec()), says("never reached")]);
    let limits = BackgroundLimits {
        actions: Some(1),
        ..BackgroundLimits::default()
    };
    let result = background(&world, &document, limits).await;
    assert_eq!(result.outcome, RunOutcome::StoppedActions);
    assert_eq!(result.tools_used, ["insert_blocks"]);
    assert_eq!(block_texts(&world.blocks(&document).await), ["a"]);
}

#[tokio::test]
async fn run_background_stops_at_the_deadline() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script(vec![insert_text("x"); 3]);
    let limits = BackgroundLimits {
        wall_seconds: Some(0),
        ..BackgroundLimits::default()
    };
    let result = background(&world, &document, limits).await;
    assert_eq!(result.outcome, RunOutcome::StoppedTimeout);
    assert!(result.tools_used.is_empty());
}

// Changing and continuing text

#[tokio::test]
async fn transform_text_prompts_the_llm_with_the_selection() {
    let cases = [
        ("rewrite", None, "clearer"),
        ("shorten", None, "concise"),
        ("expand", None, "more detail"),
        ("fix", None, "spelling"),
        ("translate", Some("Español"), "Español"),
        ("translate", None, "English"),
    ];
    for (action, target, marker) in cases {
        let world = World::default();
        let (_, document) = world.shared_document("Doc").await;
        world.llm.script([says("  transformed  ")]);
        let text = "the selected text";
        let result = world
            .agent
            .transform_text(&alice(), &document.id, text, action, target)
            .await;
        assert_eq!(result.unwrap(), "transformed");
        let sent = sent(&world, 0);
        assert_eq!(roles(&sent), ["system", "user"]);
        assert_eq!(sent[1].1, text);
        assert!(sent[0].1.contains(marker), "{action}");
        assert!(world.llm.requests()[0].tools.is_empty());
    }
}

#[tokio::test]
async fn transform_text_does_not_modify_the_document() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["original"]).await;
    let before = world.update_log.count(&document.id).await.unwrap();
    let (agent, id) = (&world.agent, &document.id);
    agent
        .transform_text(&alice(), id, "original", "rewrite", None)
        .await
        .unwrap();
    assert_eq!(world.update_log.count(id).await.unwrap(), before);
    assert_eq!(block_texts(&world.blocks(&document).await), ["original"]);
}

#[tokio::test]
async fn transform_text_requires_view_access() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let (agent, id) = (&world.agent, &document.id);
    let result = agent
        .transform_text(&carol(), id, "secret", "rewrite", None)
        .await;
    assert_fails!(result, NotAuthorized);
    assert!(world.llm.requests().is_empty());
}

#[tokio::test]
async fn transform_text_rejects_unknown_action() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let (agent, id) = (&world.agent, &document.id);
    let result = agent
        .transform_text(&alice(), id, "hello", "translorate", None)
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn continue_writing_returns_the_completion_from_the_llm() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script([says(" It was raining.  ")]);
    let text = "The night was dark.";
    let result = world
        .agent
        .continue_writing(&alice(), &document.id, text)
        .await;
    assert_eq!(result.unwrap(), " It was raining.");
    let sent = sent(&world, 0);
    assert_eq!(roles(&sent), ["system", "user"]);
    assert_eq!(sent[1].1, text);
    assert!(world.llm.requests()[0].tools.is_empty());
}

#[tokio::test]
async fn continue_writing_skips_the_llm_for_blank_text() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let result = world
        .agent
        .continue_writing(&alice(), &document.id, "   \n  ")
        .await;
    assert_eq!(result.unwrap(), "");
    assert!(world.llm.requests().is_empty());
}

#[tokio::test]
async fn continue_writing_requires_view_access() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let result = world
        .agent
        .continue_writing(&carol(), &document.id, "secret")
        .await;
    assert_fails!(result, NotAuthorized);
}

// Blocks

fn kinds(blocks: &[Value]) -> Vec<&str> {
    blocks
        .iter()
        .map(|block| block["type"].as_str().unwrap())
        .collect()
}

fn parsed(text: &str) -> Vec<Value> {
    answer_blocks(&SequentialIds::default(), text)
}

#[test]
fn answer_blocks_detects_code_mermaid_latex_and_prose() {
    let blocks = parsed(
        "Here is the idea.\n\n```python\nprint('hi')\n```\n\nA diagram:\n\n\
         ```mermaid\ngraph TD; A-->B\n```\n\nThe law is $$E = mc^2$$ exactly.",
    );
    let expected = [
        "paragraph",
        "code",
        "paragraph",
        "mermaid",
        "paragraph",
        "latex",
        "paragraph",
    ];
    assert_eq!(kinds(&blocks), expected);
    assert_eq!(blocks[0]["data"], json!({"text": "Here is the idea."}));
    assert_eq!(
        blocks[1]["data"],
        json!({"source": "print('hi')", "language": "python"})
    );
    assert_eq!(blocks[3]["data"]["source"], "graph TD; A-->B");
    assert_eq!(blocks[5]["data"]["source"], "E = mc^2");
}

#[test]
fn answer_blocks_converts_bracket_display_math_to_latex() {
    let blocks = parsed("The equations:\n\n\\[ \\nabla \\cdot E = 0 \\]");
    assert_eq!(kinds(&blocks), ["paragraph", "latex"]);
    assert_eq!(blocks[1]["data"]["source"], "\\nabla \\cdot E = 0");
}

#[test]
fn answer_blocks_normalizes_inline_paren_math_to_dollar() {
    let blocks = parsed("The value \\(x^2\\) is positive.");
    assert_eq!(block_texts(&blocks), ["The value $x^2$ is positive."]);
}

#[test]
fn answer_blocks_plain_prose_is_paragraphs() {
    let blocks = parsed("First para.\n\nSecond para.");
    assert_eq!(kinds(&blocks), ["paragraph", "paragraph"]);
    assert_eq!(block_texts(&blocks), ["First para.", "Second para."]);
}

#[test]
fn answer_blocks_never_empty_for_nonempty_text() {
    assert_eq!(block_texts(&parsed("just text")), ["just text"]);
}

#[test]
fn answer_blocks_parses_a_divider() {
    let blocks = parsed("above\n\n---\n\nbelow");
    assert_eq!(kinds(&blocks), ["paragraph", "divider", "paragraph"]);
}

#[test]
fn answer_blocks_parses_headings_and_lists() {
    let blocks = parsed(
        "# Title\n#### Detail\nIntro line.\n- first\n1. one\n> a quote\n- [ ] open\n- [x] done",
    );
    let found: Vec<_> = blocks
        .iter()
        .map(|b| json!([b["type"], b["data"]]))
        .collect();
    let expected = [
        json!(["heading", {"text": "Title", "level": 1}]),
        json!(["heading", {"text": "Detail", "level": 4}]),
        json!(["paragraph", {"text": "Intro line."}]),
        json!(["bulleted_list", {"text": "first"}]),
        json!(["numbered_list", {"text": "one"}]),
        json!(["quote", {"text": "a quote"}]),
        json!(["todo", {"text": "open", "checked": false}]),
        json!(["todo", {"text": "done", "checked": true}]),
    ];
    assert_eq!(found, expected);
}

#[test]
fn expand_block_splits_paragraph_with_heading_and_fenced_code() {
    let text = "## Example (Python):\n```python\ndef f(x):\n    return x**2\n```";
    let blocks = expand_block(&SequentialIds::default(), paragraph("p", text));
    assert_eq!(kinds(&blocks), ["heading", "code"]);
    assert_eq!(
        blocks[0]["data"],
        json!({"text": "Example (Python):", "level": 2})
    );
    let code = json!({"source": "def f(x):\n    return x**2", "language": "python"});
    assert_eq!(blocks[1]["data"], code);
}

#[test]
fn expand_block_leaves_plain_paragraph_and_typed_blocks_untouched() {
    let code = json!({"type": "code", "data": {"source": "## not a heading", "language": "md"}});
    let blocks = [
        paragraph("p", "Just a normal sentence."),
        paragraph("p", "The range is 3 - 5 items."),
        code,
    ];
    for block in blocks {
        assert_eq!(
            expand_block(&SequentialIds::default(), block.clone()),
            [block]
        );
    }
}

fn normalized(kind: &str, data: Value) -> Value {
    normalize_block(json!({"type": kind, "data": data}))["data"].take()
}

#[test]
fn normalize_maps_misplaced_content_to_source() {
    let data = normalized("mermaid", json!({"text": "graph TD; A-->B"}));
    assert_eq!(data["source"], "graph TD; A-->B");
    assert_eq!(
        normalized("latex", json!({"code": "E=mc^2"}))["source"],
        "E=mc^2"
    );
}

#[test]
fn normalize_defaults_code_language_and_source() {
    let data = normalized("code", json!({"text": "print(1)"}));
    assert_eq!(
        (&data["source"], &data["language"]),
        (&json!("print(1)"), &json!("text"))
    );
}

#[test]
fn normalize_keeps_correct_source_and_leaves_text_blocks() {
    let unchanged = [
        ("mermaid", json!({"source": "graph LR; X-->Y"})),
        ("paragraph", json!({"text": "hello"})),
    ];
    for (kind, data) in unchanged {
        assert_eq!(normalized(kind, data.clone()), data);
    }
}

#[test]
fn normalize_maps_src_and_href_to_url() {
    let cases = [("image", "src"), ("embed", "href"), ("image", "url")];
    for (kind, key) in cases {
        assert_eq!(
            normalized(kind, json!({key: "https://x/i"}))["url"],
            "https://x/i"
        );
    }
}

#[test]
fn agent_sees_table_cells_in_its_context() {
    let data = json!({"header": ["Name"], "rows": [["Cyberfluids"], ["CalculixPP"]]});
    let rendered = render_block(&json!({"id": "t1", "type": "table", "data": data}));
    let expected = "[block:t1] (table) \n| Name |\n| --- |\n| Cyberfluids |\n| CalculixPP |";
    assert_eq!(rendered, expected);
}

// Mind maps

fn branches(labels: &[&str]) -> Vec<Branch> {
    let branch = |label: &&str| Branch {
        label: (*label).to_owned(),
        children: Vec::new(),
    };
    labels.iter().map(branch).collect()
}

#[test]
fn build_mindmap_is_a_valid_excalidraw_scene() {
    let mut map = branches(&["ML", "NLP", "Vision"]);
    map[0].children = vec!["DL".to_owned(), "RL".to_owned()];
    let scene = build_mindmap("AI", &map);
    assert_eq!(
        (&scene["type"], &scene["version"]),
        (&json!("excalidraw"), &json!(2))
    );
    let elements = scene["elements"].as_array().unwrap();
    // A box and a label for the center, and an arrow too for all other nodes.
    assert_eq!(elements.len(), 2 + 3 * 5);
    let ids: HashSet<_> = elements.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), elements.len());
    for field in ["x", "y", "width", "height", "seed", "version", "isDeleted"] {
        assert!(elements.iter().all(|e| !e[field].is_null()), "{field}");
    }
    let described = describe_scene(&scene);
    for part in ["AI", "ML → DL", "AI → NLP"] {
        assert!(described.contains(part), "{described}");
    }
}

#[test]
fn describe_scene_tolerates_bad_input() {
    assert_eq!(describe_scene(&json!("")), "(empty canvas)");
    assert_eq!(describe_scene(&json!("{not json")), "(unreadable canvas)");
    assert_eq!(describe_scene(&json!({"elements": []})), "(empty canvas)");
}

#[test]
fn render_block_describes_an_excalidraw_scene() {
    let scene = build_mindmap("Topic", &branches(&["Idea A"])).to_string();
    let block = json!({"id": "b1", "type": "excalidraw", "data": {"scene": scene}});
    let expected = "[block:b1] (excalidraw) shapes: Topic, Idea A | connections: Topic → Idea A";
    assert_eq!(render_block(&block), expected);
}

#[tokio::test]
async fn agent_create_mindmap_inserts_an_excalidraw_block() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let map =
        json!({"central": "Roadmap", "branches": [{"label": "Q1", "children": ["Auth"]}, "Q2"]});
    world
        .llm
        .script([uses("create_mindmap", map), says("Here is your mind map.")]);
    let answer = ask(&world, &document, "map the roadmap").await;
    let result = &find(&answer, "create_mindmap").result;
    assert_eq!(result, "created a mind map for 'Roadmap' with 2 branch(es)");
    let blocks = world.blocks(&document).await;
    assert_eq!(kinds(&blocks), ["excalidraw"]);
    let described = describe_scene(&blocks[0]["data"]["scene"]);
    assert!(
        described.starts_with("shapes: Roadmap, Q1, Auth, Q2 |"),
        "{described}"
    );
}

#[tokio::test]
async fn create_mindmap_requires_central_and_branches() {
    let bench = Bench::new().await;
    let result = bench
        .run("create_mindmap", json!({"central": "", "branches": ["a"]}))
        .await;
    assert_eq!(result, "error: central topic required");
    for branches in [json!([]), json!("oops")] {
        let map = json!({"central": "AI", "branches": branches});
        let result = bench.run("create_mindmap", map).await;
        assert_eq!(result, "error: at least one branch required");
    }
}

#[tokio::test]
async fn create_mindmap_denies_a_viewer() {
    let bench = Bench::new().await;
    let map = json!({"central": "AI", "branches": ["ML"]});
    assert_eq!(
        bench.run_as_viewer("create_mindmap", map).await,
        NO_PERMISSION
    );
}

// Images

fn is_file_of(url: &Value, workspace: &WorkspaceId) -> bool {
    let prefix = format!("/api/v1/workspaces/{workspace}/files/");
    url.as_str().unwrap().starts_with(&prefix)
}

#[tokio::test]
async fn agent_generate_image_inserts_an_image_block() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.llm.script([
        uses("generate_image", json!({"prompt": "a red fox"})),
        says("Here is your image."),
    ]);
    let answer = ask(&world, &document, "draw a fox").await;
    assert_eq!(world.images.prompts(), ["a red fox"]);
    let blocks = world.blocks(&document).await;
    assert_eq!(kinds(&blocks), ["image"]);
    assert!(is_file_of(&blocks[0]["data"]["url"], &workspace.id));
    assert_eq!(blocks[0]["data"]["alt"], "a red fox");
    assert!(answer.blocks.is_empty());
}

#[tokio::test]
async fn generate_image_reports_unavailable_when_unconfigured() {
    let mut bench = Bench::new().await;
    bench.agent.images = None;
    let result = bench.run("generate_image", json!({"prompt": "x"})).await;
    assert_eq!(result, "error: image generation is not configured");
    assert!(!bench.offered().await.contains("generate_image"));
}

#[tokio::test]
async fn generate_image_requires_a_prompt() {
    let bench = Bench::new().await;
    let result = bench.run("generate_image", json!({"prompt": "   "})).await;
    assert_eq!(result, "error: prompt required");
}

#[tokio::test]
async fn generate_image_denies_a_viewer() {
    let bench = Bench::new().await;
    let result = bench
        .run_as_viewer("generate_image", json!({"prompt": "a fox"}))
        .await;
    assert_eq!(result, NO_PERMISSION);
    assert!(bench.world.images.prompts().is_empty());
}

#[tokio::test]
async fn generate_image_maps_provider_failure_to_error() {
    let bench = Bench::new().await;
    bench.world.images.set_failure("provider down");
    let result = bench
        .run("generate_image", json!({"prompt": "a fox"}))
        .await;
    assert_eq!(result, "error: provider down");
}

// Uploaded files

async fn ingest(
    world: &World,
    document: &Document,
    name: &str,
    content: impl Into<Vec<u8>>,
) -> AppResult<Vec<Value>> {
    let mut file = crate::knowledge::file(name, "");
    file.content = content.into();
    world.agent.ingest_file(&alice(), &document.id, file).await
}

#[tokio::test]
async fn csv_ingestion_creates_matching_table_block() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    let content = "name,score\r\nada,99\r\ngrace,97\r\n";
    let blocks = ingest(&world, &document, "scores.csv", content)
        .await
        .unwrap();
    assert_eq!(kinds(&blocks), ["table"]);
    assert_eq!(blocks[0]["data"]["header"], json!(["name", "score"]));
    assert_eq!(
        blocks[0]["data"]["rows"],
        json!([["ada", "99"], ["grace", "97"]])
    );
    assert_eq!(kinds(&world.blocks(&document).await), ["table"]);
    // The original goes to the knowledge base of the workspace.
    let files = world
        .knowledge
        .list_sources(&alice(), &workspace.id)
        .await
        .unwrap();
    assert!(format!("{files:?}").contains("scores.csv"));
}

#[tokio::test]
async fn excel_ingestion_creates_table_per_sheet() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let content = include_bytes!("../../../extraction/tests/fixtures/book.xlsx");
    let blocks = ingest(&world, &document, "book.xlsx", content.as_slice())
        .await
        .unwrap();
    assert_eq!(kinds(&blocks), ["heading", "table", "heading", "table"]);
    assert_eq!(blocks[0]["data"]["text"], "Values");
    assert_eq!(
        blocks[1]["data"]["header"],
        json!(["Name", "Value", "Note"])
    );
    assert_eq!(blocks[1]["data"]["rows"][0], json!(["int", "3", ""]));
}

#[tokio::test]
async fn pdf_ingestion_extracts_paragraph_blocks() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let content = include_bytes!("../../../extraction/tests/fixtures/hello.pdf");
    let blocks = ingest(&world, &document, "hello.pdf", content.as_slice())
        .await
        .unwrap();
    assert_eq!(kinds(&blocks), ["paragraph"]);
    assert_eq!(block_texts(&blocks), ["Hello CyberArche"]);
}

#[tokio::test]
async fn unsupported_file_type_is_rejected() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let result = ingest(&world, &document, "binary.exe", "MZ").await;
    assert_fails!(result, ValidationFailed);
}

// Python

#[tokio::test]
async fn agent_run_python_inserts_figures_and_returns_output() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.llm.script([
        uses("run_python", json!({"code": "plt.plot([1,2,3])"})),
        says("Here is your plot."),
    ]);
    let answer = ask(&world, &document, "plot it").await;
    assert_eq!(world.code.runs(), ["plt.plot([1,2,3])"]);
    let blocks = world.blocks(&document).await;
    assert_eq!(kinds(&blocks), ["image"]);
    assert!(is_file_of(&blocks[0]["data"]["url"], &workspace.id));
    let run = find(&answer, "run_python");
    assert_eq!(run.kind, ToolKind::Builtin);
    let expected = "success\nstdout:\nmean=2.0\n\ninserted 1 figure(s) into the document";
    assert_eq!(run.result, expected);
}

#[tokio::test]
async fn run_python_reports_unavailable_when_unconfigured() {
    let mut bench = Bench::new().await;
    bench.agent.code = None;
    let result = bench.run("run_python", json!({"code": "1 + 1"})).await;
    assert_eq!(result, "error: code execution is not configured");
}

#[tokio::test]
async fn run_python_requires_code() {
    let bench = Bench::new().await;
    assert_eq!(
        bench.run("run_python", json!({"code": "  "})).await,
        "error: code required"
    );
}

#[tokio::test]
async fn run_python_denies_a_viewer() {
    let bench = Bench::new().await;
    let result = bench
        .run_as_viewer("run_python", json!({"code": "1 + 1"}))
        .await;
    assert_eq!(result, NO_PERMISSION);
    assert!(bench.world.code.runs().is_empty());
}

#[tokio::test]
async fn run_python_maps_interpreter_failure_to_error() {
    let bench = Bench::new().await;
    bench.world.code.set_failure("sandbox unreachable");
    let result = bench.run("run_python", json!({"code": "1 + 1"})).await;
    assert_eq!(result, "error: sandbox unreachable");
}

#[test]
fn summarize_python_reports_failure_result_and_tables() {
    let outcome = CodeExecutionResult {
        success: false,
        stdout: "partial\n".to_owned(),
        stderr: "Traceback: boom".to_owned(),
        result: Some("42".to_owned()),
        tables: ["| a |", "| c |", "| never shown |"]
            .map(str::to_owned)
            .to_vec(),
        ..CodeExecutionResult::default()
    };
    let expected = "failed\nstdout:\npartial\n\nresult: 42\nerror:\nTraceback: boom\n\
                    table:\n| a |\ntable:\n| c |";
    assert_eq!(render::python_result(&outcome, 0), expected);
}

// Meetings

fn token_and(argument: &str) -> [(String, String); 1] {
    [("tok-1".to_owned(), argument.to_owned())]
}

async fn ask_signed_in(world: &World, name: &str, arguments: Value) -> ToolCallLog {
    let (_, document) = world.shared_document("Doc").await;
    world.llm.script([uses(name, arguments), says("done")]);
    let question = signed_in("go", "tok-1");
    let answer = world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap();
    find(&answer, name).clone()
}

#[tokio::test]
async fn agent_reads_a_meeting_transcript_with_delegated_token() {
    let world = World::default();
    let arguments = json!({"recording_id": "rec-1"});
    let call = ask_signed_in(&world, "get_meeting_transcript", arguments).await;
    assert_eq!(world.meetings.calls(), token_and("rec-1"));
    for part in [
        "Weekly standup",
        "Alice: draft the spec",
        "Alice: hello everyone",
    ] {
        assert!(call.result.contains(part), "{}", call.result);
    }
}

#[tokio::test]
async fn agent_asks_across_meetings() {
    let world = World::default();
    ask_signed_in(&world, "ask_meetings", json!({"question": "roadmap?"})).await;
    assert_eq!(world.meetings.calls(), token_and("roadmap?"));
}

#[tokio::test]
async fn agent_lists_meetings_with_delegated_token() {
    let world = World::default();
    let call = ask_signed_in(&world, "list_meetings", json!({})).await;
    assert_eq!(world.meetings.calls(), token_and(""));
    let expected = "meetings:\n- id=rec-1 | 2026-07-01T10:00:00Z | ready | Weekly standup";
    assert_eq!(call.result, expected);
}

#[tokio::test]
async fn the_access_token_is_not_recorded_or_sent_to_the_model() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    world
        .llm
        .script([uses("list_meetings", json!({})), says("done")]);
    let question = signed_in("go", "tok-secret");
    let answer = world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap();
    let runs = world
        .agent
        .run_history(&alice(), &document.id)
        .await
        .unwrap();
    let requests = world.llm.requests();
    assert!(!format!("{answer:?} {runs:?} {requests:?}").contains("tok-secret"));
}

#[tokio::test]
async fn meetings_tool_reports_unavailable_when_unconfigured() {
    let mut bench = Bench::new().await;
    bench.agent.meetings = None;
    let result = bench.run("list_meetings", json!({})).await;
    assert_eq!(result, "error: meeting transcripts are not configured");
}

#[tokio::test]
async fn meetings_tool_requires_sign_in() {
    let mut bench = Bench::new().await;
    bench.options.access_token = None;
    let result = bench.run("list_meetings", json!({})).await;
    assert_eq!(result, "error: sign in required to access meetings");
}

#[tokio::test]
async fn meetings_tool_validates_arguments() {
    let bench = Bench::new().await;
    let result = bench.run("get_meeting_transcript", json!({})).await;
    assert_eq!(result, "error: recording_id required");
    let result = bench.run("ask_meetings", json!({"question": " "})).await;
    assert_eq!(result, "error: question required");
    let result = bench.run("bogus_meetings", json!({})).await;
    assert_eq!(result, "error: unknown tool 'bogus_meetings'");
}

fn plain_error(message: &'static str) -> AppError {
    anyhow::Error::msg(message).into()
}

#[test]
fn meetings_error_maps_provider_statuses() {
    let status = |status| render::meetings_error(&AppError::upstream(status, "HTTP"));
    assert!(status(401).contains("not signed in"));
    assert!(status(403).contains("not signed in"));
    assert!(status(404).contains("not found"));
    assert_eq!(render::meetings_error(&plain_error("weird")), "weird");
    assert_eq!(
        render::meetings_error(&plain_error("")),
        "meetings service error"
    );
}

#[tokio::test]
async fn meetings_provider_failure_is_returned_as_error() {
    let bench = Bench::new().await;
    bench.world.meetings.set_failure("down");
    assert_eq!(bench.run("list_meetings", json!({})).await, "error: down");
}

#[test]
fn render_meeting_list_and_transcript_edge_cases() {
    assert_eq!(render::meeting_list(&[]), "no meetings found");
    let bare = MeetingTranscript {
        id: "rec-2".to_owned(),
        status: "processing".to_owned(),
        ..MeetingTranscript::default()
    };
    let expected = "meeting rec-2 (processing)\n\n(transcript not ready yet)";
    assert_eq!(render::meeting_transcript(&bare), expected);
}

// Web and media

#[tokio::test]
async fn agent_web_search_forwards_token_and_renders() {
    let world = World::default();
    let call = ask_signed_in(&world, "web_search", json!({"query": "cyberdyne"})).await;
    assert_eq!(world.web_media.calls(), token_and("cyberdyne"));
    let expected =
        "web results:\n1. First — https://a.test/1\n   one\n2. Second — https://a.test/2";
    assert_eq!(call.result, expected);
}

#[tokio::test]
async fn agent_youtube_transcript_forwards_token() {
    let world = World::default();
    let call = ask_signed_in(&world, "youtube_transcript", json!({"video": "abc123"})).await;
    assert_eq!(world.web_media.calls(), token_and("abc123"));
    assert!(
        call.result
            .starts_with("transcript for video abc123 — A talk [en]\n\nHello")
    );
}

#[tokio::test]
async fn agent_youtube_playlist_forwards_token() {
    let world = World::default();
    let call = ask_signed_in(&world, "youtube_playlist", json!({"playlist": "pl-1"})).await;
    assert_eq!(world.web_media.calls(), token_and("pl-1"));
    let expected = "playlist videos:\n1. Ep 1 — https://y.test/v1\n2. Ep 2 — https://y.test/v2";
    assert_eq!(call.result, expected);
}

#[tokio::test]
async fn web_media_tool_reports_unavailable_when_unconfigured() {
    let mut bench = Bench::new().await;
    bench.agent.web_media = None;
    let result = bench.run("web_search", json!({"query": "x"})).await;
    assert_eq!(result, "error: web and media tools are not configured");
}

#[tokio::test]
async fn web_media_tool_requires_sign_in() {
    let mut bench = Bench::new().await;
    bench.options.access_token = None;
    let result = bench.run("web_search", json!({"query": "x"})).await;
    assert_eq!(result, "error: sign in required to use web and media tools");
}

#[tokio::test]
async fn web_media_tool_validates_arguments() {
    let bench = Bench::new().await;
    let cases = [
        ("web_search", json!({"query": " "}), "query required"),
        ("youtube_transcript", json!({}), "video required"),
        (
            "youtube_playlist",
            json!({"playlist": ""}),
            "playlist required",
        ),
        ("bogus_media", json!({}), "unknown tool 'bogus_media'"),
    ];
    for (name, arguments, error) in cases {
        assert_eq!(bench.run(name, arguments).await, format!("error: {error}"));
    }
}

#[test]
fn web_media_error_maps_auth_and_missing_statuses() {
    let status = |status| render::web_media_error(&AppError::upstream(status, "HTTP"));
    assert!(status(401).contains("not signed in"));
    assert!(status(404).contains("not found"));
    assert_eq!(render::web_media_error(&plain_error("odd")), "odd");
    assert_eq!(
        render::web_media_error(&plain_error("")),
        "web/media service unavailable"
    );
}

#[test]
fn web_media_error_maps_5xx_to_graceful_message() {
    let error = AppError::upstream(503, "Server error for url https://internal");
    let message = render::web_media_error(&error);
    assert!(message.contains("temporarily unavailable"));
    assert!(!message.contains("http") && !message.contains("url"));
}

#[tokio::test]
async fn web_media_provider_failure_is_returned_as_error() {
    let bench = Bench::new().await;
    bench.world.web_media.set_failure("down");
    assert_eq!(
        bench.run("web_search", json!({"query": "x"})).await,
        "error: down"
    );
}

#[test]
fn render_web_media_edge_cases() {
    assert_eq!(render::search_results(&[]), "no results found");
    assert_eq!(render::playlist(&[]), "no videos found");
    let silent = Transcript {
        video_id: "v9".to_owned(),
        ..Transcript::default()
    };
    let expected = "transcript for video v9\n(no transcript available)";
    assert_eq!(render::transcript(&silent), expected);
}

// Memory

#[tokio::test]
async fn persona_tools_report_unconfigured_when_absent() {
    let mut bench = Bench::new().await;
    bench.agent.persona = None;
    let result = bench.run("remember", json!({"note": "x"})).await;
    assert_eq!(result, "error: agent memory is not configured");
}

#[tokio::test]
async fn persona_tool_validates_arguments() {
    let bench = Bench::new().await;
    assert_eq!(
        bench.run("remember", json!({"note": " "})).await,
        "error: note required"
    );
    assert_eq!(
        bench.run("forget", json!({})).await,
        "error: memory_id required"
    );
    let result = bench.run("bogus_memory", json!({})).await;
    assert_eq!(result, "error: unknown tool 'bogus_memory'");
}

#[tokio::test]
async fn agent_lists_and_forgets_memories_via_tools() {
    let bench = Bench::new().await;
    let (caller, workspace) = (alice(), &bench.workspace.id);
    let persona = &bench.world.persona;
    let memory = persona
        .add_memory(&caller, workspace, "We deploy on Fridays.")
        .await
        .unwrap();
    let listed = bench.run("list_memories", json!({})).await;
    let expected = format!(
        "workspace memories:\n- id={} | We deploy on Fridays.",
        memory.id
    );
    assert_eq!(listed, expected);
    let forgot = bench.run("forget", json!({"memory_id": memory.id})).await;
    assert_eq!(forgot, format!("forgot memory {}", memory.id));
    assert!(
        persona
            .list_memories(&caller, workspace)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn remember_tool_rejects_a_secret_as_an_error_string() {
    let bench = Bench::new().await;
    let note = "the API key is sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX";
    let result = bench.run("remember", json!({"note": note})).await;
    assert!(
        result.starts_with("error:") && result.contains("secret"),
        "{result}"
    );
}

#[test]
fn render_memories_empty() {
    assert_eq!(
        render::memories(&[]),
        "no memories saved for this workspace"
    );
}

// Google

#[tokio::test]
async fn google_tools_report_unconfigured_when_absent() {
    let mut bench = Bench::new().await;
    bench.agent.google = None;
    for name in ["google_gmail_search", "google_free_busy"] {
        let result = bench.run(name, json!({"query": "x"})).await;
        assert_eq!(result, "error: Google Workspace is not configured");
    }
}

#[tokio::test]
async fn google_tool_failure_is_returned_as_error() {
    let bench = Bench::new().await;
    let result = bench
        .run("google_gmail_search", json!({"query": "x"}))
        .await;
    assert!(result.starts_with("error:"), "{result}");
}

#[tokio::test]
async fn google_read_tools_render_results() {
    let bench = Bench::new().await;
    connect(&bench.world, &bench.workspace, &GOOGLE_GROUPS).await;
    let window = json!({"time_min": "t0", "time_max": "t1"});
    let event = json!({"summary": "Sync", "start": "s", "end": "e", "attendees": ["x@y.com"]});
    let cases = [
        (
            "google_gmail_search",
            json!({"query": "hi"}),
            "gmail results:\n- id=m1 | re: hi — a@b.com: hello",
        ),
        (
            "google_gmail_read",
            json!({"message_id": "m1"}),
            "Subject — from a@b.com\n\nfull body",
        ),
        (
            "google_gmail_draft",
            json!({"to": "x"}),
            "error: unknown tool 'google_gmail_draft'",
        ),
        (
            "google_calendar_list",
            window.clone(),
            "calendar events:\n- Standup | t0 → t1",
        ),
        ("google_free_busy", window, "busy periods:\n- t0 → t1"),
        (
            "google_calendar_create_event",
            event,
            "created calendar event (id=event-1)",
        ),
        (
            "google_drive_search",
            json!({"query": "plan"}),
            "drive files:\n- id=d1 | plan.doc",
        ),
        (
            "google_sheets_read",
            json!({"spreadsheet_id": "sh-1"}),
            "A1\tB1\nvalues from sh-1",
        ),
        (
            "google_slides_read",
            json!({"presentation_id": "pr-1"}),
            "Slide 1: deck pr-1",
        ),
    ];
    for (name, arguments, expected) in cases {
        assert_eq!(bench.run(name, arguments).await, expected);
    }
    assert_eq!(bench.world.google_port.events()[0].attendees, ["x@y.com"]);
}

#[tokio::test]
async fn google_empty_results_render_friendly_text() {
    let bench = Bench::new().await;
    connect(&bench.world, &bench.workspace, &GOOGLE_GROUPS).await;
    bench.world.google_port.set_empty();
    let cases = [
        ("google_free_busy", "no busy periods in that window"),
        ("google_drive_search", "no files found"),
        ("google_import_doc", "the doc was empty"),
        ("google_sheets_read", "(empty sheet)"),
        ("google_slides_read", "(empty presentation)"),
    ];
    for (name, expected) in cases {
        assert_eq!(bench.run(name, json!({})).await, expected);
    }
}

#[test]
fn render_gmail_and_events_empty() {
    assert_eq!(render::gmail(&[]), "no messages found");
    assert_eq!(render::calendar_events(&[]), "no events in that window");
}
