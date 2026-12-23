use crate::support::{Service, V1};
use reqwest::Method;

/// The description comes from the API that clients were written against, so this
/// also shows that no endpoint has been lost.
#[tokio::test]
async fn every_described_endpoint_exists() {
    let service = Service::start().await;
    let anonymous = service.anonymous();
    let description = anonymous
        .raw(Method::GET, "/openapi.json", None)
        .await
        .json();
    let mut endpoints = 0;
    for (path, operations) in description["paths"].as_object().unwrap() {
        assert!(path.starts_with(V1), "{path}");
        let segments = path
            .split('/')
            .map(|segment| match segment.strip_prefix('{') {
                Some(_) => "x",
                None => segment,
            });
        let path = segments.collect::<Vec<_>>().join("/");
        for method in operations.as_object().unwrap().keys() {
            let method: Method = method.to_uppercase().parse().unwrap();
            let reply = anonymous.raw(method.clone(), &path, None).await;
            let body = String::from_utf8_lossy(&reply.body);
            assert_ne!(reply.status, 405, "{method} {path}");
            assert!(!body.contains(r#""detail":"Not Found""#), "{method} {path}");
            endpoints += 1;
        }
    }
    assert_eq!(endpoints, 145);
}
