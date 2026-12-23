//! GitHub-flavored Markdown to block conversion (document-import spec).
//!
//! Block shapes match the agent's parser and the file extractor, so imported
//! content renders the same as content they produce.

use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $source:literal) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($source).expect("valid pattern"));
    };
}

pattern!(HEADING, r"^(#{1,6})\s+(.*)$");
pattern!(TODO, r"^[-*+]\s+\[([ xX])\]\s+(.*)$");
pattern!(BULLET, r"^[-*+]\s+(.*)$");
pattern!(NUMBERED, r"^\d+[.)]\s+(.*)$");
pattern!(IMAGE, r"^!\[([^\]]*)\]\(([^)]+)\)$");
pattern!(TABLE_SEPARATOR, r"^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?$");

/// Converts Markdown into `{"id", "type", "data"}` blocks in document order.
pub fn markdown_to_blocks(text: &str, new_id: &mut dyn FnMut() -> String) -> Vec<Value> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut converter = Converter {
        blocks: Vec::new(),
        paragraph: Vec::new(),
        new_id,
    };
    let mut at = 0;
    while at < lines.len() {
        at = match multiline(&lines[at..]) {
            Some((draft, used)) => {
                converter.push_reserving(draft);
                at + used
            }
            None => {
                converter.line(lines[at]);
                at + 1
            }
        };
    }
    converter.flush();
    converter.blocks
}

/// A block's type and data, before it gets an id.
type Draft = (&'static str, Value);

struct Converter<'a> {
    blocks: Vec<Value>,
    paragraph: Vec<&'a str>,
    new_id: &'a mut dyn FnMut() -> String,
}

impl<'a> Converter<'a> {
    fn push(&mut self, draft: Draft) {
        let id = (self.new_id)();
        self.blocks.push(block(id, draft));
    }

    /// Takes the block's id before the pending paragraph takes its own.
    fn push_reserving(&mut self, draft: Draft) {
        let id = (self.new_id)();
        self.flush();
        self.blocks.push(block(id, draft));
    }

    fn line(&mut self, line: &'a str) {
        let stripped = line.trim();
        if stripped.is_empty() {
            self.flush();
        } else if let Some(draft) = single_line(stripped) {
            self.push_reserving(draft);
        } else {
            self.paragraph.push(line);
        }
    }

    fn flush(&mut self) {
        let joined = std::mem::take(&mut self.paragraph).join("\n");
        let text = joined.trim();
        if !text.is_empty() {
            self.push(("paragraph", json!({ "text": text })));
        }
    }
}

fn block(id: String, (kind, data): Draft) -> Value {
    json!({ "id": id, "type": kind, "data": data })
}

/// A fenced code block, table or quote at the start of `lines`, and how many
/// lines it uses.
fn multiline(lines: &[&str]) -> Option<(Draft, usize)> {
    let first = lines[0].trim();
    if let Some(info) = first.strip_prefix("```") {
        return Some(fence(info, &lines[1..]));
    }
    if is_table_start(lines) {
        return Some(table(lines));
    }
    first.starts_with('>').then(|| quote(lines))
}

fn fence(info: &str, rest: &[&str]) -> (Draft, usize) {
    let language = info.trim().to_lowercase();
    let is_end = |line: &&str| line.trim().starts_with("```");
    let length = rest.iter().position(is_end).unwrap_or(rest.len());
    let source = rest[..length].join("\n");
    let used = length + 2; // both fences, or one past the end when unclosed
    if language == "mermaid" {
        return (("mermaid", json!({ "source": source })), used);
    }
    let language = if language.is_empty() {
        "text".to_owned()
    } else {
        language
    };
    (
        ("code", json!({ "source": source, "language": language })),
        used,
    )
}

fn table(lines: &[&str]) -> (Draft, usize) {
    let is_row = |line: &&&str| !line.trim().is_empty() && line.contains('|');
    let rows: Vec<Vec<String>> = lines[2..]
        .iter()
        .take_while(is_row)
        .map(|line| split_row(line))
        .collect();
    let used = rows.len() + 2;
    (
        (
            "table",
            json!({ "header": split_row(lines[0]), "rows": rows, "source": "markdown" }),
        ),
        used,
    )
}

fn quote(lines: &[&str]) -> (Draft, usize) {
    let texts: Vec<&str> = lines
        .iter()
        .map_while(|line| line.trim().strip_prefix('>').map(str::trim))
        .collect();
    (
        ("quote", json!({ "text": texts.join("\n").trim() })),
        texts.len(),
    )
}

fn single_line(line: &str) -> Option<Draft> {
    if let Some(found) = HEADING.captures(line) {
        return Some((
            "heading",
            json!({ "text": found[2].trim(), "level": found[1].len() }),
        ));
    }
    if matches!(line, "---" | "***" | "___") {
        return Some(("divider", json!({})));
    }
    if let Some(found) = IMAGE.captures(line) {
        return Some((
            "image",
            json!({ "url": found[2].trim(), "alt": found[1].trim() }),
        ));
    }
    // Before bullets, because "- [ ] x" is also a bullet.
    if let Some(found) = TODO.captures(line) {
        let checked = !found[1].trim().is_empty();
        return Some((
            "todo",
            json!({ "text": found[2].trim(), "checked": checked }),
        ));
    }
    if let Some(found) = BULLET.captures(line) {
        return Some(("bulleted_list", json!({ "text": found[1].trim() })));
    }
    let found = NUMBERED.captures(line)?;
    Some(("numbered_list", json!({ "text": found[1].trim() })))
}

fn is_table_start(lines: &[&str]) -> bool {
    let Some(separator) = lines.get(1).map(|line| line.trim()) else {
        return false;
    };
    lines[0].contains('|') && separator.contains('-') && TABLE_SEPARATOR.is_match(separator)
}

fn split_row(line: &str) -> Vec<String> {
    let row = line.trim();
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').unwrap_or(row);
    row.split('|').map(|cell| cell.trim().to_owned()).collect()
}
