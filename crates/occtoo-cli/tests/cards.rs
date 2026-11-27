#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

/// Runs `occtoo` with an API key against `server`, piping `stdin` to it.
fn occtoo(server: &MockServer, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_occtoo"))
        .args(args)
        .env("OCCTOO_API_URL", server.base_url())
        .env("OCCTOO_API_KEY", "key")
        .env_remove("OCCTOO_CLIENT_ID")
        .env_remove("OCCTOO_CLIENT_SECRET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn stdout_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn title() -> Value {
    json!({
        "id": "title",
        "sourceId": "products",
        "sourcePropertyId": "title",
        "type": "Text",
        "name": { "en": "Title" },
        "description": {},
        "settings": {},
        "delimiter": null,
        "order": 1,
        "isHidden": false,
        "isEditable": false,
        "managedTagList": null
    })
}

fn card(status: &str, etag: u32, properties: Value, pending: Value) -> Value {
    json!({
        "id": "product",
        "name": "Product",
        "description": null,
        "tags": ["commerce"],
        "status": status,
        "etag": etag,
        "displayOptions": { "name": "title" },
        "propertyGroups": [],
        "properties": properties,
        "pendingChanges": pending,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

fn segment(status: &str, filter: Value) -> Value {
    json!({
        "id": "summer",
        "segmentDefinitionId": "product",
        "cardId": "product",
        "type": "Query",
        "status": status,
        "name": "Summer",
        "description": null,
        "language": "en",
        "image": null,
        "tags": [],
        "where": filter,
        "startTime": null,
        "endTime": null,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

#[test]
fn cards_list_sends_the_filter_and_prints_the_status() {
    let server = MockServer::start();
    let listed = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/card-definitions")
            .query_param("name", "prod")
            .query_param("status", "Draft");
        then.status(200).json_body(json!({
            "items": [{
                "id": "product",
                "name": "Product",
                "description": null,
                "tags": ["commerce"],
                "status": "Draft",
                "etag": 1,
                "createdAt": "2026-11-19T20:58:35.123Z",
                "updatedAt": "2026-11-19T21:10:00.000Z"
            }],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &["cards", "list", "--name", "prod", "--status", "draft"],
        "",
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    listed.assert();
    assert!(
        stdout.contains("product") && stdout.contains("Draft"),
        "{stdout}"
    );
}

#[test]
fn cards_create_json_saves_a_draft_and_says_how_to_activate_it() {
    let server = MockServer::start();
    let request = json!({
        "id": "product",
        "name": "Product",
        "properties": [{
            "id": "title", "sourceId": "products", "sourcePropertyId": "title", "type": "Text",
            "order": 0.0, "isHidden": false, "isEditable": false
        }]
    });
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions")
            .json_body(request.clone());
        then.status(201).json_body(card(
            "Draft",
            1,
            json!([]),
            json!({ "set": [title()], "remove": [] }),
        ));
    });

    let output = occtoo(
        &server,
        &["cards", "create"],
        r#"{"id": "product", "name": "Product", "properties": [
            {"id": "title", "sourceId": "products", "sourcePropertyId": "title", "type": "Text"}
        ]}"#,
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    created.assert();
    assert!(stderr.contains("occtoo cards activate product"), "{stderr}");
    assert!(stdout.contains("Pending: set"), "{stdout}");
}

#[test]
fn cards_edit_sends_the_version_it_read() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/card-definitions/product");
        then.status(200)
            .json_body(card("Active", 7, json!([title()]), Value::Null));
    });
    let saved = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/card-definitions/product")
            .header("if-match", "\"7\"")
            .json_body(json!({ "pendingChanges": { "remove": ["legacyCode"] } }));
        then.status(200).json_body(card(
            "Active",
            8,
            json!([title()]),
            json!({ "set": [], "remove": ["legacyCode"] }),
        ));
    });

    let output = occtoo(
        &server,
        &["cards", "edit", "product", "--output", "json"],
        r#"{"pendingChanges": {"remove": ["legacyCode"]}}"#,
    );

    let printed = stdout_json(&output);
    saved.assert();
    assert_eq!(printed["pendingChanges"]["remove"][0], "legacyCode");
    assert!(String::from_utf8_lossy(&output.stderr).contains("occtoo cards activate product"));
}

#[test]
fn cards_edit_unknown_field_is_rejected_before_anything_is_sent() {
    let server = MockServer::start();
    let any = server.mock(|when, then| {
        when.path_prefix("/");
        then.status(200);
    });

    let output = occtoo(&server, &["cards", "edit", "product"], r#"{"nmae": "x"}"#);

    assert!(!output.status.success());
    any.assert_calls(0);
}

#[test]
fn cards_activate_sends_the_version_and_returns_the_active_card() {
    let server = MockServer::start();
    let read = server.mock(|when, then| {
        when.method(GET).path("/v1/card-definitions/product");
        then.status(200)
            .json_body(card("Active", 9, json!([title()]), Value::Null));
    });
    let activated = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/activations")
            .header("if-match", "\"9\"");
        then.status(202)
            .json_body(card("Updating", 10, json!([]), Value::Null));
    });

    let output = occtoo(
        &server,
        &["cards", "activate", "product", "--output", "json"],
        "",
    );

    let printed = stdout_json(&output);
    activated.assert();
    read.assert_calls(2);
    assert_eq!(printed["status"], "Active");
}

#[test]
fn cards_discard_sends_empty_pending_changes() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/card-definitions/product");
        then.status(200).json_body(card(
            "Active",
            3,
            json!([title()]),
            json!({ "set": [], "remove": ["title"] }),
        ));
    });
    let discarded = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/card-definitions/product")
            .header("if-match", "\"3\"")
            .json_body(json!({ "pendingChanges": {} }));
        then.status(200)
            .json_body(card("Active", 4, json!([title()]), Value::Null));
    });

    let output = occtoo(&server, &["cards", "discard", "product", "--yes"], "");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    discarded.assert();
}

#[test]
fn cards_delete_needs_yes_and_sends_the_version() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/card-definitions/product");
        then.status(200)
            .json_body(card("Active", 5, json!([title()]), Value::Null));
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/card-definitions/product")
            .header("if-match", "\"5\"");
        then.status(204);
    });

    let refused = occtoo(&server, &["cards", "delete", "product"], "");
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(&server, &["cards", "delete", "product", "--yes"], "");
    assert!(done.status.success());
    deleted.assert_calls(1);
}

#[test]
fn cards_entries_search_segment_looks_up_its_group() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/card-definitions/product/segments/summer");
        then.status(200).json_body(segment(
            "Active",
            json!({ "hasValue": { "property": "image" } }),
        ));
    });
    let searched = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/entries/search")
            .json_body(json!({
                "where": { "segment": { "definitionId": "product", "id": "summer" } },
                "limit": 25
            }));
        then.status(200).json_body(json!({
            "items": [], "after": null, "totalCount": null, "lifecycleStates": [], "facets": []
        }));
    });

    let output = occtoo(
        &server,
        &[
            "cards",
            "entries",
            "search",
            "product",
            "--segment",
            "summer",
        ],
        "",
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    searched.assert();
}

#[test]
fn segments_create_json_sends_the_filter_as_it_is() {
    let server = MockServer::start();
    let filter = json!({ "text": { "property": "brand", "in": ["acme"] } });
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/segments")
            .json_body(json!({
                "id": "summer", "name": "Summer", "language": "en", "where": filter.clone()
            }));
        then.status(201)
            .json_body(segment("Initializing", filter.clone()));
    });

    let output = occtoo(
        &server,
        &["segments", "create", "product"],
        r#"{"id": "summer", "name": "Summer", "language": "en",
            "where": {"text": {"property": "brand", "in": ["acme"]}}}"#,
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    created.assert();
    assert!(stdout.contains("Initializing"), "{stdout}");
    assert!(stdout.contains("\"brand\""), "{stdout}");
}

#[test]
fn segments_edit_json_sends_only_what_was_given() {
    let server = MockServer::start();
    let saved = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/card-definitions/product/segments/summer")
            .json_body(json!({ "name": "Summer sale" }));
        then.status(200).json_body(segment(
            "Active",
            json!({ "hasValue": { "property": "image" } }),
        ));
    });

    let output = occtoo(
        &server,
        &["segments", "edit", "product", "summer", "--output", "json"],
        r#"{"name": "Summer sale"}"#,
    );

    let printed = stdout_json(&output);
    saved.assert();
    assert_eq!(printed["segmentDefinitionId"], "product");
}

#[test]
fn segments_list_and_delete() {
    let server = MockServer::start();
    let listed = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/card-definitions/product/segments")
            .query_param("type", "Query")
            .query_param("status", "Active");
        then.status(200).json_body(json!({
            "items": [segment("Active", Value::Null)], "after": null, "totalCount": null
        }));
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/card-definitions/product/segments/summer");
        then.status(204);
    });

    let list = occtoo(
        &server,
        &[
            "segments", "list", "product", "--type", "query", "--status", "active",
        ],
        "",
    );
    let refused = occtoo(&server, &["segments", "delete", "product", "summer"], "");
    deleted.assert_calls(0);
    let done = occtoo(
        &server,
        &["segments", "delete", "product", "summer", "--yes"],
        "",
    );

    listed.assert();
    assert!(String::from_utf8_lossy(&list.stdout).contains("Summer"));
    assert!(!refused.status.success());
    assert!(done.status.success());
    deleted.assert_calls(1);
}

#[test]
fn destinations_entries_search_follows_the_cursor_up_to_the_limit() {
    let server = MockServer::start();
    let path = "/v1/destinations/webshop/versions/2/endpoints/products/entries/search";
    let first = server.mock(|when, then| {
        when.method(POST).path(path).json_body(json!({
            "where": { "text": { "property": "name", "eq": "Chair" } },
            "sort": [{ "property": "name", "direction": "Descending" }],
            "limit": 2,
            "includeTotalCount": true
        }));
        then.status(200).json_body(json!({
            "items": [{ "id": "sku-1", "content": { "name": "Chair" } }],
            "after": "cursor-1",
            "totalCount": 9
        }));
    });
    let second = server.mock(|when, then| {
        when.method(POST)
            .path(path)
            .json_body_includes(r#"{ "after": "cursor-1", "limit": 1 }"#);
        then.status(200).json_body(json!({
            "items": [{ "id": "sku-2", "content": { "name": "Chair", "price": 12.5 } }],
            "after": "cursor-2",
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &[
            "destinations",
            "entries",
            "search",
            "webshop",
            "2",
            "products",
            "--where",
            r#"{"text": {"property": "name", "eq": "Chair"}}"#,
            "--sort",
            "name:desc",
            "--count",
            "--limit",
            "2",
        ],
        "",
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    first.assert();
    second.assert();
    assert!(
        stdout.contains("sku-2") && stdout.contains("12.5"),
        "{stdout}"
    );
    assert!(stderr.contains("2 of 9 entries"), "{stderr}");
}

fn export(status: &str, progress: Value, file: Value) -> Value {
    json!({
        "id": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
        "status": status,
        "progress": progress,
        "totalEntries": 2,
        "processedEntries": 2,
        "createdAt": "2026-11-20T10:15:30Z",
        "updatedAt": "2026-11-20T10:15:40Z",
        "expiresAt": "2026-11-27T10:15:30Z",
        "file": file
    })
}

#[test]
fn cards_export_starts_waits_downloads_and_prints_where_the_file_is() {
    let server = MockServer::start();
    let out = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("export_products.xlsx");
    let _ = std::fs::remove_file(&out);
    let started = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/exports")
            .json_body(json!({
                "format": "Excel",
                "where": { "boolean": { "property": "active", "eq": true } },
                "properties": ["title", "price"],
                "languages": ["en", "sv"],
                "includeTimestamp": false
            }));
        then.status(202)
            .json_body(export("Pending", Value::Null, Value::Null));
    });
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/card-definitions/product/exports/5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10");
        then.status(200).json_body(export(
            "Completed",
            json!(100.0),
            json!({ "name": "product.xlsx", "sizeBytes": 4, "url": server.url("/files/product.xlsx?sig=1") }),
        ));
    });
    let downloaded = server.mock(|when, then| {
        when.method(GET)
            .path("/files/product.xlsx")
            .query_param("sig", "1")
            .header_missing("x-api-key");
        then.status(200).body("XLSX");
    });

    let output = occtoo(
        &server,
        &[
            "cards",
            "export",
            "product",
            "--out",
            out.to_str().unwrap(),
            "--where",
            r#"{"boolean": {"property": "active", "eq": true}}"#,
            "--properties",
            "title,price",
            "--languages",
            "en,sv",
        ],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    started.assert();
    downloaded.assert();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "XLSX");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        out.to_str().unwrap()
    );
    assert!(
        stderr.contains("--id 5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10"),
        "{stderr}"
    );
}

#[test]
fn cards_export_that_fails_exits_with_its_status_and_saves_nothing() {
    let server = MockServer::start();
    let started = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/exports");
        then.status(500);
    });
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/card-definitions/product/exports/5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10");
        then.status(200)
            .json_body(export("Failed", Value::Null, Value::Null));
    });

    let output = occtoo(
        &server,
        &[
            "cards",
            "export",
            "product",
            "--id",
            "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
        ],
        "",
    );

    assert!(!output.status.success());
    started.assert_calls(0);
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("ended as Failed"));
}

#[test]
fn cards_entries_related_searches_the_other_side_of_the_relation() {
    let server = MockServer::start();
    let searched = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/entries/sku-1/relations/productVariants/search")
            .json_body(json!({
                "sort": [{ "property": "@position", "direction": "Ascending" }],
                "properties": ["size"],
                "limit": 25,
                "includeSegments": true
            }));
        then.status(200).json_body(json!({
            "items": [{
                "id": "sku-1-m",
                "createdAt": "2026-11-19T20:58:35Z",
                "updatedAt": "2026-11-20T13:58:35Z",
                "properties": [{
                    "id": "size", "value": "M", "type": "Text", "delimiter": null,
                    "lastUpdated": "2026-11-20T13:58:35Z", "language": null
                }],
                "lifecycles": [],
                "segments": ["summer", "outlet"]
            }],
            "after": null,
            "totalCount": null,
            "lifecycleStates": [],
            "facets": []
        }));
    });

    let output = occtoo(
        &server,
        &[
            "cards",
            "entries",
            "related",
            "product",
            "sku-1",
            "productVariants",
            "--properties",
            "size",
            "--sort",
            "@position",
            "--show-segments",
        ],
        "",
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    searched.assert();
    assert!(
        stdout.contains("sku-1-m") && stdout.contains("summer, outlet"),
        "{stdout}"
    );
}
