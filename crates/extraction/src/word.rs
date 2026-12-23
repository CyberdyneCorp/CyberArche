//! Word documents: paragraphs by their style, and tables.

use crate::{block, table_block, unreadable};
use cyberarche_application::AppResult;
use roxmltree::{Document, Node};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;

const MAX_PART: u64 = 64 * 1024 * 1024;
/// Word tables have at most this many columns.
const MAX_COLUMNS: usize = 63;

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

pub fn blocks(content: &[u8]) -> AppResult<Vec<Value>> {
    read(content).ok_or_else(|| unreadable("Word document"))
}

fn read(content: &[u8]) -> Option<Vec<Value>> {
    let mut archive = ZipArchive::new(Cursor::new(content)).ok()?;
    let main = related_part(&mut archive, "", "officeDocument")?;
    let styles = related_part(&mut archive, &main, "styles")
        .and_then(|name| part(&mut archive, &name))
        .and_then(|xml| Styles::parse(&xml))
        .unwrap_or_default();
    let xml = part(&mut archive, &main)?;
    let document = Document::parse(&xml).ok()?;
    let body = child(document.root_element(), "body")?;
    let blocks = body.children().filter_map(|node| match name(node) {
        "p" => paragraph(node, &styles),
        "tbl" => table_block(table(node), "docx"),
        _ => None,
    });
    Some(blocks.collect())
}

fn part(archive: &mut Archive<'_>, name: &str) -> Option<String> {
    let file = archive.by_name(name).ok()?;
    let mut xml = String::new();
    file.take(MAX_PART).read_to_string(&mut xml).ok()?;
    Some(xml)
}

/// The part that `source` relates to as `kind`; the package itself is `""`.
fn related_part(archive: &mut Archive<'_>, source: &str, kind: &str) -> Option<String> {
    let (folder, file) = source.rsplit_once('/').unwrap_or(("", source));
    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let xml = part(archive, &format!("{prefix}_rels/{file}.rels"))?;
    let relations = Document::parse(&xml).ok()?;
    let relation = relations.root_element().children().find(|node| {
        let relation = node.attribute("Type").unwrap_or_default();
        relation.rsplit('/').next() == Some(kind)
    })?;
    let target = relation.attribute("Target")?;
    Some(match target.strip_prefix('/') {
        Some(absolute) => absolute.to_owned(),
        None => format!("{prefix}{target}"),
    })
}

/// Paragraph style names by style id.
#[derive(Default)]
struct Styles {
    names: HashMap<String, String>,
    default: String,
}

impl Styles {
    fn parse(xml: &str) -> Option<Self> {
        let document = Document::parse(xml).ok()?;
        let mut styles = Self::default();
        let nodes = document.root_element().children();
        for node in nodes.filter(|node| attribute(*node, "type") == Some("paragraph")) {
            let style = child(node, "name").and_then(|name| attribute(name, "val"));
            let style = style.unwrap_or_default().to_owned();
            if matches!(attribute(node, "default"), Some("1" | "true" | "on")) {
                styles.default.clone_from(&style);
            }
            let id = attribute(node, "styleId").unwrap_or_default();
            styles.names.insert(id.to_owned(), style);
        }
        Some(styles)
    }

    fn of(&self, paragraph: Node<'_, '_>) -> &str {
        let style = child(paragraph, "pPr").and_then(|properties| child(properties, "pStyle"));
        let id = style.and_then(|style| attribute(style, "val"));
        id.and_then(|id| self.names.get(id))
            .unwrap_or(&self.default)
    }
}

/// `None` for a paragraph without text.
fn paragraph(node: Node<'_, '_>, styles: &Styles) -> Option<Value> {
    let text = paragraph_text(node);
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let kind = match styles.of(node) {
        "heading 1" | "Heading 1" => return Some(heading(text, 1)),
        "heading 2" | "Heading 2" => return Some(heading(text, 2)),
        "heading 3" | "Heading 3" => return Some(heading(text, 3)),
        "Quote" => "quote",
        style if style.starts_with("List Bullet") => "bulleted_list",
        style if style.starts_with("List Number") => "numbered_list",
        _ => "paragraph",
    };
    Some(block(kind, json!({"text": text})))
}

fn heading(text: &str, level: u8) -> Value {
    block("heading", json!({"text": text, "level": level}))
}

fn paragraph_text(paragraph: Node<'_, '_>) -> String {
    let runs = paragraph.children().flat_map(|node| match name(node) {
        "r" => vec![node],
        "hyperlink" => node.children().filter(|run| name(*run) == "r").collect(),
        _ => Vec::new(),
    });
    runs.flat_map(|run| run.children()).map(run_text).collect()
}

fn run_text<'a>(node: Node<'a, '_>) -> &'a str {
    match name(node) {
        "t" => node.text().unwrap_or_default(),
        "tab" | "ptab" => "\t",
        "cr" => "\n",
        "br" if matches!(attribute(node, "type"), None | Some("textWrapping")) => "\n",
        "noBreakHyphen" => "-",
        _ => "",
    }
}

/// Merged cells repeat their text in each place they cover.
fn table(table: Node<'_, '_>) -> Vec<Vec<String>> {
    let mut above: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    for row in table.children().filter(|node| name(*node) == "tr") {
        let start = child(row, "trPr").map_or(0, |properties| number(properties, "gridBefore", 0));
        let mut grid = vec![String::new(); start];
        for cell in row.children().filter(|node| name(*node) == "tc") {
            let properties = child(cell, "tcPr");
            let span = properties.map_or(1, |found| number(found, "gridSpan", 1));
            let merged = properties.and_then(|found| child(found, "vMerge"));
            let continues =
                merged.is_some_and(|merge| !matches!(attribute(merge, "val"), Some("restart")));
            let covered = above.get(grid.len()).filter(|_| continues);
            let text = covered.cloned().unwrap_or_else(|| cell_text(cell));
            grid.extend(std::iter::repeat_n(text, span));
        }
        rows.push(grid[start..].to_vec());
        above = grid;
    }
    rows
}

fn cell_text(cell: Node<'_, '_>) -> String {
    let paragraphs = cell.children().filter(|node| name(*node) == "p");
    let lines: Vec<String> = paragraphs.map(paragraph_text).collect();
    lines.join("\n").trim().to_owned()
}

fn number(properties: Node<'_, '_>, key: &str, default: usize) -> usize {
    let value = child(properties, key).and_then(|node| attribute(node, "val"));
    let value = value.and_then(|text| text.parse().ok());
    value.unwrap_or(default).min(MAX_COLUMNS)
}

fn name<'a>(node: Node<'a, '_>) -> &'a str {
    node.tag_name().name()
}

fn child<'a, 'input>(node: Node<'a, 'input>, key: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| name(*child) == key)
}

/// Word qualifies its attributes, so they are looked up by local name.
fn attribute<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    let mut attributes = node.attributes();
    attributes
        .find(|attribute| attribute.name() == key)
        .map(|attribute| attribute.value())
}
