//! Image uploads (file-uploads spec).

use crate::support::{Service, V1, id};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\
    \x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\nIDATx\x9cc\x00\x01\
    \x00\x00\x05\x00\x01\r\n-\xb4\x00\x00\x00\x00IEND\xaeB`\x82";

async fn files_path(service: &Service) -> String {
    let workspace = service.alice().workspace("WS").await;
    format!("/workspaces/{}/files", id(&workspace))
}

#[tokio::test]
async fn upload_and_serve_image() {
    let service = Service::start().await;
    let alice = service.alice();
    let path = files_path(&service).await;
    let reply = alice.upload(&path, "a.png", PNG, "image/png").await;
    assert_eq!(reply.status, 201);
    let file = reply.json();
    assert_eq!(file["content_type"], "image/png");
    let one = format!("{path}/{}", id(&file));
    assert_eq!(file["url"], format!("{V1}{one}"));

    let served = alice.get(&one).await;
    assert_eq!(served.status, 200);
    assert_eq!(served.body, PNG);
    assert!(served.header("content-type").starts_with("image/png"));
}

#[tokio::test]
async fn reject_oversized_upload() {
    let service = Service::start().await;
    let path = files_path(&service).await;
    let big = [PNG, &vec![0; 10 * 1024 * 1024 + 1]].concat();
    let alice = service.alice();
    let reply = alice.upload(&path, "big.png", &big, "image/png").await;
    assert_eq!(reply.status, 422);
}

/// Otherwise a script could be served as an image.
#[tokio::test]
async fn reject_disguised_non_image() {
    let service = Service::start().await;
    let path = files_path(&service).await;
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";
    let alice = service.alice();
    let reply = alice.upload(&path, "x.png", svg, "image/png").await;
    assert_eq!(reply.status, 422);
}

#[tokio::test]
async fn non_member_cannot_serve_file() {
    let service = Service::start().await;
    let path = files_path(&service).await;
    let file = service
        .alice()
        .upload(&path, "a.png", PNG, "image/png")
        .await;
    let one = format!("{path}/{}", id(&file.json()));
    assert_eq!(service.user("mallory").get(&one).await.status, 403);
}
