#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

fn occtoo(server: &MockServer, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_occtoo"));
    command
        .args(args)
        .env("OCCTOO_API_URL", server.base_url())
        .env("OCCTOO_API_KEY", "key")
        .env_remove("OCCTOO_CLIENT_ID")
        .env_remove("OCCTOO_CLIENT_SECRET")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[test]
fn events_subscribe_json_prints_each_event_on_one_line() {
    let server = MockServer::start();
    let event = json!({
        "specversion": "1.0",
        "id": "id-1",
        "type": "source.updated",
        "source": "occtoo",
        "subject": "products",
        "time": "2026-11-20T10:15:30Z",
        "datacontenttype": "application/json",
        "dataschema": "https://api.example.test/schema",
        "sequence": "0001",
        "tenantid": "tenant",
        "data": { "sourceId": "products" }
    });
    let stream = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/events/stream")
            .header("x-api-key", "key")
            .query_param("filter", "type eq \"source.updated\"");
        then.status(200)
            .header("content-type", "text/event-stream")
            .body(format!(": heartbeat\n\nid: 0001\ndata: {event}\n\n"));
    });

    let mut child = occtoo(
        &server,
        &[
            "events",
            "subscribe",
            "--filter",
            "type eq \"source.updated\"",
            "--output",
            "json",
        ],
    )
    .spawn()
    .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();

    stream.assert();
    let printed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(printed, event);
}

#[test]
fn events_subscribe_rejected_filter_exits_with_the_reason() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/events/stream");
        then.status(400)
            .json_body(json!({ "message": "Invalid filter." }));
    });

    let output = occtoo(&server, &["events", "subscribe", "--filter", "nope"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid filter."));
}
