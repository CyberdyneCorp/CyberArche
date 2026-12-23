use crate::agent::{last_sent, roles, says, seed, sent, turn};
use crate::world::*;

#[tokio::test]
async fn answer_uses_llm_text_and_sources_from_search() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Roadmap").await;
    seed(&world, &document, &["The launch is on March 3."]).await;
    world.llm.script([says("It launches March 3.")]);
    let answer = world
        .workspace_chat
        .ask(&alice(), &workspace.id, "launch", &[])
        .await
        .unwrap();
    assert_eq!(answer.text, "It launches March 3.");
    assert_eq!(answer.sources.len(), 1);
    assert_eq!(answer.sources[0].id, document.id);
    assert_eq!(answer.sources[0].title, "Roadmap");
}

#[tokio::test]
async fn grounding_block_is_in_the_prompt() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Specs").await;
    seed(&world, &document, &["The API returns JSON."]).await;
    world
        .workspace_chat
        .ask(&alice(), &workspace.id, "API", &[])
        .await
        .unwrap();
    assert!(sent(&world, 0)[0].1.contains("READ-ONLY"));
    let prompt = last_sent(&world, 0);
    for part in [
        "Workspace knowledge base:\n",
        "- Specs (id: ",
        "The API returns JSON.",
    ] {
        assert!(prompt.contains(part), "{prompt}");
    }
    assert!(world.llm.requests()[0].tools.is_empty());
}

#[tokio::test]
async fn membership_is_required() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let result = world
        .workspace_chat
        .ask(&bob_other_tenant(), &id, "anything", &[])
        .await;
    assert_fails!(result, NotAuthorized);
    assert!(world.llm.requests().is_empty());
}

#[tokio::test]
async fn no_knowledge_base_degrades_gracefully() {
    let world = World::default();
    world.rag.set_down(true);
    let (workspace, document) = world.shared_document("Doc").await;
    seed(&world, &document, &["Doc content here."]).await;
    world.llm.script([says("grounded answer")]);
    let answer = world
        .workspace_chat
        .ask(&alice(), &workspace.id, "content", &[])
        .await
        .unwrap();
    assert_eq!(answer.text, "grounded answer");
    let prompt = last_sent(&world, 0);
    assert!(!prompt.contains("Workspace knowledge base"));
    assert!(prompt.contains("Doc content here."));
}

#[tokio::test]
async fn history_is_passed_to_the_llm() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let history = [
        turn("user", "what happened first?"),
        turn("assistant", "the kickoff meeting"),
    ];
    world
        .workspace_chat
        .ask(&alice(), &id, "and after that?", &history)
        .await
        .unwrap();
    let sent = sent(&world, 0);
    assert_eq!(roles(&sent), ["system", "user", "assistant", "user"]);
    assert_eq!(
        (sent[1].1.as_str(), sent[2].1.as_str()),
        ("what happened first?", "the kickoff meeting")
    );
    assert!(sent[3].1.starts_with("and after that?\n\nGrounding:"));
}
