use crate::support::{Service, id};

#[tokio::test]
async fn google_router_reports_unconfigured() {
    let service = Service::start().await;
    let alice = service.alice();
    let base = format!("/workspaces/{}/google", id(&alice.workspace("WS").await));
    let status = alice.read(&format!("{base}/status")).await;
    assert_eq!(status["configured"], false);
    assert_eq!(status["connected"], false);
    let connect = alice.get(&format!("{base}/connect?groups=calendar")).await;
    assert_eq!(connect.status, 404);
}
