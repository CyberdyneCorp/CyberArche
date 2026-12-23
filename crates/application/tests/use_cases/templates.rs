use crate::world::*;

#[tokio::test]
async fn save_and_instantiate_template() {
    let world = World::default();
    let (workspace, source) = world.shared_document("Meeting notes").await;
    let blocks = [paragraph("b1", "Agenda"), paragraph("b2", "Action items")];
    world.add_blocks(&source, &blocks).await;
    let templates = &world.templates;
    let saved = templates
        .save_from_document(&alice(), &workspace.id, "Standup", &source.id)
        .await;
    let template = saved.unwrap();
    assert_eq!(template.name, "Standup");
    assert_eq!(block_texts(&template.content), ["Agenda", "Action items"]);
    let listed = templates.list(&alice(), &workspace.id).await.unwrap();
    assert_eq!(listed, std::slice::from_ref(&template));

    let teamspace = source.teamspace_id.clone();
    let title = "Today's standup";
    let created = templates
        .instantiate(&alice(), &workspace.id, &template.id, title, teamspace)
        .await;
    let document = created.unwrap();
    assert_ne!(document.id, source.id);
    assert_eq!(document.title, title);
    let copied = world.blocks(&document).await;
    assert_eq!(block_texts(&copied), ["Agenda", "Action items"]);
    assert!(
        block_ids(&copied)
            .iter()
            .all(|id| !["b1", "b2"].contains(id))
    );
}

#[tokio::test]
async fn delete_template() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Doc").await;
    let templates = &world.templates;
    let saved = templates
        .save_from_document(&alice(), &workspace.id, "T", &document.id)
        .await;
    let template = saved.unwrap();
    assert_fails!(templates.delete(&bob(), &template.id).await, NotAuthorized);
    templates.delete(&alice(), &template.id).await.unwrap();
    assert!(
        templates
            .list(&alice(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_fails!(templates.delete(&alice(), &template.id).await, NotFound);
}
