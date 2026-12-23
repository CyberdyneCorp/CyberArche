//! File extraction: PDF, Excel, CSV, Word, Markdown and plain text to blocks
//! (ai-agent, block-editor and document-import specs).

mod pdf;
mod pdf_layout;
mod sheet;
mod word;

use async_trait::async_trait;
use cyberarche_application::ports::extraction::{ExtractedTable, FileExtractor};
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::markdown_blocks::markdown_to_blocks;
use serde_json::{Value, json};
use std::path::Path;

/// Parses on the blocking pool, so a large file does not hold up requests.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileExtractor;

#[async_trait]
impl FileExtractor for LocalFileExtractor {
    async fn extract_blocks(&self, filename: &str, content: Vec<u8>) -> AppResult<Vec<Value>> {
        parse(filename, move |name| blocks(name, &content)).await
    }

    async fn extract_table(&self, filename: &str, content: Vec<u8>) -> AppResult<ExtractedTable> {
        parse(filename, move |name| table(name, &content)).await
    }
}

async fn parse<T: Send + 'static>(
    filename: &str,
    parser: impl FnOnce(&str) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let name = filename.to_owned();
    let parsed = tokio::task::spawn_blocking(move || parser(&name)).await;
    // Only a parser that panics on a malformed file ends the task early.
    parsed.unwrap_or_else(|_| Err(unreadable("file")))
}

fn blocks(filename: &str, content: &[u8]) -> AppResult<Vec<Value>> {
    match extension(filename).as_str() {
        "pdf" => Ok(paragraphs(&pdf::pages(content)?)),
        "csv" => Ok(table_block(sheet::csv_rows(content)?, filename)
            .into_iter()
            .collect()),
        "xlsx" | "xlsm" => sheet_blocks(filename, content),
        "md" | "markdown" => Ok(markdown_to_blocks(&text(content), &mut new_id)),
        "docx" => word::blocks(content),
        "txt" | "" => Ok(paragraphs(&[text(content)])),
        other => Err(AppError::validation(&format!(
            "unsupported file type: .{other}"
        ))),
    }
}

fn table(filename: &str, content: &[u8]) -> AppResult<ExtractedTable> {
    let rows = match extension(filename).as_str() {
        "csv" => sheet::csv_rows(content)?,
        "xlsx" | "xlsm" => sheet::first_sheet(content)?,
        other => {
            return Err(AppError::validation(&format!(
                "not a spreadsheet file: .{other}"
            )));
        }
    };
    let mut rows = rows.into_iter();
    Ok(ExtractedTable {
        header: rows.next().unwrap_or_default(),
        rows: rows.collect(),
    })
}

fn sheet_blocks(filename: &str, content: &[u8]) -> AppResult<Vec<Value>> {
    let mut blocks = Vec::new();
    for (title, rows) in sheet::sheets(content)? {
        if let Some(table) = table_block(rows, &format!("{filename}#{title}")) {
            blocks.push(block("heading", json!({"text": title, "level": 2})));
            blocks.push(table);
        }
    }
    Ok(blocks)
}

/// The first row becomes the header; no rows, no table.
fn table_block(rows: Vec<Vec<String>>, source: &str) -> Option<Value> {
    let mut rows = rows.into_iter();
    let header = rows.next()?;
    let body: Vec<_> = rows.collect();
    let data = json!({"header": header, "rows": body, "source": source});
    Some(block("table", data))
}

/// One paragraph for each stretch of text between blank lines.
fn paragraphs(texts: &[String]) -> Vec<Value> {
    let chunks = texts.iter().flat_map(|text| text.split("\n\n"));
    chunks
        .map(str::trim)
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| block("paragraph", json!({"text": chunk})))
        .collect()
}

fn block(kind: &str, data: Value) -> Value {
    json!({"id": new_id(), "type": kind, "data": data})
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn extension(filename: &str) -> String {
    let extension = Path::new(filename).extension().unwrap_or_default();
    extension.to_string_lossy().to_lowercase()
}

fn text(content: &[u8]) -> String {
    String::from_utf8_lossy(content).into_owned()
}

fn unreadable(what: &str) -> AppError {
    AppError::validation(&format!("could not read {what}"))
}
