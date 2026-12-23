//! Markdown to blocks (document-import spec).
#![allow(clippy::unwrap_used)]

use cyberarche_domain::markdown_blocks::markdown_to_blocks;
use serde_json::{Value, json};

fn convert(text: &str) -> Vec<Value> {
    let mut count = 0;
    let mut new_id = || {
        count += 1;
        format!("b{}", count - 1)
    };
    markdown_to_blocks(text, &mut new_id)
}

fn kinds(blocks: &[Value]) -> Vec<&str> {
    blocks.iter().map(|b| b["type"].as_str().unwrap()).collect()
}

fn values(blocks: &[Value], key: &str) -> Value {
    blocks.iter().map(|b| b["data"][key].clone()).collect()
}

#[test]
fn ids_are_assigned_from_the_callable() {
    assert_eq!(convert("# Title")[0]["id"], "b0");
}

#[test]
fn headings_carry_levels_capped_at_six() {
    let blocks = convert("# One\n\n## Two\n\n###### Six");
    assert_eq!(kinds(&blocks), ["heading"; 3]);
    assert_eq!(values(&blocks, "level"), json!([1, 2, 6]));
    assert_eq!(blocks[0]["data"]["text"], "One");
    assert_eq!(kinds(&convert("####### Seven")), ["paragraph"]);
}

#[test]
fn bulleted_list_one_block_per_item() {
    let blocks = convert("- apple\n* banana\n+ cherry");
    assert_eq!(kinds(&blocks), ["bulleted_list"; 3]);
    assert_eq!(
        values(&blocks, "text"),
        json!(["apple", "banana", "cherry"])
    );
}

#[test]
fn numbered_list_items() {
    let blocks = convert("1. first\n2. second\n3) third");
    assert_eq!(kinds(&blocks), ["numbered_list"; 3]);
    assert_eq!(values(&blocks, "text"), json!(["first", "second", "third"]));
}

#[test]
fn todo_items_track_checked_state() {
    let blocks = convert("- [ ] todo\n- [x] done");
    assert_eq!(kinds(&blocks), ["todo"; 2]);
    assert_eq!(blocks[0]["data"], json!({"text": "todo", "checked": false}));
    assert_eq!(blocks[1]["data"], json!({"text": "done", "checked": true}));
}

#[test]
fn blockquote_joins_consecutive_lines() {
    let blocks = convert("> line one\n> line two");
    assert_eq!(kinds(&blocks), ["quote"]);
    assert_eq!(blocks[0]["data"]["text"], "line one\nline two");
}

#[test]
fn horizontal_rules_become_dividers() {
    assert_eq!(kinds(&convert("---\n\n***\n\n___")), ["divider"; 3]);
}

#[test]
fn fenced_code_keeps_language_and_source() {
    let blocks = convert("```python\nprint(1)\nprint(2)\n```");
    assert_eq!(kinds(&blocks), ["code"]);
    let expected = json!({"source": "print(1)\nprint(2)", "language": "python"});
    assert_eq!(blocks[0]["data"], expected);
}

#[test]
fn fenced_code_without_language_defaults_to_text() {
    assert_eq!(convert("```\nplain\n```")[0]["data"]["language"], "text");
}

#[test]
fn fenced_mermaid_becomes_a_mermaid_block() {
    let blocks = convert("```mermaid\ngraph TD; A-->B;\n```");
    assert_eq!(kinds(&blocks), ["mermaid"]);
    assert_eq!(blocks[0]["data"], json!({"source": "graph TD; A-->B;"}));
}

#[test]
fn unclosed_fence_still_produces_a_block() {
    let blocks = convert("```py\nx = 1");
    assert_eq!(kinds(&blocks), ["code"]);
    assert_eq!(blocks[0]["data"]["source"], "x = 1");
}

#[test]
fn gfm_table_becomes_a_table_block() {
    let blocks = convert("| Name | Age |\n| --- | --- |\n| Alice | 30 |\n| Bob | 25 |");
    assert_eq!(kinds(&blocks), ["table"]);
    let rows = [["Alice", "30"], ["Bob", "25"]];
    let expected = json!({"header": ["Name", "Age"], "rows": rows, "source": "markdown"});
    assert_eq!(blocks[0]["data"], expected);
}

#[test]
fn table_with_alignment_separator_and_no_outer_pipes() {
    let blocks = convert("a | b\n:-- | --:\n1 | 2");
    assert_eq!(kinds(&blocks), ["table"]);
    assert_eq!(blocks[0]["data"]["header"], json!(["a", "b"]));
    assert_eq!(blocks[0]["data"]["rows"], json!([["1", "2"]]));
}

#[test]
fn image_on_its_own_line_becomes_an_image_block() {
    let blocks = convert("![a cat](https://example.com/cat.png)");
    assert_eq!(kinds(&blocks), ["image"]);
    let expected = json!({"url": "https://example.com/cat.png", "alt": "a cat"});
    assert_eq!(blocks[0]["data"], expected);
}

#[test]
fn prose_lines_collapse_into_paragraphs() {
    let blocks = convert("First line\nsame paragraph\n\nSecond paragraph");
    assert_eq!(kinds(&blocks), ["paragraph"; 2]);
    let expected = json!(["First line\nsame paragraph", "Second paragraph"]);
    assert_eq!(values(&blocks, "text"), expected);
}

#[test]
fn mixed_document_maps_each_construct() {
    let blocks = convert(
        "# Title\n\nIntro prose.\n\n- one\n- two\n\n> a quote\n\n\
         ```js\nconst x = 1;\n```\n\nClosing words.",
    );
    let expected = [
        "heading",
        "paragraph",
        "bulleted_list",
        "bulleted_list",
        "quote",
        "code",
        "paragraph",
    ];
    assert_eq!(kinds(&blocks), expected);
}

#[test]
fn empty_input_yields_no_blocks() {
    assert!(convert("").is_empty());
    assert!(convert("\n\n   \n").is_empty());
}
