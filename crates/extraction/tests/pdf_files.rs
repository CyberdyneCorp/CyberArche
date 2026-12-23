//! PDF text, and files made to crash or exhaust the reader.
#![allow(clippy::unwrap_used)]

use cyberarche_application::AppResult;
use cyberarche_application::ports::extraction::FileExtractor;
use cyberarche_extraction::LocalFileExtractor;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::io::Write;

const CATALOG: &str = "<</Type/Catalog/Pages 2 0 R>>";
const PAGES: &str = "<</Type/Pages/Kids[3 0 R]/Count 1>>";
const FONT: &str = "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>";

fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut file = b"%PDF-1.4\n".to_vec();
    let mut offsets = String::new();
    for (index, object) in objects.iter().enumerate() {
        offsets += &format!("{:010} 00000 n \n", file.len());
        file.extend(format!("{} 0 obj\n", index + 1).bytes());
        file.extend(object);
        file.extend(b"\nendobj\n");
    }
    let (start, size) = (file.len(), objects.len() + 1);
    let end = format!(
        "xref\n0 {size}\n0000000000 65535 f \n{offsets}trailer<</Size {size}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF"
    );
    file.extend(end.bytes());
    file
}

fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    let start = format!("<<{entries}/Length {}>>stream\n", data.len());
    [start.as_bytes(), data, b"\nendstream"].concat()
}

/// A page with `content`; further objects start at number 6.
fn page(content: &[u8], resources: &str, further: &[Vec<u8>]) -> Vec<u8> {
    let page = format!(
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>{resources}>>>>"
    );
    let mut objects = vec![
        CATALOG.into(),
        PAGES.into(),
        page.into_bytes(),
        content.to_vec(),
        FONT.into(),
    ];
    objects.extend_from_slice(further);
    pdf(&objects)
}

fn plain_page(content: &str) -> Vec<u8> {
    page(&stream("", content.as_bytes()), "", &[])
}

async fn read(content: Vec<u8>) -> AppResult<Vec<String>> {
    let blocks = LocalFileExtractor.extract_blocks("a.pdf", content).await?;
    let text = |block: &serde_json::Value| block["data"]["text"].as_str().unwrap().to_owned();
    Ok(blocks.iter().map(text).collect())
}

#[tokio::test]
async fn text_becomes_paragraphs() {
    let content = "BT /F1 12 Tf 10 180 Td (First words) Tj 0 -90 Td (Second part) Tj ET";
    assert_eq!(
        read(plain_page(content)).await.unwrap(),
        ["First words", "Second part"]
    );
}

#[tokio::test]
async fn spacing_between_characters_separates_words() {
    // Some generators write no spaces, and widen the gap after a word instead.
    let content = "BT /F1 10 Tf 10 100 Td (We) Tj 2.5 Tc (d) Tj 0 Tc (Apr) Tj 0.5 Tc ( ten) Tj ET";
    assert_eq!(read(plain_page(content)).await.unwrap(), ["Wed Apr ten"]);
}

#[tokio::test]
async fn lines_stay_together_in_a_paragraph() {
    let content = "BT /F1 10 Tf 12 TL 10 100 Td (one line) Tj T* (and the next) Tj ET";
    assert_eq!(
        read(plain_page(content)).await.unwrap(),
        ["one line\nand the next"]
    );
}

#[tokio::test]
async fn a_blank_page_has_no_blocks() {
    assert!(read(plain_page("")).await.unwrap().is_empty());
}

#[tokio::test]
async fn text_inside_a_form_is_read() {
    let form = stream(
        "/Type/XObject/Subtype/Form/BBox[0 0 200 200]",
        b"BT /F1 12 Tf 10 100 Td (Inside) Tj ET",
    );
    let file = page(&stream("", b"/X Do"), "/XObject<</X 6 0 R>>", &[form]);
    assert_eq!(read(file).await.unwrap(), ["Inside"]);
}

#[tokio::test]
async fn a_form_that_contains_itself_does_not_overflow_the_stack() {
    let form = |entries: &str| {
        let entries = format!("/Type/XObject/BBox[0 0 9 9]{entries}");
        stream(&entries, b"/X Do")
    };
    let content = stream("", b"BT /F1 12 Tf 10 100 Td (Kept) Tj ET /X Do");
    let forms = [
        "/Subtype/Form/Resources<</XObject<</X 6 0 R>>>>",
        // With the resources of the page, and posing as an image.
        "/Subtype/Form",
        "/Subtype/Image",
    ];
    for form in forms.map(form) {
        let file = page(&content, "/XObject<</X 6 0 R>>", &[form]);
        assert_eq!(read(file).await.unwrap(), ["Kept"]);
    }
}

#[tokio::test]
async fn a_page_tree_that_loops_ends() {
    let objects = [
        CATALOG.into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1/Parent 2 0 R>>".into(),
        "<</Type/Page/Parent 2 0 R/Contents 4 0 R>>".into(),
        stream("", b"BT /F1 12 Tf (x) Tj ET"),
    ];
    // Reading or rejecting it are both fine.
    let _ = read(pdf(&objects)).await;
}

#[tokio::test]
async fn a_page_the_layout_reader_rejects_is_still_read() {
    // The colour space does not exist, on which the layout reader panics.
    let content = "/Missing cs BT /F1 12 Tf 10 100 Td (Readable) Tj ET";
    assert_eq!(read(plain_page(content)).await.unwrap(), ["Readable"]);
}

#[tokio::test]
async fn deep_nesting_in_the_content_is_survived() {
    let content = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    let _ = read(plain_page(&content)).await;
}

#[tokio::test]
async fn a_stream_that_expands_enormously_is_rejected() {
    let mut data = ZlibEncoder::new(Vec::new(), Compression::fast());
    let megabyte = vec![b' '; 1024 * 1024];
    for _ in 0..257 {
        data.write_all(&megabyte).unwrap();
    }
    let content = stream("/Filter/FlateDecode", &data.finish().unwrap());
    let error = read(page(&content, "", &[])).await.unwrap_err();
    assert!(error.to_string().contains("too large"), "{error}");
}
