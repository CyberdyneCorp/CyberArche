//! Text written by a model to editor blocks, and blocks to text for a model.

use crate::ports::telemetry::IdGenerator;
use crate::use_cases::excalidraw_scene::describe_scene;
use cyberarche_domain::pyvalue::py_str;
use regex::{Captures, Regex};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $pattern:literal) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("valid pattern"));
    };
}

pattern!(FENCE, r"(?s)```([a-zA-Z0-9_+-]*)\n(.*?)```");
pattern!(DISPLAY_MATH, r"(?s)\$\$(.+?)\$\$|\\\[(.+?)\\\]");
pattern!(INLINE_MATH, r"\\\((.+?)\\\)");
pattern!(HEADING, r"^(#{1,4})\s+(.*)$");
pattern!(QUOTE, r"^>\s+(.*)$");
pattern!(TODO, r"^(?:[-*+]\s+)?\[([ xX])\]\s+(.*)$");
pattern!(BULLET, r"^[-*+]\s+(.*)$");
pattern!(NUMBERED, r"^\d+[.)]\s+(.*)$");
pattern!(
    BLOCK_LINE,
    r"^(#{1,4}\s|>\s|[-*+]\s|\d+[.)]\s|\[[ xX]\]\s|(?:---|\*\*\*|___)\s*$)"
);

/// The editor typesets `$…$` only.
fn inline_math(text: &str) -> String {
    let dollars = |math: &Captures<'_>| format!("${}$", math[1].trim());
    INLINE_MATH.replace_all(text, dollars).into_owned()
}

/// Parses a markdown answer into blocks: fenced code and diagrams, display math,
/// headings, lists, quotes and paragraphs.
pub fn answer_blocks(ids: &dyn IdGenerator, text: &str) -> Vec<Value> {
    let mut parser = Parser {
        ids,
        blocks: Vec::new(),
    };
    let mut end = 0;
    for fence in FENCE.captures_iter(text) {
        let matched = fence.get_match();
        parser.prose_and_math(&text[end..matched.start()]);
        parser.fence(&fence[1], &fence[2]);
        end = matched.end();
    }
    parser.prose_and_math(&text[end..]);
    if parser.blocks.is_empty() && !text.trim().is_empty() {
        parser.push("paragraph", json!({"text": text.trim()}));
    }
    parser.blocks
}

struct Parser<'a> {
    ids: &'a dyn IdGenerator,
    blocks: Vec<Value>,
}

impl Parser<'_> {
    fn push(&mut self, kind: &str, data: Value) {
        let block = json!({"id": self.ids.new_id(), "type": kind, "data": data});
        self.blocks.push(block);
    }

    fn fence(&mut self, language: &str, source: &str) {
        let source = source.trim_end_matches('\n');
        match language.to_lowercase().as_str() {
            "mermaid" => self.push("mermaid", json!({"source": source})),
            "" => self.push("code", json!({"source": source, "language": "text"})),
            language => self.push("code", json!({"source": source, "language": language})),
        }
    }

    fn prose_and_math(&mut self, text: &str) {
        let mut end = 0;
        for math in DISPLAY_MATH.captures_iter(text) {
            let matched = math.get_match();
            self.prose(&text[end..matched.start()]);
            let source = math.get(1).or(math.get(2)).map_or("", |m| m.as_str());
            self.push("latex", json!({"source": source.trim()}));
            end = matched.end();
        }
        self.prose(&text[end..]);
    }

    /// Consecutive plain lines form one paragraph.
    fn prose(&mut self, text: &str) {
        let mut paragraph: Vec<&str> = Vec::new();
        for raw in text.split('\n') {
            let line = raw.trim();
            let block = line_block(line);
            if block.is_none() && !line.is_empty() {
                paragraph.push(raw);
                continue;
            }
            self.paragraph(&mut paragraph);
            if let Some((kind, data)) = block {
                self.push(kind, data);
            }
        }
        self.paragraph(&mut paragraph);
    }

    fn paragraph(&mut self, lines: &mut Vec<&str>) {
        let text = inline_math(lines.join("\n").trim());
        lines.clear();
        if !text.is_empty() {
            self.push("paragraph", json!({"text": text}));
        }
    }
}

/// The type and data of a trimmed line that is a block of its own.
fn line_block(line: &str) -> Option<(&'static str, Value)> {
    if ["---", "***", "___"].contains(&line) {
        return Some(("divider", json!({})));
    }
    let text = |text: &str| inline_math(text.trim());
    if let Some(heading) = HEADING.captures(line) {
        let data = json!({"text": text(&heading[2]), "level": heading[1].len()});
        return Some(("heading", data));
    }
    // A to-do looks like a bullet, so it goes first.
    if let Some(todo) = TODO.captures(line) {
        let data = json!({"text": text(&todo[2]), "checked": &todo[1] != " "});
        return Some(("todo", data));
    }
    let simple = [
        (&QUOTE, "quote"),
        (&BULLET, "bulleted_list"),
        (&NUMBERED, "numbered_list"),
    ];
    simple.into_iter().find_map(|(pattern, kind)| {
        let found = pattern.captures(line)?;
        Some((kind, json!({"text": text(&found[1])})))
    })
}

/// Splits a paragraph that contains block markdown, which the editor would show
/// as raw text. Other blocks are returned as they are.
pub fn expand_block(ids: &dyn IdGenerator, block: Value) -> Vec<Value> {
    let text = match block_type(&block) {
        "paragraph" => block["data"]["text"].as_str().unwrap_or_default(),
        _ => "",
    };
    let has_markdown = ["```", "$$", "\\["].iter().any(|mark| text.contains(mark))
        || text
            .split('\n')
            .any(|line| BLOCK_LINE.is_match(line.trim()));
    if has_markdown {
        let blocks = answer_blocks(ids, text);
        if !blocks.is_empty() {
            return blocks;
        }
    }
    vec![block]
}

fn block_type(block: &Value) -> &str {
    block["type"].as_str().unwrap_or("paragraph")
}

const SOURCE_BLOCKS: [&str; 3] = ["code", "latex", "mermaid"];

/// Moves content that a model stored under the wrong key to where the editor
/// reads it, so that the block does not appear empty.
pub fn normalize_block(mut block: Value) -> Value {
    let kind = block_type(&block).to_owned();
    let mut data = match block["data"].take() {
        Value::Object(data) => data,
        _ => Map::new(),
    };
    let blank = |data: &Map<String, Value>, key: &str| {
        let text = data.get(key).and_then(Value::as_str);
        text.is_none_or(|text| text.trim().is_empty())
    };
    if SOURCE_BLOCKS.contains(&kind.as_str()) && blank(&data, "source") {
        let source = first_filled(&data, &["text", "code", "content"], "");
        data.insert("source".to_owned(), source);
    }
    if kind == "code" && blank(&data, "language") {
        let language = first_filled(&data, &["lang"], "text");
        data.insert("language".to_owned(), language);
    }
    if ["image", "embed"].contains(&kind.as_str()) && blank(&data, "url") {
        let url = first_filled(&data, &["src", "href", "url"], "");
        data.insert("url".to_owned(), url);
    }
    block["data"] = Value::Object(data);
    block
}

fn first_filled(data: &Map<String, Value>, keys: &[&str], default: &str) -> Value {
    let mut values = keys.iter().filter_map(|key| data.get(*key));
    let filled = |value: &&Value| value.as_str().is_some_and(|text| !text.is_empty());
    values
        .find(filled)
        .cloned()
        .unwrap_or_else(|| default.into())
}

/// A block as the agent sees it, with the id it must use to edit the block.
pub fn render_block(block: &Value) -> String {
    let field = |key: &str| block.get(key).map_or_else(|| "?".to_owned(), py_str);
    let (id, kind) = (field("id"), field("type"));
    let data = &block["data"];
    let body = match kind.as_str() {
        "excalidraw" => describe_scene(data.get("scene").unwrap_or(&json!(""))),
        "table" => format!("\n{}", render_table(data)),
        kind if SOURCE_BLOCKS.contains(&kind) => {
            let source = data["source"].as_str().unwrap_or_default();
            source.trim().to_owned()
        }
        _ => data.get("text").map(py_str).unwrap_or_default(),
    };
    format!("[block:{id}] ({kind}) {body}")
}

fn render_table(data: &Value) -> String {
    let row = |cells: &Vec<Value>| {
        let cells = cells
            .iter()
            .map(|cell| py_str(cell).replace('\n', " ").trim().to_owned());
        format!("| {} |", cells.collect::<Vec<_>>().join(" | "))
    };
    let mut lines = Vec::new();
    if let Some(header) = data["header"]
        .as_array()
        .filter(|header| !header.is_empty())
    {
        lines.push(row(header));
        lines.push(format!("| {} |", vec!["---"; header.len()].join(" | ")));
    }
    let rows = data["rows"].as_array().into_iter().flatten();
    lines.extend(rows.filter_map(Value::as_array).map(row));
    if lines.is_empty() {
        return "(empty table)".to_owned();
    }
    lines.join("\n")
}
