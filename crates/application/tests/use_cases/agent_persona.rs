use crate::agent::{question, says, sent, uses};
use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::agent_memory::CustomInstructionsRepository;
use cyberarche_application::use_cases::agent_persona::InstructionScope::{
    self, Personal, Workspace,
};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::Permission;
use serde_json::json;

const SECRET: &str = "the API key is sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX";

/// The system prompt of a new run by `caller`.
async fn system_prompt(world: &World, caller: &CallerContext, document: &Document) -> String {
    world
        .agent
        .ask(caller, &document.id, &question("where do widgets ship?"))
        .await
        .unwrap();
    let last = world.llm.requests().len() - 1;
    sent(world, last).remove(0).1
}

async fn set(world: &World, workspace: &WorkspaceId, scope: InstructionScope, text: &str) {
    world
        .persona
        .set_instructions(&alice(), workspace, scope, text)
        .await
        .unwrap();
}

async fn get(world: &World, workspace: &WorkspaceId, scope: InstructionScope) -> Option<String> {
    world
        .persona
        .instructions(&alice(), workspace, scope)
        .await
        .unwrap()
}

async fn context(world: &World, workspace: &WorkspaceId) -> String {
    world
        .persona
        .build_context(&alice(), workspace, "hi")
        .await
        .unwrap()
}

async fn memories(world: &World, workspace: &WorkspaceId) -> Vec<String> {
    let memories = world
        .persona
        .list_memories(&alice(), workspace)
        .await
        .unwrap();
    memories.into_iter().map(|memory| memory.text).collect()
}

#[tokio::test]
async fn workspace_instructions_are_injected_into_the_system_prompt() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    set(
        &world,
        &workspace.id,
        Workspace,
        "Always answer in Portuguese.",
    )
    .await;
    let prompt = system_prompt(&world, &alice(), &document).await;
    assert!(prompt.contains("Always answer in Portuguese."));
}

#[tokio::test]
async fn personal_instructions_layer_only_reaches_their_author() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    set(&world, &workspace.id, Personal, "Call me Captain.").await;
    assert!(
        system_prompt(&world, &alice(), &document)
            .await
            .contains("Call me Captain.")
    );
    assert!(
        !system_prompt(&world, &bob(), &document)
            .await
            .contains("Call me Captain.")
    );
}

#[tokio::test]
async fn only_editors_set_workspace_instructions() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let persona = &world.persona;
    for text in ["no can do", " "] {
        let result = persona
            .set_instructions(&carol(), &workspace.id, Workspace, text)
            .await;
        assert_fails!(result, NotAuthorized);
    }
}

#[tokio::test]
async fn only_editors_clear_workspace_instructions() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    set(&world, &workspace.id, Workspace, "keep").await;
    let result = world
        .persona
        .clear_instructions(&carol(), &workspace.id, Workspace)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn remember_tool_saves_and_a_later_run_recalls_it() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    let note = json!({"note": "The team deploys on Coolify."});
    world.llm.script([uses("remember", note), says("Noted.")]);
    let instruction = question("remember our stack");
    world
        .agent
        .ask(&alice(), &document.id, &instruction)
        .await
        .unwrap();
    assert_eq!(
        memories(&world, &workspace.id).await,
        ["The team deploys on Coolify."]
    );
    assert!(
        system_prompt(&world, &alice(), &document)
            .await
            .contains("Coolify")
    );
}

#[tokio::test]
async fn memory_is_tenant_and_workspace_scoped() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world
        .persona
        .add_memory(&alice(), &workspace.id, "acme recipe")
        .await
        .unwrap();
    let result = world
        .persona
        .list_memories(&caller("mallory", "globex"), &workspace.id)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn deleted_memory_is_no_longer_injected() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    let (persona, text) = (&world.persona, "Widgets ship on Fridays.");
    let memory = persona
        .add_memory(&alice(), &workspace.id, text)
        .await
        .unwrap();
    assert!(
        system_prompt(&world, &alice(), &document)
            .await
            .contains(text)
    );
    persona
        .delete_memory(&alice(), &workspace.id, &memory.id)
        .await
        .unwrap();
    assert!(
        !system_prompt(&world, &alice(), &document)
            .await
            .contains(text)
    );
}

#[tokio::test]
async fn secret_looking_memory_is_rejected() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let result = world
        .persona
        .add_memory(&alice(), &workspace.id, SECRET)
        .await;
    assert_fails!(result, ValidationFailed);
    assert!(memories(&world, &workspace.id).await.is_empty());
}

#[tokio::test]
async fn non_member_does_not_get_persona_injected() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    set(&world, &workspace.id, Workspace, "secret house style").await;
    let stranger = caller("stranger", "acme");
    let context = world
        .persona
        .build_context(&stranger, &workspace.id, "hi")
        .await;
    assert_eq!(context.unwrap(), "");
}

async fn roundtrip(scope: InstructionScope) {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    assert_eq!(get(&world, &id, scope).await, None);
    set(&world, &id, scope, " Be brief. ").await;
    assert_eq!(get(&world, &id, scope).await.as_deref(), Some("Be brief."));
    let other = if scope == Personal {
        Workspace
    } else {
        Personal
    };
    assert_eq!(get(&world, &id, other).await, None);
    world
        .persona
        .clear_instructions(&alice(), &id, scope)
        .await
        .unwrap();
    assert_eq!(get(&world, &id, scope).await, None);
}

#[tokio::test]
async fn workspace_instructions_roundtrip_and_clear() {
    roundtrip(Workspace).await;
}

#[tokio::test]
async fn personal_instructions_roundtrip_and_clear() {
    roundtrip(Personal).await;
}

#[tokio::test]
async fn viewer_may_set_their_own_personal_instructions() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let (persona, id) = (&world.persona, &workspace.id);
    persona
        .set_instructions(&carol(), id, Personal, "mine")
        .await
        .unwrap();
    let stored = persona.instructions(&carol(), id, Personal).await.unwrap();
    assert_eq!(stored.as_deref(), Some("mine"));
}

#[tokio::test]
async fn non_member_cannot_read_instructions() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let stranger = caller("stranger", "acme");
    for scope in [Workspace, Personal] {
        let result = world.persona.instructions(&stranger, &id, scope).await;
        assert_fails!(result, NotAuthorized);
    }
}

#[tokio::test]
async fn setting_blank_instructions_clears_the_record() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    set(&world, &id, Workspace, "old").await;
    set(&world, &id, Workspace, "   ").await;
    assert_eq!(get(&world, &id, Workspace).await, None);
}

#[tokio::test]
async fn updating_instructions_keeps_the_record_id() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let tenant = alice().tenant_id;
    set(&world, &id, Workspace, "v1").await;
    let first = world
        .instruction_rows
        .get(&tenant, &id, None)
        .await
        .unwrap()
        .unwrap();
    set(&world, &id, Workspace, "v2").await;
    let second = world
        .instruction_rows
        .get(&tenant, &id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(second.instructions, "v2");
}

#[tokio::test]
async fn add_memory_rejects_blank_text() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    assert_fails!(
        world.persona.add_memory(&alice(), &id, "   ").await,
        ValidationFailed
    );
}

#[tokio::test]
async fn update_memory_replaces_text_and_keeps_provenance() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let memory = world
        .persona
        .add_memory(&alice(), &id, "old fact")
        .await
        .unwrap();
    world.clock.tick(1);
    let updated = world
        .persona
        .update_memory(&alice(), &id, &memory.id, "new fact")
        .await
        .unwrap();
    assert_eq!(
        (&updated.id, &updated.created_by),
        (&memory.id, &memory.created_by)
    );
    assert_eq!(updated.created_at, memory.created_at);
    assert!(updated.updated_at > memory.updated_at);
    assert_eq!(memories(&world, &id).await, ["new fact"]);
}

#[tokio::test]
async fn update_memory_rejects_blank_and_secret_text() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let memory = world
        .persona
        .add_memory(&alice(), &id, "fine")
        .await
        .unwrap();
    for text in ["  ", SECRET] {
        let result = world
            .persona
            .update_memory(&alice(), &id, &memory.id, text)
            .await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn update_unknown_memory_fails() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let result = world
        .persona
        .update_memory(&alice(), &id, &"ghost".into(), "text")
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn memory_cannot_be_reached_through_another_workspace() {
    let world = World::default();
    let (a, b) = (world.workspace("A").await.id, world.workspace("B").await.id);
    let persona = &world.persona;
    let memory = persona.add_memory(&alice(), &a, "a-fact").await.unwrap();
    let updated = persona
        .update_memory(&alice(), &b, &memory.id, "hijack")
        .await;
    assert_fails!(updated, ValidationFailed);
    let deleted = persona.delete_memory(&alice(), &b, &memory.id).await;
    assert_fails!(deleted, ValidationFailed);
}

#[tokio::test]
async fn author_may_delete_their_own_memory_even_as_viewer() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let persona = &world.persona;
    let memory = persona
        .add_memory(&bob(), &workspace.id, "bob's note")
        .await
        .unwrap();
    world.join(&workspace, &bob(), Role::Viewer).await;
    persona
        .delete_memory(&bob(), &workspace.id, &memory.id)
        .await
        .unwrap();
    assert!(memories(&world, &workspace.id).await.is_empty());
}

#[tokio::test]
async fn viewer_cannot_delete_someone_elses_memory() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let persona = &world.persona;
    let memory = persona
        .add_memory(&alice(), &workspace.id, "alice's note")
        .await
        .unwrap();
    world.join(&workspace, &carol(), Role::Viewer).await;
    let result = persona
        .delete_memory(&carol(), &workspace.id, &memory.id)
        .await;
    assert_fails!(result, NotAuthorized);
    assert_eq!(memories(&world, &workspace.id).await, ["alice's note"]);
}

#[tokio::test]
async fn viewer_cannot_add_memories() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let result = world
        .persona
        .add_memory(&carol(), &workspace.id, "sneaky")
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn build_context_is_empty_without_persona_data() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    assert_eq!(context(&world, &id).await, "");
}

#[tokio::test]
async fn build_context_clips_long_workspace_instructions() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    set(&world, &id, Workspace, &"style ".repeat(1000)).await;
    let context = context(&world, &id).await;
    assert!(context.starts_with("\n\n## Workspace instructions"));
    let body = context.split_once("follow these)\n").unwrap().1;
    assert!(body.ends_with('…') && body.chars().count() <= 4000);
}

#[tokio::test]
async fn build_context_includes_personal_layer_header() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    set(&world, &id, Personal, "Address me as Captain.").await;
    let expected = "\n\n## The current user's personal instructions\nAddress me as Captain.";
    assert_eq!(context(&world, &id).await, expected);
}

#[tokio::test]
async fn memory_over_the_char_budget_is_not_injected() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let text = "important word ".repeat(200);
    world
        .persona
        .add_memory(&alice(), &id, &text)
        .await
        .unwrap();
    assert_eq!(context(&world, &id).await, "");
}

#[tokio::test]
async fn memories_within_budget_are_listed_newest_first() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    for text in ["first fact", "second\nfact"] {
        world.persona.add_memory(&alice(), &id, text).await.unwrap();
        world.clock.tick(1);
    }
    let context = context(&world, &id).await;
    assert!(context.starts_with("\n\n## Remembered facts about this workspace"));
    assert!(context.ends_with("\n- second fact\n- first fact"));
}

#[tokio::test]
async fn an_old_memory_is_recalled_when_it_matches_the_question() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let persona = &world.persona;
    persona
        .add_memory(&alice(), &id, "Widgets are blue")
        .await
        .unwrap();
    for number in 0..10 {
        world.clock.tick(1);
        persona
            .add_memory(&alice(), &id, &format!("fact {number}"))
            .await
            .unwrap();
    }
    assert!(!context(&world, &id).await.contains("Widgets"));
    let asked = persona
        .build_context(&alice(), &id, "colour of WIDGETS?")
        .await
        .unwrap();
    assert!(asked.contains("Widgets are blue"));
}

/// Regression: a missing answer about writing was taken for a denial.
#[tokio::test]
async fn deleting_a_memory_is_not_denied_without_an_answer() {
    let world = World::over_the_graph();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let (persona, id) = (&world.persona, &workspace.id);
    let theirs = persona.add_memory(&alice(), id, "one").await.unwrap().id;
    let own = persona.add_memory(&bob(), id, "two").await.unwrap().id;
    world.stop_answering(&[Permission::Write]);
    let deleted = persona.delete_memory(&bob(), id, &theirs).await;
    assert_fails!(deleted, UpstreamUnavailable);
    persona.delete_memory(&bob(), id, &own).await.unwrap();
    world.stop_answering(&[]);
    persona.delete_memory(&bob(), id, &theirs).await.unwrap();
}
