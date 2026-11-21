#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

/// Runs `occtoo` with an API key against `server`, with no terminal.
fn occtoo(server: &MockServer, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_occtoo"))
        .args(args)
        .env("OCCTOO_API_URL", server.base_url())
        .env("OCCTOO_API_KEY", "key")
        .env_remove("OCCTOO_CLIENT_ID")
        .env_remove("OCCTOO_CLIENT_SECRET")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn stdout_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn value(id: &str, value: Value, kind: &str, language: Option<&str>) -> Value {
    json!({
        "id": id,
        "value": value,
        "type": kind,
        "delimiter": null,
        "lastUpdated": "2026-11-20T13:58:35Z",
        "language": language
    })
}

fn card_entry(id: &str, state: &str) -> Value {
    json!({
        "id": id,
        "createdAt": "2026-11-19T20:58:35Z",
        "updatedAt": "2026-11-20T13:58:35Z",
        "properties": [value("name", json!("Chair"), "LocalizedText", Some("en"))],
        "lifecycles": [{
            "lifecycleId": "l1",
            "activeRevision": 2,
            "assessment": {
                "revision": 2,
                "evaluatedAt": "2026-11-20T13:58:35Z",
                "state": state,
                "firstIncompleteStepId": null,
                "steps": []
            }
        }]
    })
}

fn found(items: Value, after: Option<&str>, total: Option<i64>) -> Value {
    json!({
        "items": items,
        "after": after,
        "totalCount": total,
        "lifecycleStates": [],
        "facets": []
    })
}

#[test]
fn sources_entries_show_reads_by_id_and_names_what_is_missing() {
    let server = MockServer::start();
    let read = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources/products/entries")
            .query_param("id", "sku-1")
            .query_param("id", "gone");
        then.status(200).json_body(json!({ "items": [{
            "id": "sku-1",
            "lastUpdated": "2026-11-20T13:58:35Z",
            "properties": [
                value("name", json!("Chair"), "LocalizedText", Some("en")),
                value("tags", json!(["a", "b"]), "List", None)
            ]
        }]}));
    });

    let table = occtoo(
        &server,
        &["sources", "entries", "show", "products", "sku-1", "gone"],
    );
    let json = occtoo(
        &server,
        &[
            "sources", "entries", "show", "products", "sku-1", "gone", "--output", "json",
        ],
    );

    read.assert_calls(2);
    let stdout = String::from_utf8_lossy(&table.stdout);
    assert!(table.status.success(), "{stdout}");
    assert!(stdout.contains("Chair"), "{stdout}");
    assert!(stdout.contains("a, b"), "{stdout}");
    assert!(String::from_utf8_lossy(&table.stderr).contains("Not found in products: gone"));
    assert_eq!(
        stdout_json(&json)[0]["properties"][1]["value"],
        json!(["a", "b"])
    );
}

#[test]
fn sources_entries_delete_needs_yes_without_a_terminal() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/products")
            .json_body(json!({ "entries": [
                { "id": "sku-1", "delete": true },
                { "id": "sku-2", "delete": true }
            ]}));
        then.status(202).json_body(json!({
            "correlationId": "83b538a7-df7c-4cf4-b988-cd3b71c4cd90",
            "sourceId": "products",
            "acceptedAt": "2026-11-20T13:58:35Z",
            "acceptedEntryCount": 2,
            "newPropertiesFound": []
        }));
    });
    let arguments = ["sources", "entries", "delete", "products", "sku-1", "sku-2"];

    let refused = occtoo(&server, &arguments);
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(&server, &[&arguments[..], &["--yes"]].concat());
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    deleted.assert_calls(1);
}

#[test]
fn cards_entries_search_flags_build_the_request_and_follow_the_cursor() {
    let server = MockServer::start();
    let first = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/entries/search")
            .json_body(json!({
                "where": { "lifecycle": { "id": "l1", "state": "Incomplete" } },
                "sort": [{ "property": "price", "direction": "Descending" }],
                "properties": ["name", "price"],
                "lifecycleIds": ["l1"],
                "limit": 2,
                "includeTotalCount": true
            }));
        then.status(200).json_body(found(
            json!([card_entry("sku-1", "Incomplete")]),
            Some("cursor-1"),
            Some(7),
        ));
    });
    let second = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/entries/search")
            .json_body_includes(r#"{ "after": "cursor-1", "limit": 1 }"#);
        then.status(200).json_body(found(
            json!([card_entry("sku-2", "Incomplete")]),
            Some("cursor-2"),
            None,
        ));
    });

    let output = occtoo(
        &server,
        &[
            "cards",
            "entries",
            "search",
            "product",
            "--properties",
            "name,price",
            "--sort",
            "price:desc",
            "--lifecycle",
            "l1",
            "--state",
            "incomplete",
            "--count",
            "--limit",
            "2",
        ],
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    first.assert();
    second.assert();
    assert!(stdout.contains("sku-2"), "{stdout}");
    assert!(stdout.contains("en: Chair"), "{stdout}");
    assert!(stdout.contains("Readiness"), "{stdout}");
    assert!(
        stderr.contains("2 of 7 entries. More match: raise --limit"),
        "{stderr}"
    );
}

#[test]
fn cards_entries_search_file_is_sent_as_it_is() {
    let server = MockServer::start();
    let request = json!({
        "where": { "hasValue": { "property": "image" } },
        "limit": 100,
        "after": "cursor-9",
        "includeEntries": false,
        "facets": [{ "property": "brand", "first": 20 }]
    });
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("card_search.json");
    std::fs::write(&path, request.to_string()).unwrap();
    let sent = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/entries/search")
            .json_body(request.clone());
        then.status(200).json_body(json!({
            "items": [],
            "after": null,
            "totalCount": null,
            "lifecycleStates": [],
            "facets": [{
                "property": "brand",
                "items": [{ "value": "Acme", "count": 12 }],
                "after": null,
                "totalCount": 1
            }]
        }));
    });
    let arguments = [
        "cards",
        "entries",
        "search",
        "product",
        "--file",
        path.to_str().unwrap(),
    ];

    let output = occtoo(&server, &arguments);
    let clash = occtoo(&server, &[&arguments[..], &["--count"]].concat());

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    sent.assert();
    assert!(stdout.contains("Acme"), "{stdout}");
    assert!(!stdout.contains("Updated"), "{stdout}");
    assert!(!clash.status.success());
    sent.assert_calls(1);
}

#[test]
fn cards_entries_search_file_with_an_unknown_field_is_rejected() {
    let server = MockServer::start();
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("card_search_typo.json");
    std::fs::write(&path, r#"{"limt": 10}"#).unwrap();

    let output = occtoo(
        &server,
        &[
            "cards",
            "entries",
            "search",
            "product",
            "--file",
            path.to_str().unwrap(),
        ],
    );

    assert!(!output.status.success());
}
