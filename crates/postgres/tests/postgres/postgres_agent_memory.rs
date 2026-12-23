use crate::support::*;
use chrono::{TimeZone, Utc};
use cyberarche_application::ports::agent_memory::{
    AgentMemoryRepository, CustomInstructionsRepository, search_tokens,
};
use cyberarche_domain::agent_persona::{AgentMemory, CustomInstructions};
use cyberarche_domain::ids::UserId;
use cyberarche_postgres::{PostgresAgentMemories, PostgresCustomInstructions};

#[test]
fn tokens_lowercases_strips_punctuation_and_dedupes() {
    let tokens = search_tokens("Dark-Mode, dark mode! DARK");
    assert_eq!(tokens, ["darkmode", "dark", "mode"]);
}

#[test]
fn tokens_drops_short_tokens() {
    assert_eq!(search_tokens("of a :: the API"), ["the", "api"]);
}

#[test]
fn tokens_empty_query_yields_nothing() {
    assert!(search_tokens("").is_empty());
    assert!(search_tokens("  a b !! ").is_empty());
}

// Custom instructions

fn instructions(id: &str, user: Option<UserId>, text: &str) -> CustomInstructions {
    CustomInstructions {
        id: id.into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        user_id: user,
        instructions: text.into(),
        updated_by: alice(),
        updated_at: now(),
    }
}

async fn custom_instructions() -> Option<(TestDatabase, PostgresCustomInstructions)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresCustomInstructions(db.clone());
    Some((db, repository))
}

#[tokio::test]
async fn instructions_get_maps_workspace_layer_row() {
    let Some((_db, repository)) = custom_instructions().await else {
        return;
    };
    let shared = instructions("ci-1", None, "Be terse.");
    repository.upsert(&shared).await.unwrap();
    repository
        .upsert(&instructions("ci-2", Some(bob()), "Mine."))
        .await
        .unwrap();
    assert_eq!(
        repository.get(&acme(), &ws_1(), None).await.unwrap(),
        Some(shared)
    );
}

#[tokio::test]
async fn instructions_get_maps_personal_layer_user_id() {
    let Some((_db, repository)) = custom_instructions().await else {
        return;
    };
    let personal = instructions("ci-1", Some(bob()), "Mine.");
    repository.upsert(&personal).await.unwrap();
    let found = repository
        .get(&acme(), &ws_1(), Some(&bob()))
        .await
        .unwrap();
    assert_eq!(found, Some(personal));
    assert_eq!(
        repository
            .get(&acme(), &ws_1(), Some(&carol()))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn instructions_get_returns_none_when_missing() {
    let Some((_db, repository)) = custom_instructions().await else {
        return;
    };
    assert_eq!(repository.get(&acme(), &ws_1(), None).await.unwrap(), None);
}

#[tokio::test]
async fn instructions_upsert_passes_all_fields() {
    let Some((db, repository)) = custom_instructions().await else {
        return;
    };
    let record = instructions("ci-1", Some(bob()), "Be terse.");
    repository.upsert(&record).await.unwrap();
    let stored = "SELECT concat_ws('|', id, tenant_id, workspace_id, user_id, instructions,
                      updated_by) FROM agent_custom_instructions";
    assert_eq!(db.text(stored).await, "ci-1|acme|ws-1|bob|Be terse.|alice");
}

/// The Python adapter relied on `ON CONFLICT`, which never matches a NULL user:
/// saving the shared instructions a second time failed.
#[tokio::test]
async fn saving_again_replaces_the_instructions_of_each_layer() {
    let Some((db, repository)) = custom_instructions().await else {
        return;
    };
    for user in [None, Some(bob())] {
        let id = format!("ci-{user:?}");
        repository
            .upsert(&instructions(&id, user.clone(), "old"))
            .await
            .unwrap();
        let mut changed = instructions(&id, user.clone(), "new");
        changed.updated_at = minutes_later(1);
        repository.upsert(&changed).await.unwrap();
        let found = repository
            .get(&acme(), &ws_1(), user.as_ref())
            .await
            .unwrap();
        assert_eq!(found, Some(changed));
    }
    let count = "SELECT count(*)::text FROM agent_custom_instructions";
    assert_eq!(db.text(count).await, "2");
}

#[tokio::test]
async fn first_saves_at_the_same_time_leave_one_row() {
    let Some((db, repository)) = custom_instructions().await else {
        return;
    };
    for user in [None, Some(bob())] {
        let first = instructions(&format!("a-{user:?}"), user.clone(), "a");
        let second = instructions(&format!("b-{user:?}"), user, "b");
        let (first, second) = tokio::join!(repository.upsert(&first), repository.upsert(&second));
        first.unwrap();
        second.unwrap();
    }
    let count = "SELECT count(*)::text FROM agent_custom_instructions";
    assert_eq!(db.text(count).await, "2");
}

#[tokio::test]
async fn instructions_clear_deletes_by_scope() {
    let Some((_db, repository)) = custom_instructions().await else {
        return;
    };
    repository
        .upsert(&instructions("ci-1", None, "Shared."))
        .await
        .unwrap();
    let personal = instructions("ci-2", Some(bob()), "Mine.");
    repository.upsert(&personal).await.unwrap();
    repository.clear(&acme(), &ws_1(), None).await.unwrap();
    assert_eq!(repository.get(&acme(), &ws_1(), None).await.unwrap(), None);
    let left = repository
        .get(&acme(), &ws_1(), Some(&bob()))
        .await
        .unwrap();
    assert_eq!(left, Some(personal));
}

// Memories

fn memory(id: &str, text: &str, minutes: i64) -> AgentMemory {
    AgentMemory {
        id: id.into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        text: text.into(),
        created_by: alice(),
        created_at: minutes_later(minutes),
        updated_at: minutes_later(minutes),
    }
}

fn dark() -> AgentMemory {
    memory("mem-1", "Prefers dark mode", 0)
}

fn uv() -> AgentMemory {
    memory("mem-2", "Uses uv", 1)
}

async fn memories() -> Option<(TestDatabase, PostgresAgentMemories)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresAgentMemories(db.clone());
    for memory in [dark(), uv()] {
        repository.add(&memory).await.unwrap();
    }
    Some((db, repository))
}

#[tokio::test]
async fn memory_add_passes_all_fields() {
    let Some((db, _)) = memories().await else {
        return;
    };
    let stored = "SELECT concat_ws('|', id, tenant_id, workspace_id, text, created_by)
                  FROM agent_memories WHERE id = 'mem-1'";
    assert_eq!(
        db.text(stored).await,
        "mem-1|acme|ws-1|Prefers dark mode|alice"
    );
}

#[tokio::test]
async fn memory_list_for_workspace_maps_rows() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    let listed = repository
        .list_for_workspace(&acme(), &ws_1())
        .await
        .unwrap();
    assert_eq!(listed, [uv(), dark()]);
    assert!(
        repository
            .list_for_workspace(&globex(), &ws_1())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn memory_recent_passes_limit() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    assert_eq!(
        repository.recent(&acme(), &ws_1(), 1).await.unwrap(),
        [uv()]
    );
    assert_eq!(
        repository.recent(&acme(), &ws_1(), 5).await.unwrap().len(),
        2
    );
}

/// A limit cannot be negative here; zero and huge ones are the edge cases.
#[tokio::test]
async fn memory_recent_clamps_negative_limit_to_zero() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    assert!(
        repository
            .recent(&acme(), &ws_1(), 0)
            .await
            .unwrap()
            .is_empty()
    );
    let all = repository
        .recent(&acme(), &ws_1(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn memory_relevant_builds_one_ilike_per_token() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    let relevant = async |query: &str| {
        let found = repository.relevant(&acme(), &ws_1(), query, 10).await;
        found.unwrap()
    };
    assert_eq!(relevant("Dark MODE dark!").await, [dark()]);
    assert_eq!(relevant("uses of darkness").await, [uv()]);
    assert_eq!(relevant("prefers what it uses").await, [uv(), dark()]);
    assert!(relevant("light").await.is_empty());
}

#[tokio::test]
async fn memory_relevant_clamps_negative_limit_to_zero() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    assert!(
        repository
            .relevant(&acme(), &ws_1(), "dark", 0)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn memory_relevant_without_usable_tokens_skips_the_query() {
    let Some((db, repository)) = memories().await else {
        return;
    };
    db.close().await; // A query would fail now.
    for query in ["a b !", ""] {
        let found = repository.relevant(&acme(), &ws_1(), query, 10).await;
        assert!(found.unwrap().is_empty());
    }
}

#[tokio::test]
async fn memory_get_maps_row() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    let id = "mem-1".into();
    assert_eq!(repository.get(&acme(), &id).await.unwrap(), Some(dark()));
    assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
}

#[tokio::test]
async fn memory_get_returns_none_when_missing() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    assert_eq!(
        repository.get(&acme(), &"mem-404".into()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn memory_update_sets_text_and_updated_at() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    let mut updated = dark();
    updated.text = "Prefers light mode now".into();
    updated.updated_at = Utc.with_ymd_and_hms(2026, 2, 1, 0, 0, 0).unwrap();
    repository.update(&updated).await.unwrap();
    let found = repository.get(&acme(), &"mem-1".into()).await.unwrap();
    assert_eq!(found, Some(updated));
}

#[tokio::test]
async fn memory_delete_scopes_by_tenant() {
    let Some((_db, repository)) = memories().await else {
        return;
    };
    let id = "mem-1".into();
    repository.delete(&globex(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_some());
    repository.delete(&acme(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_none());
}
