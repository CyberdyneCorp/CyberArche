//! Text and records from Google's answers.

use crate::json::{filled_text, list, objects, text};
use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use cyberarche_domain::google_workspace::{CalendarEvent, GmailMessage};
use cyberarche_domain::pyvalue::py_str;
use serde_json::{Value, json};

const BODY: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

pub(super) fn gmail_message(message: &Value, id: &str) -> GmailMessage {
    let payload = &message["payload"];
    let header = |name: &str| {
        // The last one counts if a header is repeated.
        let headers = list(payload, "headers").iter().rev();
        let mut headers = headers.filter(|header| text(header, "name").eq_ignore_ascii_case(name));
        headers.next().map(|header| text(header, "value"))
    };
    GmailMessage {
        id: filled_text(message, "id").unwrap_or_else(|| id.to_owned()),
        thread_id: text(message, "threadId"),
        subject: header("subject").unwrap_or_default(),
        sender: header("from").unwrap_or_default(),
        snippet: text(message, "snippet"),
        body: gmail_body(payload),
    }
}

/// The first plain text of a message, or nothing.
fn gmail_body(payload: &Value) -> String {
    let parts = std::iter::once(payload).chain(list(payload, "parts"));
    let mut texts = parts
        .filter(|part| part["mimeType"] == "text/plain")
        .filter_map(|part| filled_text(&part["body"], "data"));
    let body = texts.next().and_then(|data| BODY.decode(data).ok());
    String::from_utf8_lossy(&body.unwrap_or_default()).into_owned()
}

pub(super) fn calendar_event(event: &Value) -> CalendarEvent {
    // Events of a whole day have a date only.
    let time = |field: &str| {
        let time = &event[field];
        filled_text(time, "dateTime").unwrap_or_else(|| text(time, "date"))
    };
    let attendees = objects(event, "attendees").map(|attendee| text(attendee, "email"));
    CalendarEvent {
        id: text(event, "id"),
        summary: match event.get("summary") {
            Some(_) => text(event, "summary"),
            None => "(no title)".to_owned(),
        },
        start: time("start"),
        end: time("end"),
        attendees: attendees.collect(),
    }
}

/// The paragraphs of a document as `{type, text, level?}`.
pub(super) fn doc_elements(document: &Value) -> Vec<Value> {
    let content = list(&document["body"], "content").iter();
    let paragraphs = content.filter_map(|item| item.get("paragraph"));
    paragraphs.filter_map(doc_element).collect()
}

fn doc_element(paragraph: &Value) -> Option<Value> {
    let runs = list(paragraph, "elements").iter();
    let content: String = runs.map(|run| text(&run["textRun"], "content")).collect();
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    let style = text(&paragraph["paragraphStyle"], "namedStyleType");
    if let Some(level) = style.strip_prefix("HEADING_") {
        let level = level.parse().unwrap_or(2_u8);
        return Some(json!({"type": "heading", "text": content, "level": level}));
    }
    let is_item = paragraph
        .get("bullet")
        .is_some_and(|bullet| !bullet.is_null());
    let kind = if is_item {
        "bulleted_list"
    } else {
        "paragraph"
    };
    Some(json!({"type": kind, "text": content}))
}

/// Cells separated by tabs.
pub(super) fn sheet_row(row: &Value) -> String {
    let cells = row.as_array().map(Vec::as_slice).unwrap_or_default();
    let cells: Vec<_> = cells.iter().map(py_str).collect();
    cells.join("\t")
}

/// One line for each slide that has text.
pub(super) fn slides_text(presentation: &Value) -> String {
    let slides = list(presentation, "slides").iter().zip(1..);
    let lines = slides.filter_map(|(slide, number)| {
        let texts = slide_texts(slide);
        (!texts.is_empty()).then(|| format!("Slide {number}: {}", texts.join(" ")))
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn slide_texts(slide: &Value) -> Vec<String> {
    let elements = list(slide, "pageElements").iter();
    let runs = elements.flat_map(|element| list(&element["shape"]["text"], "textElements"));
    let texts = runs.map(|run| text(&run["textRun"], "content").trim().to_owned());
    texts.filter(|text| !text.is_empty()).collect()
}
