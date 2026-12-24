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

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Content that uses every field, so nothing can get lost on the way through the CLI.
fn content() -> Value {
    json!({
        "cardDefinitionId": "products",
        "properties": ["title", "price"],
        "segments": { "include": ["inStock"], "exclude": ["hidden"] },
        "related": [{
            "relationId": "productVariants",
            "direction": "Outbound",
            "name": "variants",
            "single": false,
            "properties": ["size"],
            "order": { "by": "size", "direction": "Asc" },
            "segments": { "include": ["active"] },
            "related": [{
                "relationId": "imageVariant",
                "direction": "Inbound",
                "single": true
            }]
        }]
    })
}

fn selection(name: &str, etag: u32) -> Value {
    json!({
        "id": "webshopProducts",
        "name": name,
        "revision": 2,
        "content": content(),
        "etag": etag,
        "createdAt": "2026-12-19T20:58:35.123Z",
        "updatedAt": "2026-12-20T21:10:00.000Z"
    })
}

fn selection_is_read(server: &MockServer, etag: u32) {
    server.mock(|when, then| {
        when.method(GET).path("/v1/selections/webshopProducts");
        then.status(200)
            .json_body(selection("Webshop products", etag));
    });
}

#[test]
fn selections_list_name_filter_reaches_the_api_and_json_keeps_its_fields() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/selections")
            .query_param("name", "webshop");
        then.status(200).json_body(json!({
            "items": [selection("Webshop products", 1)],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &["selections", "list", "--name", "webshop", "-o", "json"],
        "",
    );

    assert_success(&output);
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(printed, json!([selection("Webshop products", 1)]));
}

#[test]
fn selections_show_table_names_nested_related_cards_by_path() {
    let server = MockServer::start();
    selection_is_read(&server, 1);

    let output = occtoo(&server, &["selections", "show", "webshopProducts"], "");

    assert_success(&output);
    let table = String::from_utf8_lossy(&output.stdout);
    assert!(table.contains("in inStock; not in hidden"), "{table}");
    assert!(table.contains("variants.imageVariant"), "{table}");
    assert!(table.contains("imageVariant (inbound)"), "{table}");
}

#[test]
fn selections_create_json_posts_the_whole_content() {
    let server = MockServer::start();
    let input = json!({
        "id": "webshopProducts",
        "name": "Webshop products",
        "content": content()
    });
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/selections")
            .json_body(input.clone());
        then.status(201).json_body(selection("Webshop products", 1));
    });

    let output = occtoo(&server, &["selections", "create"], &input.to_string());

    assert_success(&output);
    created.assert();
}

#[test]
fn selections_create_unknown_field_in_a_related_step_is_rejected_before_any_request() {
    let server = MockServer::start();
    let requested = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });
    let input = json!({
        "id": "webshopProducts",
        "name": "Webshop products",
        "content": {
            "cardDefinitionId": "products",
            "related": [{ "relationId": "productVariants", "singel": true }]
        }
    });

    let output = occtoo(&server, &["selections", "create"], &input.to_string());

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("singel"), "{error}");
    requested.assert_calls(0);
}

#[test]
fn selections_edit_name_only_sends_the_current_content_with_the_etag_read() {
    let server = MockServer::start();
    selection_is_read(&server, 7);
    let saved = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/selections/webshopProducts")
            .header("If-Match", "\"7\"")
            .json_body(json!({ "name": "Shop", "content": content() }));
        then.status(200).json_body(selection("Shop", 8));
    });

    let output = occtoo(
        &server,
        &["selections", "edit", "webshopProducts"],
        r#"{"name": "Shop"}"#,
    );

    assert_success(&output);
    saved.assert();
}

#[test]
fn selections_delete_yes_sends_the_etag_read() {
    let server = MockServer::start();
    selection_is_read(&server, 7);
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/selections/webshopProducts")
            .header("If-Match", "\"7\"");
        then.status(204);
    });

    let output = occtoo(
        &server,
        &["selections", "delete", "webshopProducts", "--yes"],
        "",
    );

    assert_success(&output);
    deleted.assert();
}

#[test]
fn selections_delete_without_yes_or_terminal_deletes_nothing() {
    let server = MockServer::start();
    selection_is_read(&server, 7);
    let deleted = server.mock(|when, then| {
        when.method(DELETE);
        then.status(204);
    });

    let output = occtoo(&server, &["selections", "delete", "webshopProducts"], "");

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--yes"));
    deleted.assert_calls(0);
}
