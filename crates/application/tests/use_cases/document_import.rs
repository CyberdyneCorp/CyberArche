use crate::world::*;
use cyberarche_domain::collections::{Collection, PropertyType};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{CollectionId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use zip::write::{SimpleFileOptions, ZipWriter};

const MARKDOWN: &str = "# Project Plan\n\nIntro paragraph.\n\n- milestone one\n- milestone two";
const PEOPLE: &str = "Name,Age,City,Rank\nAlice,30,NYC,1\nBob,25,LA,top\n";
const STOCK: &[u8] = include_bytes!("../../../extraction/tests/fixtures/stock.xlsx");
const BLANK_PDF: &str = "%PDF-1.4\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n\
    2 0 obj\n<</Type/Pages/Kids[3 0 R]/Count 1>>\nendobj\n\
    3 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Resources<<>>>>\nendobj\n";

/// A one-page PDF without text.
fn blank_pdf() -> Vec<u8> {
    let at = |object: &str| BLANK_PDF.find(object).unwrap();
    let offsets = ["1 0 obj", "2 0 obj", "3 0 obj"].map(at);
    let entries = offsets
        .map(|offset| format!("{offset:010} 00000 n \n"))
        .concat();
    let table = format!("xref\n0 4\n0000000000 65535 f \n{entries}");
    let trailer = format!(
        "trailer<</Size 4/Root 1 0 R>>\nstartxref\n{}\n%%EOF",
        BLANK_PDF.len()
    );
    format!("{BLANK_PDF}{table}{trailer}").into_bytes()
}

fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(text.as_bytes()).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

async fn upload(
    world: &World,
    workspace: &WorkspaceId,
    name: &str,
    content: impl Into<Vec<u8>>,
) -> Vec<Document> {
    let import = &world.document_import;
    import
        .import_upload(&alice(), workspace, name, content.into())
        .await
        .unwrap()
}

fn kinds(blocks: &[Value]) -> Vec<&str> {
    blocks
        .iter()
        .map(|block| block["type"].as_str().unwrap())
        .collect()
}

/// The embedded collection of a sheet's document, and its rows.
async fn sheet(
    world: &World,
    name: &str,
    content: impl Into<Vec<u8>>,
) -> (Document, Collection, Vec<Document>) {
    let workspace = world.workspace("Docs").await.id;
    let import = &world.document_import;
    let imported = import
        .import_spreadsheet(&alice(), &workspace, name, content.into())
        .await;
    let document = imported.unwrap();
    let blocks = world.blocks(&document).await;
    assert_eq!(kinds(&blocks), ["collection_view"]);
    let data = &blocks[0]["data"];
    let id = CollectionId::from(data["collection_id"].as_str().unwrap());
    let collection = world.collections.get(&alice(), &id).await.unwrap();
    assert_eq!(data["view_id"], json!(collection.views[0].id));
    let view = &collection.views[0].id;
    let rows = world
        .collections
        .query_view(&alice(), &id, view)
        .await
        .unwrap()
        .rows;
    (document, collection, rows)
}

fn titles(documents: &[Document]) -> Vec<&str> {
    documents
        .iter()
        .map(|document| document.title.as_str())
        .collect()
}

#[tokio::test]
async fn import_file_creates_private_document_titled_from_first_heading() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let import = &world.document_import;
    let document = import
        .import_file(&alice(), &id, "plan.md", MARKDOWN.into())
        .await
        .unwrap();
    assert_eq!(document.title, "Project Plan");
    assert_eq!(
        (&document.teamspace_id, &document.parent_id),
        (&None, &None)
    );
    let expected = ["heading", "paragraph", "bulleted_list", "bulleted_list"];
    assert_eq!(kinds(&world.blocks(&document).await), expected);
}

#[tokio::test]
async fn import_file_falls_back_to_filename_stem_when_no_heading() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let documents = upload(
        &world,
        &id,
        "meeting-notes.md",
        "Just some prose, no heading.",
    )
    .await;
    assert_eq!(documents[0].title, "meeting-notes");
}

#[tokio::test]
async fn viewer_without_edit_access_is_refused_and_no_document_created() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let (import, id) = (&world.document_import, &workspace.id);
    let result = import
        .import_file(&carol(), id, "plan.md", MARKDOWN.into())
        .await;
    assert_fails!(result, NotAuthorized);
    assert!(
        world
            .documents
            .children(&carol(), id, None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn import_notion_zip_nests_documents_and_strips_ids() {
    const ID: &str = "0123456789abcdef0123456789abcdef";
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let page = format!("Area {ID}/Team {ID}/Page {ID}.md");
    let top = format!("Area {ID}/Top {ID}.md");
    let content = zipped(&[
        (&page, "# Page\n\nBody."),
        (&top, "# Top\n\nText."),
        ("README.txt", "ignored, not markdown"),
    ]);
    let documents = upload(&world, &id, "Export.ZIP", content).await;
    assert_eq!(titles(&documents), ["Area", "Team", "Page", "Top"]);
    let [area, team, page, top] = documents.as_slice() else {
        panic!("four documents")
    };
    assert_eq!(area.parent_id, None);
    assert_eq!(team.parent_id.as_ref(), Some(&area.id));
    assert_eq!(page.parent_id.as_ref(), Some(&team.id));
    assert_eq!(top.parent_id.as_ref(), Some(&area.id));
    assert_eq!(kinds(&world.blocks(page).await), ["heading", "paragraph"]);
}

#[tokio::test]
async fn oversized_zip_entries_are_skipped() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let huge = "x".repeat(5 * 1024 * 1024 + 1);
    let content = zipped(&[("big.md", &huge), ("small.md", "text")]);
    assert_eq!(
        titles(&upload(&world, &id, "a.zip", content).await),
        ["small"]
    );
}

#[tokio::test]
async fn a_corrupt_zip_is_rejected() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let import = &world.document_import;
    let result = import
        .import_upload(&alice(), &id, "a.zip", b"not a zip".to_vec())
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn import_upload_dispatches_zip_vs_single_file() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let single = upload(&world, &id, "plan.md", MARKDOWN).await;
    assert_eq!(titles(&single), ["Project Plan"]);
    let content = zipped(&[("Note.md", "# Note\n\nHi.")]);
    assert_eq!(
        titles(&upload(&world, &id, "export.zip", content).await),
        ["Note"]
    );
}

#[tokio::test]
async fn import_spreadsheet_builds_collection_with_typed_properties() {
    let world = World::default();
    let (document, collection, rows) = sheet(&world, "people.csv", PEOPLE).await;
    assert_eq!(document.title, "people");
    assert_eq!(
        (&document.teamspace_id, &document.parent_id),
        (&None, &None)
    );
    assert_eq!(collection.name, "people");
    let properties: Vec<_> = collection
        .properties
        .iter()
        .map(|p| (p.name.as_str(), p.kind))
        .collect();
    let expected = [
        ("Age", PropertyType::Number),
        ("City", PropertyType::Text),
        ("Rank", PropertyType::Text),
    ];
    assert_eq!(properties, expected);
    let row = |title: &str| rows.iter().find(|row| row.title == title).unwrap();
    assert_eq!(rows.len(), 2);
    let [age, city, rank] = [0, 1, 2].map(|i| &collection.properties[i].id);
    assert_eq!(row("Alice").properties[age].as_f64(), Some(30.0));
    assert_eq!(row("Alice").properties[city], "NYC");
    assert_eq!(row("Bob").properties[age].as_f64(), Some(25.0));
    assert_eq!(row("Bob").properties[rank], "top");
}

#[tokio::test]
async fn import_spreadsheet_xlsx_first_column_is_title() {
    let world = World::default();
    let (_, collection, rows) = sheet(&world, "stock.xlsx", STOCK).await;
    assert_eq!(collection.properties.len(), 1);
    let quantity = &collection.properties[0];
    assert_eq!(
        (quantity.name.as_str(), quantity.kind),
        ("Qty", PropertyType::Number)
    );
    assert_eq!(titles(&rows), ["Widget"]);
    assert_eq!(rows[0].properties[&quantity.id].as_f64(), Some(3.0));
}

#[tokio::test]
async fn import_spreadsheet_empty_sheet_creates_empty_collection() {
    let world = World::default();
    let (_, collection, rows) = sheet(&world, "blank.csv", "").await;
    assert_eq!(collection.name, "blank");
    assert!(collection.properties.is_empty() && rows.is_empty());
}

#[tokio::test]
async fn import_spreadsheet_single_column_yields_titles_only() {
    let world = World::default();
    let (_, collection, rows) = sheet(&world, "fruit.csv", "Fruit\nApple\nPear\n").await;
    assert!(collection.properties.is_empty());
    let mut titles = titles(&rows);
    titles.sort_unstable();
    assert_eq!(titles, ["Apple", "Pear"]);
}

#[tokio::test]
async fn columns_with_non_finite_numbers_stay_text() {
    let world = World::default();
    let (_, collection, rows) = sheet(&world, "a.csv", "Name,Ratio,\nx,nan,1\ny,,\n").await;
    let kinds: Vec<_> = collection
        .properties
        .iter()
        .map(|p| (p.name.as_str(), p.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("Ratio", PropertyType::Text),
            ("Column", PropertyType::Number)
        ]
    );
    assert_eq!(rows.len(), 2);
}

#[tokio::test]
async fn import_spreadsheet_requires_edit_access() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let (import, id) = (&world.document_import, &workspace.id);
    let result = import
        .import_spreadsheet(&carol(), id, "people.csv", PEOPLE.into())
        .await;
    assert_fails!(result, NotAuthorized);
    assert!(
        world
            .collections
            .list(&alice(), id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn import_file_pdf_creates_a_document() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    let import = &world.document_import;
    let document = import
        .import_file(&alice(), &id, "report.pdf", blank_pdf())
        .await
        .unwrap();
    assert_eq!(
        (document.title.as_str(), &document.teamspace_id),
        ("report", &None)
    );
}

#[tokio::test]
async fn import_upload_dispatches_spreadsheet_pdf_and_file() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    for (name, content) in [("people.csv", PEOPLE.as_bytes()), ("stock.XLSX", STOCK)] {
        let documents = upload(&world, &id, name, content).await;
        assert_eq!(documents.len(), 1);
        assert_eq!(
            kinds(&world.blocks(&documents[0]).await),
            ["collection_view"]
        );
    }
    assert_eq!(
        titles(&upload(&world, &id, "report.pdf", blank_pdf()).await),
        ["report"]
    );
    assert_eq!(
        titles(&upload(&world, &id, "plan.md", MARKDOWN).await),
        ["Project Plan"]
    );
}
