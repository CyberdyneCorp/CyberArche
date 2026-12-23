//! PDF text, page by page.

use crate::pdf_layout::TextLayout;
use crate::unreadable;
use cyberarche_application::AppResult;
use flate2::read::ZlibDecoder;
use pdf_extract::content::Content;
use pdf_extract::{Dictionary, Document, Object, ObjectId, Stream, output_doc_page};
use std::collections::HashSet;
use std::io::{Read, copy, sink};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The PDF library expands streams without a limit of its own.
const MAX_STREAM: u64 = 256 * 1024 * 1024;
/// Forms may contain forms, and pages inherit from ancestors. The layout reader
/// follows both without a limit and would overflow the stack.
const MAX_NESTING: usize = 32;

pub fn pages(content: &[u8]) -> AppResult<Vec<String>> {
    if has_oversized_stream(content) {
        return Err(unreadable("PDF: its content is too large"));
    }
    let mut document = Document::load_mem(content).map_err(|_| unreadable("PDF"))?;
    if document.is_encrypted() {
        document
            .decrypt("")
            .map_err(|_| unreadable("PDF: it is protected by a password"))?;
    }
    let pages = document.get_pages();
    pages
        .into_iter()
        .map(|(number, id)| page_text(&document, number, id))
        .collect()
}

/// Text in reading order with blank lines between paragraphs, or the plain
/// sequence of text when the page has something the layout reader rejects.
fn page_text(document: &Document, number: u32, id: ObjectId) -> AppResult<String> {
    if let Some(text) = laid_out_text(document, number, id) {
        return Ok(text);
    }
    tracing::debug!(page = number, "reading PDF page without its layout");
    let text = document.extract_text(&[number]);
    text.map_err(|_| unreadable(&format!("page {number} of the PDF")))
}

fn laid_out_text(document: &Document, number: u32, id: ObjectId) -> Option<String> {
    let page = document.get_dictionary(id).ok()?;
    if let Some(resources) = inherited_resources(document, page)? {
        let content = document.get_page_content(id).ok()?;
        if !forms_end(document, Drawing { content, resources }) {
            return None;
        }
    }
    // The layout reader panics on malformed and on some unusual pages.
    let read = AssertUnwindSafe(|| {
        let mut layout = TextLayout::default();
        output_doc_page(document, &mut layout, number).map(|()| layout.text)
    });
    catch_unwind(read).ok()?.ok()
}

/// `None` when the chain of ancestors is too long or a loop.
fn inherited_resources<'a>(document: &'a Document, page: &'a Dictionary) -> Option<Resources<'a>> {
    let mut node = page;
    let mut resources = None;
    for _ in 0..MAX_NESTING {
        resources = resources.or_else(|| dictionary(document, node, b"Resources"));
        let parent = node.get(b"Parent").and_then(Object::as_reference);
        match parent.and_then(|id| document.get_dictionary(id)) {
            Ok(parent) => node = parent,
            Err(_) => return Some(resources),
        }
    }
    None
}

type Resources<'a> = Option<&'a Dictionary>;

/// Content with the resources its names refer to.
struct Drawing<'a> {
    content: Vec<u8>,
    resources: &'a Dictionary,
}

/// Whether every chain of forms that draw forms ends within `MAX_NESTING`.
fn forms_end(document: &Document, page: Drawing<'_>) -> bool {
    let mut level = vec![page];
    for _ in 0..MAX_NESTING {
        // Each form is followed once a level, however often it is drawn.
        let mut seen: HashSet<(*const Stream, *const Dictionary)> = HashSet::new();
        let mut next = Vec::new();
        for drawing in &level {
            for form in drawn_forms(document, drawing) {
                let own = dictionary(document, &form.dict, b"Resources");
                let resources = own.unwrap_or(drawing.resources);
                if seen.insert((form, resources)) {
                    let content = form.decompressed_content();
                    next.push(Drawing {
                        content: content.unwrap_or_else(|_| form.content.clone()),
                        resources,
                    });
                }
            }
        }
        if next.is_empty() {
            return true;
        }
        level = next;
    }
    false
}

/// The streams that `drawing` draws. The layout reader follows images as well,
/// so what a stream claims to be does not matter.
fn drawn_forms<'a>(document: &'a Document, drawing: &Drawing<'a>) -> Vec<&'a Stream> {
    let Some(objects) = dictionary(document, drawing.resources, b"XObject") else {
        return Vec::new();
    };
    let operations = Content::decode(&drawing.content).map(|content| content.operations);
    let operations = operations.unwrap_or_default().into_iter();
    operations
        .filter(|operation| operation.operator == "Do")
        .filter_map(|operation| {
            let name = operation.operands.first()?.as_name().ok()?;
            let object = document.dereference(objects.get(name).ok()?).ok()?.1;
            object.as_stream().ok()
        })
        .collect()
}

fn dictionary<'a>(document: &'a Document, parent: &'a Dictionary, key: &[u8]) -> Resources<'a> {
    let value = document.dereference(parent.get(key).ok()?).ok()?.1;
    value.as_dict().ok()
}

fn has_oversized_stream(content: &[u8]) -> bool {
    let keyword = b"stream";
    let mut rest = content;
    while let Some(at) = find(rest, keyword) {
        rest = &rest[at + keyword.len()..];
        let data = rest.strip_prefix(b"\r").unwrap_or(rest);
        let data = data.strip_prefix(b"\n").unwrap_or(data);
        if expanded_size(data) > MAX_STREAM {
            return true;
        }
    }
    false
}

/// The expanded size of zlib data, counted up to just over the limit.
fn expanded_size(data: &[u8]) -> u64 {
    // Data that breaks off still counts as far as it was read.
    let mut counted = Counter(0);
    let _ = copy(
        &mut ZlibDecoder::new(data).take(MAX_STREAM + 1),
        &mut counted,
    );
    counted.0
}

struct Counter(u64);

impl std::io::Write for Counter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0 += data.len() as u64;
        sink().write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn find(content: &[u8], keyword: &[u8]) -> Option<usize> {
    content
        .windows(keyword.len())
        .position(|window| window == keyword)
}
