use crate::support::{Server, json};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cyberarche_application::ports::images::ImageGeneration;
use cyberarche_providers::{IMAGE_TIMEOUT, OpenAiImages};
use serde_json::json;
use std::time::Duration;

fn adapter(server: &Server, timeout: Duration) -> OpenAiImages {
    OpenAiImages::new(&server.url, "k", "gpt-image-1", timeout).unwrap()
}

/// Images take about 40 seconds, more than the usual time limit.
#[tokio::test]
async fn image_adapter_uses_a_long_timeout_and_returns_png() {
    assert!(IMAGE_TIMEOUT >= Duration::from_secs(60));
    let content = STANDARD.encode(b"PNGDATA");
    let server = Server::json(200, json!({"data": [{"b64_json": content}]})).await;
    let image = adapter(&server, IMAGE_TIMEOUT)
        .generate("a fox", "1024x1024")
        .await
        .unwrap();
    assert_eq!(
        (&*image.content, &*image.content_type),
        (&b"PNGDATA"[..], "image/png")
    );
    let request = server.request();
    assert_eq!(request.path, "/images/generations");
    assert_eq!(request.header("authorization"), "Bearer k");
    let body = json!({"model": "gpt-image-1", "prompt": "a fox", "size": "1024x1024", "n": 1});
    assert_eq!(request.json(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_timeout_applies_to_the_wait_for_an_image() {
    let server = Server::start(|_| {
        std::thread::sleep(Duration::from_millis(300));
        json(200, json!({"data": [{"b64_json": "AA=="}]}))
    });
    let server = server.await;
    let hurried = adapter(&server, Duration::from_millis(50));
    assert!(hurried.generate("a fox", "1024x1024").await.is_err());
    let patient = adapter(&server, Duration::from_secs(20));
    assert!(patient.generate("a fox", "1024x1024").await.is_ok());
}

#[tokio::test]
async fn image_adapter_surfaces_the_provider_error_message() {
    let message = "Your prompt was rejected by the safety system.";
    let answers = [
        (json!({"error": {"message": message}}), message),
        (json!("oops"), "image provider returned HTTP 400"),
    ];
    for (body, expected) in answers {
        let server = Server::json(400, body).await;
        let error = adapter(&server, IMAGE_TIMEOUT)
            .generate("bad prompt", "1024x1024")
            .await;
        assert_eq!(error.unwrap_err().to_string(), expected);
    }
}
