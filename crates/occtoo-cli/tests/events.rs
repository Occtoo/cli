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

fn event(sequence: &str) -> Value {
    json!({
        "specversion": "1.0",
        "id": format!("id-{sequence}"),
        "type": "source.updated",
        "source": "occtoo",
        "subject": "products",
        "time": "2026-11-20T10:15:30Z",
        "datacontenttype": "application/json",
        "dataschema": "https://api.example.test/schema",
        "sequence": sequence,
        "tenantid": "tenant",
        "data": { "sourceId": "products" }
    })
}

#[test]
fn events_list_follows_pages_up_to_the_limit_and_says_where_to_continue() {
    let server = MockServer::start();
    let first = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/events")
            .query_param("limit", "3")
            .query_param("filter", "type eq \"source.updated\"")
            .query_param_missing("after");
        then.status(200).json_body(json!({
            "items": [event("0001"), event("0002")], "after": "cursor-2", "hasMore": true
        }));
    });
    let second = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/events")
            .query_param("limit", "1")
            .query_param("after", "cursor-2");
        then.status(200).json_body(json!({
            "items": [event("0003")], "after": "cursor-3", "hasMore": true
        }));
    });

    let output = occtoo(
        &server,
        &[
            "events",
            "list",
            "--filter",
            "type eq \"source.updated\"",
            "--limit",
            "3",
            "--output",
            "json",
        ],
    )
    .output()
    .unwrap();

    first.assert();
    second.assert();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let sequences: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["sequence"].clone())
        .collect();
    assert_eq!(sequences, ["0001", "0002", "0003"]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("--after 0003"));
}

#[test]
fn events_schema_without_version_prints_the_current_schema_of_the_type() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/event-types");
        then.status(200).json_body(json!([{
            "type": "source.updated",
            "version": "1.2",
            "description": "A source changed",
            "schemaUrl": "https://api.example.test/v1/events/schemas/source.updated/1.2",
            "filterableProperties": ["subject", "sourceId"],
            "schema": { "type": "object", "title": "current" }
        }]));
    });
    let earlier = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/events/schemas/source.updated/1.0");
        then.status(200)
            .header("content-type", "application/schema+json")
            .body(r#"{"type": "object", "title": "earlier"}"#);
    });

    let current = occtoo(&server, &["events", "schema", "source.updated"])
        .output()
        .unwrap();
    let asked = occtoo(
        &server,
        &["events", "schema", "source.updated", "--version", "1.0"],
    )
    .output()
    .unwrap();
    let unknown = occtoo(&server, &["events", "schema", "nope"])
        .output()
        .unwrap();
    let types = occtoo(&server, &["events", "types"]).output().unwrap();

    let title = |stdout: &[u8]| serde_json::from_slice::<Value>(stdout).unwrap()["title"].clone();
    assert_eq!(title(&current.stdout), "current");
    assert_eq!(title(&asked.stdout), "earlier");
    earlier.assert();
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("occtoo events types"));
    assert!(String::from_utf8_lossy(&types.stdout).contains("subject, sourceId"));
}

#[test]
fn events_metadata_shows_the_count_and_both_ends() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/events/metadata");
        then.status(200).json_body(json!({
            "first": { "sequence": "0001", "time": "2026-11-01T08:00:00Z" },
            "latest": { "sequence": "0042", "time": null },
            "after": "cursor-42",
            "total": 42
        }));
    });

    let output = occtoo(&server, &["events", "metadata"]).output().unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("42"), "{stdout}");
    assert!(
        stdout.contains("2026-11-01 08:00:00  (sequence 0001)"),
        "{stdout}"
    );
}

#[test]
fn events_destinations_pull_ack_acknowledges_what_it_printed() {
    let server = MockServer::start();
    let pulled = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/event-destinations/0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11/pull")
            .query_param("limit", "20")
            .query_param("visibility", "60")
            .query_param("workerId", "w1");
        then.status(200).json_body(json!({
            "leaseId": "lease-1", "generation": 3, "attempt": 1, "events": [event("0001")]
        }));
    });
    let acknowledged = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/event-destinations/0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11/acknowledge")
            .json_body(json!({ "leaseId": "lease-1", "generation": 3, "status": "ok" }));
        then.status(200)
            .json_body(json!({ "status": "ok", "committed": "0001" }));
    });

    let output = occtoo(
        &server,
        &[
            "events",
            "destinations",
            "pull",
            "0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11",
            "--worker",
            "w1",
            "--ack",
            "--output",
            "json",
        ],
    )
    .output()
    .unwrap();

    pulled.assert();
    acknowledged.assert();
    let batch: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(batch["leaseId"], "lease-1");
    assert_eq!(batch["events"][0]["sequence"], "0001");
}

#[test]
fn events_destinations_pull_without_new_events_prints_nothing() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST)
            .path("/v1/event-destinations/0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11/pull");
        then.status(204);
    });

    let output = occtoo(
        &server,
        &[
            "events",
            "destinations",
            "pull",
            "0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11",
        ],
    )
    .output()
    .unwrap();

    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("No new events"));
}

#[test]
fn events_destinations_ack_of_an_expired_batch_fails() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST)
            .path("/v1/event-destinations/0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11/acknowledge")
            .json_body(json!({ "leaseId": "lease-1", "generation": 3, "status": "failed" }));
        then.status(200)
            .json_body(json!({ "status": "stale", "committed": "0001" }));
    });

    let output = occtoo(
        &server,
        &[
            "events",
            "destinations",
            "ack",
            "0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11",
            "lease-1",
            "3",
            "--failed",
        ],
    )
    .output()
    .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no longer yours"));
}

const DESTINATION: &str = "0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11";

fn destination(name: &str, kind: &str, status: &str) -> Value {
    json!({
        "id": DESTINATION,
        "name": name,
        "type": kind,
        "status": status,
        "filter": "type eq \"source.updated\"",
        "target": "https://example.test/hook",
        "startsAfterSequence": null,
        "createdAt": "2026-11-20T10:15:30Z",
        "updatedAt": "2026-11-20T10:15:30Z"
    })
}

fn occtoo_with_input(server: &MockServer, args: &[&str], stdin: &str) -> std::process::Output {
    use std::io::Write;
    let mut child = occtoo(server, args).stdin(Stdio::piped()).spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn events_destinations_create_webhook_prints_the_secret_once_and_how_to_verify() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/event-destinations")
            .json_body(json!({
                "name": "Orders hook",
                "type": "Webhook",
                "filter": "type eq \"source.updated\"",
                "configuration": { "endpoint": "https://example.test/hook" }
            }));
        then.status(201).json_body(json!({
            "eventDestination": destination("Orders hook", "Webhook", "PendingVerification"),
            "signingSecret": "signing-value"
        }));
    });

    let output = occtoo_with_input(
        &server,
        &["events", "destinations", "create"],
        r#"{"name": "Orders hook", "type": "Webhook", "filter": "type eq \"source.updated\"",
            "configuration": {"endpoint": "https://example.test/hook"}}"#,
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    created.assert();
    assert!(stdout.contains("signing-value"), "{stdout}");
    assert!(
        stderr.contains(&format!("occtoo events destinations verify {DESTINATION}")),
        "{stderr}"
    );
}

#[test]
fn events_destinations_pause_finds_the_destination_by_its_name() {
    let server = MockServer::start();
    let listed = server.mock(|when, then| {
        when.method(GET).path("/v1/event-destinations");
        then.status(200).json_body(json!({
            "items": [destination("Orders hook", "Webhook", "Active")],
            "after": null,
            "totalCount": null
        }));
    });
    let paused = server.mock(|when, then| {
        when.method(POST)
            .path(format!("/v1/event-destinations/{DESTINATION}/pause"));
        then.status(200)
            .json_body(destination("Orders hook", "Webhook", "Paused"));
    });

    let by_name = occtoo(&server, &["events", "destinations", "pause", "orders hook"])
        .output()
        .unwrap();
    let unknown = occtoo(&server, &["events", "destinations", "pause", "nope"])
        .output()
        .unwrap();

    assert!(
        by_name.status.success(),
        "{}",
        String::from_utf8_lossy(&by_name.stderr)
    );
    listed.assert_calls(2);
    paused.assert_calls(1);
    assert!(String::from_utf8_lossy(&by_name.stdout).contains("Paused"));
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("occtoo events destinations list"));
}

#[test]
fn events_destinations_deliveries_failed_keeps_only_what_did_not_arrive() {
    let server = MockServer::start();
    let delivery = |sequence: &str, status: &str, error: Value| {
        json!({
            "id": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
            "eventSource": "occtoo",
            "eventType": "source.updated",
            "eventId": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a11",
            "sequence": sequence,
            "status": status,
            "attemptCount": 3,
            "lastResponseStatus": 503,
            "lastError": error,
            "createdAt": "2026-11-20T10:15:30Z",
            "deliveredAt": null
        })
    };
    server.mock(|when, then| {
        when.method(GET)
            .path(format!("/v1/event-destinations/{DESTINATION}/deliveries"));
        then.status(200).json_body(json!({
            "items": [
                delivery("0001", "Delivered", Value::Null),
                delivery("0002", "DeadLettered", json!("Service Unavailable"))
            ],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &[
            "events",
            "destinations",
            "deliveries",
            DESTINATION,
            "--failed",
        ],
    )
    .output()
    .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(
        stdout.contains("0002") && stdout.contains("503 Service Unavailable"),
        "{stdout}"
    );
    assert!(!stdout.contains("0001"), "{stdout}");
}

#[test]
fn events_destinations_delete_needs_yes_without_a_terminal() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path(format!("/v1/event-destinations/{DESTINATION}"));
        then.status(204);
    });
    let arguments = ["events", "destinations", "delete", DESTINATION];

    let refused = occtoo(&server, &arguments).output().unwrap();
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(&server, &[&arguments[..], &["--yes"]].concat())
        .output()
        .unwrap();
    assert!(done.status.success());
    deleted.assert_calls(1);
}
