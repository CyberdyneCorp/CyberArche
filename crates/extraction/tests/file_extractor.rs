//! Word, Excel, CSV, Markdown and text files, checked against what the Python
//! extractor read from the same files (`scripts/parity/extraction_fixtures.py`).
#![allow(clippy::unwrap_used)]

use cyberarche_application::ports::extraction::{ExtractedTable, FileExtractor};
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::DomainError;
use cyberarche_extraction::LocalFileExtractor;
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use std::path::Path;
use zip::write::{SimpleFileOptions, ZipWriter};

fn fixture(name: &str) -> Vec<u8> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::read(folder.join(name)).unwrap()
}

async fn blocks(name: &str, content: impl Into<Vec<u8>>) -> AppResult<Vec<Value>> {
    LocalFileExtractor
        .extract_blocks(name, content.into())
        .await
}

async fn table(name: &str, content: impl Into<Vec<u8>>) -> AppResult<ExtractedTable> {
    LocalFileExtractor.extract_table(name, content.into()).await
}

fn kinds(blocks: &[Value]) -> Vec<&str> {
    blocks.iter().map(|b| b["type"].as_str().unwrap()).collect()
}

fn is_rejected<T>(result: AppResult<T>) -> bool {
    matches!(
        result,
        Err(AppError::Domain(DomainError::ValidationFailed(_)))
    )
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

#[tokio::test]
async fn files_are_read_as_python_reads_them() {
    let expected: Value = serde_json::from_slice(&fixture("expected.json")).unwrap();
    for (name, expected) in expected.as_object().unwrap() {
        let read = blocks(name, fixture(name)).await.unwrap();
        let read: Vec<_> = read.iter().map(|b| json!([b["type"], b["data"]])).collect();
        assert_eq!(json!(read), expected["blocks"], "{name}");
        if let Some(expected) = expected.get("table") {
            let read = table(name, fixture(name)).await.unwrap();
            assert_eq!(json!([read.header, read.rows]), *expected, "{name}");
        }
    }
}

#[tokio::test]
async fn markdown_yields_structured_blocks_not_flat_paragraphs() {
    let text = "# Title\n\nIntro.\n\n- one\n- two\n\n```py\nx = 1\n```";
    let blocks = blocks("notes.md", text).await.unwrap();
    let expected = [
        "heading",
        "paragraph",
        "bulleted_list",
        "bulleted_list",
        "code",
    ];
    assert_eq!(kinds(&blocks), expected);
    assert_eq!(blocks[0]["data"], json!({"text": "Title", "level": 1}));
    assert!(blocks.iter().all(|b| b["id"].as_str().unwrap().len() == 32));
}

#[tokio::test]
async fn markdown_extension_variant_is_also_structured() {
    let blocks = blocks("a.markdown", "## Sub").await.unwrap();
    assert_eq!(blocks[0]["type"], "heading");
    assert_eq!(blocks[0]["data"]["level"], 2);
}

#[tokio::test]
async fn plain_text_stays_flat_paragraphs() {
    let blocks = blocks("a.txt", "# not a heading").await.unwrap();
    assert_eq!(kinds(&blocks), ["paragraph"]);
    assert_eq!(blocks[0]["data"]["text"], "# not a heading");
}

#[tokio::test]
async fn docx_maps_headings_lists_quote_and_paragraphs_by_style() {
    let blocks = blocks("r.docx", fixture("word.docx")).await.unwrap();
    let kind = |text: &str| {
        let block = blocks.iter().find(|b| b["data"]["text"] == text).unwrap();
        (
            block["type"].as_str().unwrap(),
            block["data"]["level"].as_u64(),
        )
    };
    assert_eq!(kind("Heading 1"), ("heading", Some(1)));
    assert_eq!(kind("Heading 2"), ("heading", Some(2)));
    assert_eq!(kind("Body text."), ("paragraph", None));
    assert_eq!(kind("in List Bullet"), ("bulleted_list", None));
    assert_eq!(kind("in List Number"), ("numbered_list", None));
    assert_eq!(kind("in Quote"), ("quote", None));
    assert!(blocks.iter().all(|b| b["data"]["text"] != ""));
}

#[tokio::test]
async fn docx_tables_become_table_blocks() {
    let blocks = blocks("t.docx", fixture("word.docx")).await.unwrap();
    let tables: Vec<_> = blocks.iter().filter(|b| b["type"] == "table").collect();
    assert_eq!(tables.len(), 2);
    let data = &tables[0]["data"];
    assert_eq!(data["header"][0], data["header"][1], "merged cells repeat");
    assert_eq!(data["rows"].as_array().unwrap().len(), 3);
    assert_eq!(data["source"], "docx");
}

#[tokio::test]
async fn unreadable_docx_raises_validation_failed() {
    let without_document = zipped(&[("other.xml", "<a/>")]);
    for content in [b"not a real docx".to_vec(), without_document] {
        assert!(is_rejected(blocks("broken.docx", content).await));
    }
}

#[tokio::test]
async fn deeply_nested_word_xml_is_survived() {
    let relations = r#"<R><X Type="http://x/officeDocument" Target="word/document.xml"/></R>"#;
    let depth = 200_000;
    let document = format!(
        "<d><body>{}{}</body></d>",
        "<p>".repeat(depth),
        "</p>".repeat(depth)
    );
    let files = [("_rels/.rels", relations), ("word/document.xml", &document)];
    // Either answer is fine; overflowing the stack is not.
    let _ = blocks("deep.docx", zipped(&files)).await;
}

#[tokio::test]
async fn extract_table_csv_splits_header_and_rows() {
    let table = table("people.csv", "Name,Age\nAlice,30\nBob,25\n")
        .await
        .unwrap();
    assert_eq!(table.header, ["Name", "Age"]);
    assert_eq!(table.rows, [["Alice", "30"], ["Bob", "25"]]);
}

#[tokio::test]
async fn extract_table_csv_strips_bom_and_drops_empty_lines() {
    let table = table("people.csv", "\u{feff}Name,Age\n\nAlice,30\n")
        .await
        .unwrap();
    assert_eq!(table.header, ["Name", "Age"]);
    assert_eq!(table.rows, [["Alice", "30"]]);
}

#[tokio::test]
async fn extract_table_empty_csv_yields_empty_header_and_rows() {
    let table = table("empty.csv", "").await.unwrap();
    assert_eq!(table, ExtractedTable::default());
}

#[tokio::test]
async fn extract_table_xlsx_uses_first_sheet() {
    let table = table("BOOK.XLSX", fixture("book.xlsx")).await.unwrap();
    assert_eq!(table.header, ["Name", "Value", "Note"]);
    assert_eq!(table.rows[0], ["int", "3", ""]);
}

#[tokio::test]
async fn extract_table_rejects_non_spreadsheet() {
    assert!(is_rejected(table("notes.md", "# Title").await));
}

#[tokio::test]
async fn unsupported_and_corrupt_files_are_rejected() {
    for name in ["a.exe", "a.xlsx", "a.pdf"] {
        assert!(is_rejected(blocks(name, "garbage").await), "{name}");
    }
}

#[tokio::test]
async fn two_distant_cells_do_not_exhaust_memory() {
    let cell = |at: &str| format!(r#"<c r="{at}"><v>1</v></c>"#);
    let row = |n: u32| format!(r#"<row r="{n}">{}</row>"#, cell(&format!("A{n}")));
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rows: String = (1..400).map(row).collect();
    let sheet = format!(
        r#"<worksheet xmlns="{main}"><sheetData>{rows}<row r="1048576">{}</row></sheetData></worksheet>"#,
        cell("XFD1048576")
    );
    let book = format!(
        r#"<workbook xmlns="{main}" xmlns:r="{office}"><sheets><sheet name="S" sheetId="1" r:id="r1"/></sheets></workbook>"#
    );
    let relations = |kind: &str, target: &str| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="{office}/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    let package = relations("officeDocument", "xl/workbook.xml");
    let sheets = relations("worksheet", "worksheets/s.xml");
    let files = [
        ("_rels/.rels", package.as_str()),
        ("xl/workbook.xml", &book),
        ("xl/_rels/workbook.xml.rels", &sheets),
        ("xl/worksheets/s.xml", &sheet),
    ];
    let result = table("far.xlsx", zipped(&files)).await;
    let Err(AppError::Domain(DomainError::ValidationFailed(message))) = result else {
        panic!("not rejected");
    };
    assert_eq!(message, "sheet S is too large");
}
