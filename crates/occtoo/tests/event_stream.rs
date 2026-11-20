use httpmock::prelude::*;
use occtoo::{Client, Credential, Error, http_client};
use serde_json::json;

fn frame(sequence: &str, kind: &str) -> String {
    let event = json!({
        "specversion": "1.0",
        "id": format!("id-{sequence}"),
        "type": kind,
        "source": "occtoo",
        "subject": "products",
        "time": "2026-11-20T10:15:30Z",
        "datacontenttype": "application/json",
        "dataschema": "https://api.example.test/v1/events/schemas/source.updated/1.0",
        "sequence": sequence,
        "tenantid": "tenant",
        "data": { "sourceId": "products" }
    });
    format!(": heartbeat\n\nid: {sequence}\nevent: {kind}\ndata: {event}\n\n")
}

#[tokio::test]
async fn next_after_the_server_closes_resumes_from_the_last_event() {
    let server = MockServer::start_async().await;
    let first = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/v1/events/stream")
                .query_param("filter", "type eq \"source.updated\"")
                .header("accept", "text/event-stream")
                .header_missing("last-event-id");
            then.status(200)
                .header("content-type", "text/event-stream")
                .body(frame("0001", "source.updated"));
        })
        .await;
    let resumed = server
        .mock_async(|when, then| {
            when.method(GET)
                .path("/v1/events/stream")
                .header("last-event-id", "0001");
            then.status(200)
                .header("content-type", "text/event-stream")
                .body(frame("0002", "source.deleted"));
        })
        .await;
    let client = Client::new(
        http_client("test/0").unwrap(),
        &server.base_url(),
        Credential::ApiKey("key".to_owned()),
    )
    .unwrap();
    let mut events = client.events(Some("type eq \"source.updated\""), None);

    let event = events.next().await.unwrap();
    assert_eq!(
        (event.sequence.as_str(), event.kind.as_str()),
        ("0001", "source.updated")
    );
    assert_eq!(event.data["sourceId"], "products");

    let closed = events.next().await.unwrap_err();
    assert!(matches!(closed, Error::StreamInterrupted(_)) && closed.is_retryable());

    let event = events.next().await.unwrap();
    assert_eq!(
        (event.sequence.as_str(), event.kind.as_str()),
        ("0002", "source.deleted")
    );
    first.assert_async().await;
    resumed.assert_async().await;
}

#[tokio::test]
async fn next_rejected_filter_fails_and_is_not_retryable() {
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(GET).path("/v1/events/stream");
            then.status(400)
                .json_body(json!({ "message": "Invalid filter." }));
        })
        .await;
    let client = Client::new(
        http_client("test/0").unwrap(),
        &server.base_url(),
        Credential::ApiKey("key".to_owned()),
    )
    .unwrap();

    let error = client.events(Some("nope"), None).next().await.unwrap_err();

    assert!(!error.is_retryable());
    assert!(error.to_string().contains("Invalid filter."));
}
