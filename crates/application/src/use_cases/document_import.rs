//! Turns an uploaded file into private documents with editable blocks
//! (document-import spec).

use super::agent::AgentUseCases;
use super::collections::CollectionUseCases;
use super::documents::{CreateDocument, DocumentUseCases};
use crate::kernel::CallerContext;
use crate::ports::extraction::{ExtractedTable, FileExtractor};
use crate::ports::telemetry::IdGenerator;
use crate::{AppError, AppResult};
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{CollectionId, DocumentId, WorkspaceId};
use cyberarche_domain::pyvalue::parse_float;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Component, Path};
use std::sync::{Arc, LazyLock};
use zip::ZipArchive;

// A Notion export is a modest set of Markdown files.
const MAX_ENTRIES: usize = 2000;
const MAX_FILE_SIZE: u64 = 5 * 1024 * 1024;
/// Further rows of a sheet are ignored: each becomes a document.
const MAX_ROWS: usize = 1000;
const MAX_TITLE: usize = 200;

type Archive = ZipArchive<Cursor<Vec<u8>>>;

pub struct ImportUseCases {
    pub documents: Arc<DocumentUseCases>,
    pub agent: Arc<AgentUseCases>,
    pub extractor: Arc<dyn FileExtractor>,
    pub collections: Arc<CollectionUseCases>,
    pub ids: Arc<dyn IdGenerator>,
}

impl ImportUseCases {
    /// A `.zip` is a Notion export, a sheet becomes a collection embedded in a
    /// document, and any other file becomes one document.
    pub async fn import_upload(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        filename: &str,
        content: Vec<u8>,
    ) -> AppResult<Vec<Document>> {
        let extension = Path::new(filename).extension().unwrap_or_default();
        match extension.to_string_lossy().to_lowercase().as_str() {
            "zip" => self.import_notion_zip(caller, workspace, content).await,
            "csv" | "xlsx" | "xlsm" => {
                let imported = self.import_spreadsheet(caller, workspace, filename, content);
                Ok(vec![imported.await?])
            }
            _ => {
                let imported = self.import_file(caller, workspace, filename, content);
                Ok(vec![imported.await?])
            }
        }
    }

    pub async fn import_file(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        filename: &str,
        content: Vec<u8>,
    ) -> AppResult<Document> {
        let blocks = self.extractor.extract_blocks(filename, content).await?;
        let title = first_heading(&blocks).unwrap_or_else(|| stem(filename));
        self.create(caller, workspace, title, None, &blocks).await
    }

    /// The first column titles each row; the others become number or text
    /// properties.
    pub async fn import_spreadsheet(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        filename: &str,
        content: Vec<u8>,
    ) -> AppResult<Document> {
        let table = self.extractor.extract_table(filename, content).await?;
        let name = stem(filename);
        let created = self.collections.create(caller, workspace, &name).await?;
        let collection = self.add_columns(caller, created, &table).await?;
        self.add_rows(caller, &collection, &table).await?;
        let block = json!({
            "id": self.ids.new_id(),
            "type": "collection_view",
            "data": {
                "collection_id": collection.id,
                "view_id": collection.views.first().map(|view| &view.id),
            },
        });
        self.create(caller, workspace, name, None, &[block]).await
    }

    async fn add_columns(
        &self,
        caller: &CallerContext,
        mut collection: Collection,
        table: &ExtractedTable,
    ) -> AppResult<Collection> {
        for (column, name) in table.header.iter().enumerate().skip(1) {
            let name = if name.is_empty() { "Column" } else { name };
            let property = PropertyDef::new("", name, column_type(&table.rows, column));
            let id: CollectionId = collection.id;
            collection = self.collections.add_property(caller, &id, property).await?;
        }
        Ok(collection)
    }

    async fn add_rows(
        &self,
        caller: &CallerContext,
        collection: &Collection,
        table: &ExtractedTable,
    ) -> AppResult<()> {
        for row in table.rows.iter().take(MAX_ROWS) {
            let title = cell(row, 0);
            let created = self.collections.add_row(caller, &collection.id, title);
            let created = created.await?;
            let cells = collection.properties.iter().zip(row.iter().skip(1));
            let filled = cells.filter(|(_, value)| !value.is_empty());
            let values: Map<String, Value> = filled
                .map(|(property, value)| (property.id.clone(), json!(value)))
                .collect();
            if !values.is_empty() {
                let set = self
                    .collections
                    .set_row_values(caller, &created.id, &values);
                set.await?;
            }
        }
        Ok(())
    }

    /// One document for each `.md` entry, below documents for its folders.
    pub async fn import_notion_zip(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        content: Vec<u8>,
    ) -> AppResult<Vec<Document>> {
        let mut archive = ZipArchive::new(Cursor::new(content)).map_err(|_| unreadable())?;
        let mut tree = ImportedTree::default();
        for name in markdown_entries(&mut archive)? {
            let content = entry(&mut archive, &name)?;
            let path = Path::new(&name);
            let folder = path.parent().unwrap_or(Path::new(""));
            let parent = self.folder(caller, workspace, folder, &mut tree).await?;
            let blocks = self.extractor.extract_blocks(&name, content).await?;
            let title = notion_title(path);
            let created = self.create(caller, workspace, title, parent, &blocks);
            tree.created.push(created.await?);
        }
        Ok(tree.created)
    }

    /// The document that stands for `folder`; `None` for the root.
    async fn folder(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        folder: &Path,
        tree: &mut ImportedTree,
    ) -> AppResult<Option<DocumentId>> {
        let mut parent = None;
        let mut path = String::new();
        for part in folder.components() {
            let Component::Normal(name) = part else {
                continue;
            };
            path = format!("{path}/{}", name.to_string_lossy());
            if let Some(known) = tree.folders.get(&path) {
                parent = Some(known.clone());
                continue;
            }
            let title = notion_title(Path::new(name));
            let created = self.create(caller, workspace, title, parent, &[]).await?;
            tree.folders.insert(path.clone(), created.id.clone());
            parent = Some(created.id.clone());
            tree.created.push(created);
        }
        Ok(parent)
    }

    async fn create(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        title: String,
        parent_id: Option<DocumentId>,
        blocks: &[Value],
    ) -> AppResult<Document> {
        let new = CreateDocument {
            workspace_id: workspace.clone(),
            title,
            parent_id,
            teamspace_id: None,
            folder_id: None,
        };
        let document = self.documents.create(caller, new).await?;
        if !blocks.is_empty() {
            let applied = self.agent.apply_blocks(caller, &document.id, blocks);
            applied.await?;
        }
        Ok(document)
    }
}

#[derive(Default)]
struct ImportedTree {
    /// Parents come before their children.
    created: Vec<Document>,
    folders: HashMap<String, DocumentId>,
}

/// The names of the Markdown entries of acceptable size, sorted.
fn markdown_entries(archive: &mut Archive) -> AppResult<Vec<String>> {
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let file = archive.by_index_raw(index).map_err(|_| unreadable())?;
        if file.name().to_lowercase().ends_with(".md") && file.size() <= MAX_FILE_SIZE {
            names.push(file.name().to_owned());
        }
    }
    names.sort_unstable();
    names.truncate(MAX_ENTRIES);
    Ok(names)
}

fn entry(archive: &mut Archive, name: &str) -> AppResult<Vec<u8>> {
    let file = archive.by_name(name).map_err(|_| unreadable())?;
    let mut content = Vec::new();
    // The declared size may be false.
    let mut limited = file.take(MAX_FILE_SIZE);
    limited
        .read_to_end(&mut content)
        .map_err(|_| unreadable())?;
    Ok(content)
}

fn unreadable() -> AppError {
    AppError::validation("could not read zip archive")
}

fn first_heading(blocks: &[Value]) -> Option<String> {
    let headings = blocks.iter().filter(|block| block["type"] == "heading");
    let mut texts = headings.filter_map(|block| block["data"]["text"].as_str());
    let title = texts.find(|text| !text.trim().is_empty())?;
    Some(title.trim().chars().take(MAX_TITLE).collect())
}

fn stem(filename: &str) -> String {
    let stem = Path::new(filename).file_stem().unwrap_or_default();
    match stem.to_string_lossy() {
        stem if !stem.is_empty() => stem.into_owned(),
        _ if !filename.is_empty() => filename.to_owned(),
        _ => "Untitled".to_owned(),
    }
}

/// A file or folder name without its extension and Notion's page id.
fn notion_title(name: &Path) -> String {
    #[expect(clippy::unwrap_used, reason = "the pattern is a valid literal")]
    static PAGE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[0-9a-fA-F]{32}$").unwrap());
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    match PAGE_ID.replace(&stem, "").trim() {
        "" => "Untitled".to_owned(),
        title => title.to_owned(),
    }
}

fn cell(row: &[String], column: usize) -> &str {
    row.get(column).map_or("", String::as_str)
}

/// Number when the column has values and all are finite numbers.
fn column_type(rows: &[Vec<String>], column: usize) -> PropertyType {
    let mut values = rows
        .iter()
        .map(|row| cell(row, column))
        .filter(|value| !value.is_empty())
        .peekable();
    let is_number = |value: &str| parse_float(value).is_some_and(f64::is_finite);
    if values.peek().is_some() && values.all(is_number) {
        PropertyType::Number
    } else {
        PropertyType::Text
    }
}
