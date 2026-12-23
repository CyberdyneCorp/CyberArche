use crate::world::*;
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::skills::SkillText;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::skills::{AgentSkill, expand, parse_variables};
use std::collections::HashMap;

fn text(name: &str, instruction: &str) -> SkillText {
    SkillText {
        name: name.to_owned(),
        instruction: instruction.to_owned(),
        description: " weekly ".to_owned(),
    }
}

async fn save(
    world: &World,
    caller: &CallerContext,
    workspace: &WorkspaceId,
    instruction: &str,
) -> AppResult<AgentSkill> {
    world
        .skills
        .save(caller, workspace, &text("Status", instruction))
        .await
}

async fn names(world: &World, workspace: &WorkspaceId) -> Vec<String> {
    let skills = world.skills.list(&alice(), workspace).await.unwrap();
    skills.into_iter().map(|skill| skill.name).collect()
}

fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    pairs.iter().map(owned).collect()
}

#[test]
fn parse_and_expand_variables() {
    let instruction = "Summarize {doc} for {audience}. Keep {literal} as-is.";
    let variables = parse_variables(instruction);
    assert_eq!(variables, ["doc", "audience", "literal"]);
    let values = values(&[("doc", "the plan"), ("audience", "execs")]);
    let expanded = expand(instruction, &variables[..2], &values);
    assert_eq!(
        expanded,
        "Summarize the plan for execs. Keep {literal} as-is."
    );
}

#[tokio::test]
async fn save_parses_variables_and_lists() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let skill = save(&world, &alice(), &id, "A status update for {audience}.")
        .await
        .unwrap();
    assert_eq!(skill.variables, ["audience"]);
    assert_eq!(names(&world, &id).await, ["Status"]);
}

#[tokio::test]
async fn instantiate_expands_into_instruction() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let skill = save(
        &world,
        &alice(),
        &id,
        "Rewrite for {audience} in {tone} tone.",
    )
    .await
    .unwrap();
    let values = values(&[("audience", "developers"), ("tone", "formal")]);
    let instruction = world
        .skills
        .instantiate(&alice(), &id, &skill.id, &values)
        .await;
    assert_eq!(
        instruction.unwrap(),
        "Rewrite for developers in formal tone."
    );
}

#[tokio::test]
async fn instantiate_with_no_values_blanks_declared_variables() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let skill = save(&world, &alice(), &id, "Rewrite for {audience}.")
        .await
        .unwrap();
    let instruction = world
        .skills
        .instantiate(&alice(), &id, &skill.id, &HashMap::new())
        .await;
    assert_eq!(instruction.unwrap(), "Rewrite for .");
}

#[tokio::test]
async fn skills_are_workspace_and_tenant_scoped() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    save(&world, &alice(), &id, "do a thing").await.unwrap();
    assert_fails!(
        world.skills.list(&caller("mallory", "globex"), &id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn only_editor_creates_and_owner_or_author_deletes() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let id = &workspace.id;
    world.join(&workspace, &carol(), Role::Viewer).await;
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_fails!(save(&world, &carol(), id, "y").await, NotAuthorized);
    let skill = save(&world, &alice(), id, "do it").await.unwrap();
    assert_fails!(
        world.skills.delete(&bob(), id, &skill.id).await,
        NotAuthorized
    );
    world.skills.delete(&alice(), id, &skill.id).await.unwrap();
    let own = save(&world, &bob(), id, "do it").await.unwrap();
    world.skills.delete(&bob(), id, &own.id).await.unwrap();
    assert!(names(&world, id).await.is_empty());
}

#[tokio::test]
async fn owner_deletes_another_authors_skill() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let skill = save(&world, &bob(), &workspace.id, "do it").await.unwrap();
    world
        .skills
        .delete(&alice(), &workspace.id, &skill.id)
        .await
        .unwrap();
    assert!(names(&world, &workspace.id).await.is_empty());
}

#[tokio::test]
async fn save_requires_name_and_instruction() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    for text in [text("  ", "x"), text("x", "  ")] {
        assert_fails!(
            world.skills.save(&alice(), &id, &text).await,
            ValidationFailed
        );
    }
}

#[tokio::test]
async fn save_strips_whitespace() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let skill = world
        .skills
        .save(&alice(), &id, &text("  Status  ", "  do it  "))
        .await
        .unwrap();
    let fields = [skill.name, skill.instruction, skill.description];
    assert_eq!(fields, ["Status", "do it", "weekly"]);
}

#[tokio::test]
async fn update_reparses_variables_and_preserves_authorship() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let original = save(&world, &alice(), &id, "Old {a}.").await.unwrap();
    let new = text("S2", "New {b} and {c}.");
    let updated = world
        .skills
        .update(&alice(), &id, &original.id, &new)
        .await
        .unwrap();
    assert_eq!(updated.variables, ["b", "c"]);
    assert_eq!(updated.id, original.id);
    assert_eq!(updated.created_by, original.created_by);
    assert_eq!(updated.created_at, original.created_at);
    assert_eq!(names(&world, &id).await, ["S2"]);
}

#[tokio::test]
async fn update_requires_name_and_instruction() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let skill = save(&world, &alice(), &id, "do it").await.unwrap();
    for text in [text("", "x"), text("x", " ")] {
        let result = world.skills.update(&alice(), &id, &skill.id, &text).await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn update_requires_editor() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let skill = save(&world, &alice(), &workspace.id, "do it")
        .await
        .unwrap();
    world.join(&workspace, &carol(), Role::Viewer).await;
    let new = text("x", "y");
    let result = world
        .skills
        .update(&carol(), &workspace.id, &skill.id, &new)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn missing_skill_is_not_found() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let (skills, missing) = (&world.skills, "missing".into());
    assert_fails!(
        skills
            .update(&alice(), &id, &missing, &text("x", "y"))
            .await,
        NotFound
    );
    assert_fails!(skills.delete(&alice(), &id, &missing).await, NotFound);
    let result = skills
        .instantiate(&alice(), &id, &missing, &HashMap::new())
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn skill_is_invisible_from_another_workspace() {
    let world = World::default();
    let (id, other) = (
        world.workspace("WS").await.id,
        world.workspace("Other").await.id,
    );
    let skill = save(&world, &alice(), &id, "do it").await.unwrap();
    let skills = &world.skills;
    let result = skills
        .instantiate(&alice(), &other, &skill.id, &HashMap::new())
        .await;
    assert_fails!(result, NotFound);
    let result = skills
        .update(&alice(), &other, &skill.id, &text("x", "y"))
        .await;
    assert_fails!(result, NotFound);
}
