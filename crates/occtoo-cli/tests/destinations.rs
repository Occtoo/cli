#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::PathBuf;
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

fn page(items: Value) -> Value {
    json!({ "items": items, "after": null, "totalCount": null })
}

fn destination() -> Value {
    json!({
        "id": "webshop",
        "name": "Webshop",
        "description": null,
        "tags": ["commerce"],
        "etag": 4,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

fn version(number: u32, state: &str, etag: u32) -> Value {
    json!({
        "version": number,
        "id": "0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11",
        "state": state,
        "revision": 1,
        "authentication": "Protected",
        "allowedOrigins": ["*"],
        "languages": [{ "language": "en", "sourceLanguage": "en" }],
        "defaultLanguage": "en",
        "description": null,
        "stopReason": [],
        "etag": etag,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

fn endpoint(etag: u32, properties: Value, pending: Value) -> Value {
    json!({
        "id": "products",
        "name": "Products",
        "description": null,
        "content": { "cardId": "product", "properties": properties },
        "pendingContent": pending,
        "etag": etag
    })
}

fn relation(status: &str) -> Value {
    json!({
        "id": "productVariants",
        "name": "Product variants",
        "description": null,
        "tags": [],
        "sourceCardId": "products",
        "targetCardId": "variants",
        "match": { "sourceProperty": "sku", "targetProperty": "parentSku" },
        "sourceDisplayName": "Variants",
        "targetDisplayName": null,
        "order": null,
        "status": status,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

#[test]
fn destinations_show_prints_the_destination_with_its_versions() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop");
        then.status(200).json_body(destination());
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions");
        then.status(200).json_body(page(json!([
            version(1, "Published", 2),
            version(2, "New", 1)
        ])));
    });

    let table = occtoo(&server, &["destinations", "show", "webshop"], "");
    let json = occtoo(
        &server,
        &["destinations", "show", "webshop", "--output", "json"],
        "",
    );

    let stdout = String::from_utf8_lossy(&table.stdout);
    assert!(table.status.success(), "{stdout}");
    assert!(
        stdout.contains("Webshop") && stdout.contains("Published"),
        "{stdout}"
    );
    let printed = stdout_json(&json);
    assert_eq!(printed["id"], "webshop");
    assert_eq!(printed["versions"][1]["state"], "New");
}

#[test]
fn destinations_edit_sends_the_version_it_read() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop");
        then.status(200).json_body(destination());
    });
    let saved = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/destinations/webshop")
            .header("if-match", "\"4\"")
            .json_body(json!({ "tags": ["b2c"] }));
        then.status(200).json_body(destination());
    });

    let output = occtoo(
        &server,
        &["destinations", "edit", "webshop"],
        r#"{"tags": ["b2c"]}"#,
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    saved.assert();
}

#[test]
fn destinations_versions_create_first_version_sends_its_settings() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions");
        then.status(200).json_body(page(json!([])));
    });
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/destinations/webshop/versions")
            .json_body(json!({
                "authentication": "Protected",
                "languages": [{ "language": "en", "sourceLanguage": "en" }],
                "defaultLanguage": "en"
            }));
        then.status(201).json_body(version(1, "New", 1));
    });

    let output = occtoo(
        &server,
        &[
            "destinations",
            "versions",
            "create",
            "webshop",
            "--output",
            "json",
        ],
        r#"{"authentication": "Protected", "defaultLanguage": "en",
            "languages": [{"language": "en", "sourceLanguage": "en"}]}"#,
    );

    let printed = stdout_json(&output);
    created.assert();
    assert_eq!(printed["version"], 1);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("occtoo destinations endpoints create")
    );
}

#[test]
fn destinations_versions_create_later_version_copies_the_latest_and_takes_no_settings() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions");
        then.status(200)
            .json_body(page(json!([version(1, "Published", 2)])));
    });
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/destinations/webshop/versions")
            .body("");
        then.status(201).json_body(version(2, "New", 1));
    });
    let settings = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("later_version.json");
    std::fs::write(&settings, r#"{"authentication": "Protected"}"#).unwrap();

    let with_file = occtoo(
        &server,
        &[
            "destinations",
            "versions",
            "create",
            "webshop",
            "--file",
            settings.to_str().unwrap(),
        ],
        "",
    );
    assert!(!with_file.status.success());
    assert!(String::from_utf8_lossy(&with_file.stderr).contains("takes no settings"));
    created.assert_calls(0);

    let output = occtoo(
        &server,
        &["destinations", "versions", "create", "webshop"],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    created.assert();
    assert!(stderr.contains("as a copy of version 1"), "{stderr}");
}

#[test]
fn destinations_versions_delete_needs_yes_and_sends_the_version_it_read() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions/2");
        then.status(200).json_body(version(2, "New", 6));
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/destinations/webshop/versions/2")
            .header("if-match", "\"6\"");
        then.status(202);
    });
    let arguments = ["destinations", "versions", "delete", "webshop", "2"];

    let refused = occtoo(&server, &arguments, "");
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(&server, &[&arguments[..], &["--yes"]].concat(), "");
    assert!(done.status.success());
    deleted.assert_calls(1);
}

#[test]
fn destinations_publish_prints_the_steps_and_returns_the_published_version() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions");
        then.status(200).json_body(page(json!([
            version(1, "Published", 2),
            version(2, "New", 1)
        ])));
    });
    let started = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/destinations/webshop/versions/2/publications");
        then.status(202).json_body(version(2, "Updating", 2));
    });
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/destinations/webshop/versions/2/publications/latest");
        then.status(200).json_body(json!({
            "status": "Completed",
            "startedAt": "2026-11-20T10:00:00Z",
            "updatedAt": "2026-11-20T10:01:00Z",
            "steps": [
                { "type": "Configuration", "title": "Save the configuration", "status": "Completed",
                  "attempt": 1, "timestamp": "2026-11-20T10:00:10Z" },
                { "type": "Content", "title": "Load the entries", "status": "Completed",
                  "attempt": 1, "timestamp": "2026-11-20T10:01:00Z" }
            ]
        }));
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions/2");
        then.status(200).json_body(version(2, "Published", 3));
    });

    let output = occtoo(
        &server,
        &["destinations", "publish", "webshop", "--output", "json"],
        "",
    );

    let printed = stdout_json(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    started.assert();
    assert_eq!(printed["state"], "Published");
    assert!(stderr.contains("Load the entries: completed"), "{stderr}");
    assert!(
        stderr.contains("Version 2 of webshop is published"),
        "{stderr}"
    );
}

#[test]
fn destinations_publish_that_fails_exits_with_the_state() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST)
            .path("/v1/destinations/webshop/versions/1/publications");
        then.status(202).json_body(version(1, "Updating", 2));
    });
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/destinations/webshop/versions/1/publications/latest");
        then.status(200).json_body(json!({
            "status": "Failed", "startedAt": null, "updatedAt": null, "steps": []
        }));
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions/1");
        then.status(200).json_body(version(1, "PublishFailed", 3));
    });

    let output = occtoo(&server, &["destinations", "publish", "webshop", "1"], "");

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("PublishFailed"));
}

#[test]
fn destinations_endpoints_create_json_finds_the_latest_version() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/destinations/webshop/versions");
        then.status(200).json_body(page(json!([
            version(1, "Published", 2),
            version(2, "New", 1)
        ])));
    });
    let request = json!({
        "id": "products",
        "name": "Products",
        "content": {
            "cardId": "product",
            "properties": [{ "id": "title" }, { "id": "brand", "alias": "brandName" }],
            "segments": { "include": ["summer"] }
        }
    });
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/destinations/webshop/versions/2/endpoints")
            .json_body(request.clone());
        then.status(201).json_body(endpoint(
            1,
            json!([{ "id": "title" }, { "id": "brand", "alias": "brandName" }]),
            Value::Null,
        ));
    });

    let output = occtoo(
        &server,
        &["destinations", "endpoints", "create", "webshop", "latest"],
        &request.to_string(),
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    created.assert();
    assert!(stdout.contains("brandName"), "{stdout}");
}

#[test]
fn destinations_endpoints_edit_sends_the_version_it_read_and_says_what_waits() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/destinations/webshop/versions/1/endpoints/products");
        then.status(200)
            .json_body(endpoint(8, json!([{ "id": "title" }]), Value::Null));
    });
    let content =
        json!({ "cardId": "product", "properties": [{ "id": "title" }, { "id": "price" }] });
    let saved = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/destinations/webshop/versions/1/endpoints/products")
            .header("if-match", "\"8\"")
            .json_body(json!({ "content": content.clone() }));
        then.status(200)
            .json_body(endpoint(9, json!([{ "id": "title" }]), content.clone()));
    });

    let output = occtoo(
        &server,
        &[
            "destinations",
            "endpoints",
            "edit",
            "webshop",
            "1",
            "products",
            "--output",
            "json",
        ],
        r#"{"content": {"cardId": "product", "properties": [{"id": "title"}, {"id": "price"}]}}"#,
    );

    let printed = stdout_json(&output);
    saved.assert();
    assert_eq!(printed["pendingContent"]["properties"][1]["id"], "price");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("occtoo destinations publish webshop 1")
    );
}

#[test]
fn destinations_endpoints_discard_and_delete_need_yes() {
    let server = MockServer::start();
    let discarded = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/destinations/webshop/versions/1/endpoints/products/pending-content");
        then.status(204);
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/destinations/webshop/versions/1/endpoints/products");
        then.status(204);
    });
    let discard = [
        "destinations",
        "endpoints",
        "discard",
        "webshop",
        "1",
        "products",
    ];
    let delete = [
        "destinations",
        "endpoints",
        "delete",
        "webshop",
        "1",
        "products",
    ];

    assert!(!occtoo(&server, &discard, "").status.success());
    assert!(!occtoo(&server, &delete, "").status.success());
    discarded.assert_calls(0);
    deleted.assert_calls(0);

    assert!(
        occtoo(&server, &[&discard[..], &["--yes"]].concat(), "")
            .status
            .success()
    );
    assert!(
        occtoo(&server, &[&delete[..], &["--yes"]].concat(), "")
            .status
            .success()
    );
    discarded.assert_calls(1);
    deleted.assert_calls(1);
}

#[test]
fn relations_create_json_sends_the_match_and_says_the_links_are_being_built() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/relation-definitions")
            .json_body(json!({
                "id": "productVariants",
                "name": "Product variants",
                "sourceCardId": "products",
                "targetCardId": "variants",
                "match": { "sourceProperty": "sku", "targetProperty": "parentSku" }
            }));
        then.status(201).json_body(relation("Initializing"));
    });

    let output = occtoo(
        &server,
        &["relations", "create"],
        r#"{"id": "productVariants", "name": "Product variants",
            "sourceCardId": "products", "targetCardId": "variants",
            "match": {"sourceProperty": "sku", "targetProperty": "parentSku"}}"#,
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    created.assert();
    assert!(
        stdout.contains("products.sku") && stdout.contains("variants.parentSku"),
        "{stdout}"
    );
    assert!(
        stderr.contains("occtoo relations show productVariants"),
        "{stderr}"
    );
}

#[test]
fn relations_list_sends_the_filter_and_delete_needs_yes() {
    let server = MockServer::start();
    let listed = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/relation-definitions")
            .query_param("sourceCardId", "products")
            .query_param("status", "Active");
        then.status(200)
            .json_body(page(json!([relation("Active")])));
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/relation-definitions/productVariants");
        then.status(204);
    });

    let list = occtoo(
        &server,
        &[
            "relations",
            "list",
            "--source-card",
            "products",
            "--status",
            "active",
        ],
        "",
    );
    let refused = occtoo(&server, &["relations", "delete", "productVariants"], "");
    deleted.assert_calls(0);
    let done = occtoo(
        &server,
        &["relations", "delete", "productVariants", "--yes"],
        "",
    );

    listed.assert();
    assert!(String::from_utf8_lossy(&list.stdout).contains("Product variants"));
    assert!(!refused.status.success());
    assert!(done.status.success());
    deleted.assert_calls(1);
}
