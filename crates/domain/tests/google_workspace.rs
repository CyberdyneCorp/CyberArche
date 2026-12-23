//! Google scopes and document mapping.

use cyberarche_domain::google_workspace::{SCOPE_GROUPS, map_doc_elements, scopes_for_groups};
use serde_json::json;

fn all_scopes() -> Vec<&'static str> {
    SCOPE_GROUPS
        .iter()
        .flat_map(|(_, scopes)| scopes.iter().copied())
        .collect()
}

#[test]
fn scopes_for_groups_is_minimal() {
    let calendar = scopes_for_groups(&["calendar"]);
    let narrow = ["calendar.events", "calendar.freebusy"]
        .map(|name| format!("https://www.googleapis.com/auth/{name}"));
    assert_eq!(calendar, narrow);
    assert!(scopes_for_groups(&["unknown"]).is_empty());
}

#[test]
fn map_doc_elements_keeps_types_and_levels() {
    let blocks = map_doc_elements(&[
        json!({"type": "heading", "text": "Title", "level": 1}),
        json!({"type": "paragraph", "text": "Body"}),
        json!({"type": "bulleted_list", "text": "point"}),
        json!({"type": "code", "text": "print(1)"}),
    ]);
    let kinds: Vec<_> = blocks.iter().map(|block| &block["type"]).collect();
    assert_eq!(kinds, ["heading", "paragraph", "bulleted_list", "code"]);
    assert_eq!(blocks[0]["data"]["level"], 1);
}

#[test]
fn gmail_is_read_only_no_write_scope_or_tool() {
    let gmail: Vec<_> = all_scopes()
        .into_iter()
        .filter(|s| s.contains("gmail"))
        .collect();
    assert_eq!(gmail, ["https://www.googleapis.com/auth/gmail.readonly"]);
}

#[test]
fn calendar_is_the_only_writable_surface() {
    let read_only = |scope: &&str| scope.ends_with(".readonly") || scope.ends_with(".freebusy");
    let writable: Vec<_> = all_scopes().into_iter().filter(|s| !read_only(s)).collect();
    assert_eq!(
        writable,
        ["https://www.googleapis.com/auth/calendar.events"]
    );
}
