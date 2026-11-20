#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

fn source(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "description": null,
        "status": "Active",
        "type": "Generic",
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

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

#[test]
fn sources_list_json_sends_filter_and_follows_cursor() {
    let server = MockServer::start();
    let first = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources")
            .header("x-api-key", "key")
            .query_param("name", "chair")
            .query_param("type", "Media")
            .query_param_missing("after");
        then.status(200)
            .json_body(json!({ "items": [source("a", "A")], "after": "c1", "totalCount": null }));
    });
    let second = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources")
            .query_param("name", "chair")
            .query_param("after", "c1");
        then.status(200)
            .json_body(json!({ "items": [source("b", "B")], "after": null, "totalCount": null }));
    });

    let output = occtoo(
        &server,
        &[
            "sources", "list", "--name", "chair", "--type", "media", "--output", "json",
        ],
        "",
    );

    let sources = stdout_json(&output);
    first.assert();
    second.assert();
    assert_eq!(sources[0]["id"], "a");
    assert_eq!(sources[1]["id"], "b");
    assert_eq!(sources.as_array().unwrap().len(), 2);
}

#[test]
fn sources_show_table_prints_source_and_its_properties() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/products");
        then.status(200).json_body(source("products", "Products"));
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/products/properties");
        then.status(200).json_body(json!({
            "items": [{
                "id": "price",
                "displayName": "Price",
                "description": null,
                "type": "Decimal",
                "delimiter": null,
                "state": "Active"
            }],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(&server, &["sources", "show", "products"], "");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("Products") && stdout.contains("2026-11-19 21:10"));
    assert!(stdout.contains("price") && stdout.contains("Decimal"));
}

#[test]
fn sources_create_json_on_stdin_posts_it_and_prints_the_source() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources")
            .json_body(json!({ "id": "products", "name": "Products", "type": "Media" }));
        then.status(201).json_body(source("products", "Products"));
    });

    let output = occtoo(
        &server,
        &["sources", "create", "--output", "json"],
        r#"{ "id": "products", "name": "Products", "type": "Media" }"#,
    );

    let printed = stdout_json(&output);
    created.assert();
    assert_eq!(printed["id"], "products");
}

#[test]
fn sources_edit_json_on_stdin_patches_only_given_fields() {
    let server = MockServer::start();
    let updated = server.mock(|when, then| {
        when.method(PATCH)
            .path("/v1/sources/products")
            .json_body(json!({ "description": "" }));
        then.status(200).json_body(source("products", "Products"));
    });

    let output = occtoo(
        &server,
        &["sources", "edit", "products", "--output", "json"],
        r#"{ "description": "" }"#,
    );

    stdout_json(&output);
    updated.assert();
}

#[test]
fn sources_edit_misspelled_field_fails_without_calling_the_api() {
    let server = MockServer::start();
    let any = server.mock(|when, then| {
        when.path_prefix("/");
        then.status(200);
    });

    let output = occtoo(
        &server,
        &["sources", "edit", "products"],
        r#"{ "nam": "x" }"#,
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("nam"));
    any.assert_calls(0);
}

#[test]
fn sources_create_rejected_by_api_prints_field_errors() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/v1/sources");
        then.status(400).json_body(json!({
            "title": "One or more validation errors occurred.",
            "status": 400,
            "errors": { "id": ["Must be lowercase."] }
        }));
    });

    let output = occtoo(
        &server,
        &["sources", "create"],
        r#"{ "id": "Products", "name": "Products" }"#,
    );

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("id: Must be lowercase."), "{stderr}");
}

fn property(id: &str, name: &str, kind: &str) -> Value {
    json!({
        "id": id,
        "displayName": name,
        "description": null,
        "type": kind,
        "delimiter": null,
        "state": "Active"
    })
}

const SOURCE_WITH_PROPERTIES: &str = r#"{
    "id": "products",
    "name": "Products",
    "properties": [
        { "id": "sku", "displayName": "SKU", "type": "Text" },
        { "id": "tags", "type": "List", "delimiter": "," }
    ]
}"#;

#[test]
fn sources_create_with_properties_creates_each_and_prints_them() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources")
            .json_body(json!({ "id": "products", "name": "Products" }));
        then.status(201).json_body(source("products", "Products"));
    });
    let sku = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/sources/products/properties/sku")
            .json_body(json!({ "displayName": "SKU", "type": "Text" }));
        then.status(200).json_body(property("sku", "SKU", "Text"));
    });
    let tags = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/sources/products/properties/tags")
            .json_body(json!({ "displayName": "tags", "type": "List", "delimiter": "," }));
        then.status(200).json_body(property("tags", "tags", "List"));
    });

    let output = occtoo(
        &server,
        &["sources", "create", "--output", "json"],
        SOURCE_WITH_PROPERTIES,
    );

    let printed = stdout_json(&output);
    created.assert();
    sku.assert();
    tags.assert();
    assert_eq!(printed["id"], "products");
    assert_eq!(printed["properties"][0]["id"], "sku");
    assert_eq!(printed["properties"][1]["type"], "List");
}

#[test]
fn sources_create_property_rejected_reports_what_exists() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/v1/sources");
        then.status(201).json_body(source("products", "Products"));
    });
    server.mock(|when, then| {
        when.method(PUT).path("/v1/sources/products/properties/sku");
        then.status(200).json_body(property("sku", "SKU", "Text"));
    });
    server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/sources/products/properties/tags");
        then.status(400)
            .json_body(json!({ "title": "Bad request", "detail": "Delimiter is not allowed." }));
    });

    let output = occtoo(&server, &["sources", "create"], SOURCE_WITH_PROPERTIES);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("1 of 2 properties"), "{stderr}");
    assert!(stderr.contains("`tags`") && stderr.contains("Delimiter is not allowed."));
}

#[test]
fn sources_create_duplicate_property_fails_without_calling_the_api() {
    let server = MockServer::start();
    let any = server.mock(|when, then| {
        when.path_prefix("/");
        then.status(200);
    });

    let output = occtoo(
        &server,
        &["sources", "create"],
        r#"{ "id": "p", "name": "P", "properties": [{ "id": "sku" }, { "id": "sku" }] }"#,
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("`sku`"));
    any.assert_calls(0);
}

#[test]
fn sources_properties_set_json_keeps_the_name_the_input_leaves_out() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources/products/properties/price");
        then.status(200)
            .json_body(property("price", "List price", "Text"));
    });
    let saved = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/sources/products/properties/price")
            .json_body(json!({ "displayName": "List price", "type": "Decimal" }));
        then.status(200)
            .json_body(property("price", "List price", "Decimal"));
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "properties",
            "set",
            "products",
            "price",
            "--output",
            "json",
        ],
        r#"{"type": "Decimal"}"#,
    );

    let property = stdout_json(&output);
    saved.assert();
    assert_eq!(property["type"], "Decimal");
}

#[test]
fn sources_properties_set_new_property_is_named_after_its_id() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources/products/properties/price");
        then.status(404).json_body(json!({ "title": "Not Found" }));
    });
    let saved = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/sources/products/properties/price")
            .json_body(json!({ "displayName": "price", "type": "Decimal" }));
        then.status(200)
            .json_body(property("price", "price", "Decimal"));
    });

    let output = occtoo(
        &server,
        &["sources", "properties", "set", "products", "price"],
        r#"{"type": "Decimal"}"#,
    );

    assert!(output.status.success());
    saved.assert();
}

#[test]
fn sources_properties_delete_needs_yes_without_a_terminal() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/sources/products/properties/price");
        then.status(204);
    });

    let refused = occtoo(
        &server,
        &["sources", "properties", "delete", "products", "price"],
        "",
    );
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(
        &server,
        &[
            "sources",
            "properties",
            "delete",
            "products",
            "price",
            "--yes",
        ],
        "",
    );
    assert!(done.status.success());
    deleted.assert_calls(1);
}

#[test]
fn sources_folders_parent_lists_its_direct_children() {
    let server = MockServer::start();
    let listed = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources/media/folders")
            .query_param("parentId", "f0");
        then.status(200).json_body(json!({
            "items": [{
                "id": "f1",
                "parentId": "f0",
                "displayName": "Campaigns",
                "safeName": "campaigns",
                "path": "/media/campaigns",
                "isSystem": false,
                "createdAt": "2026-11-19T20:58:35.123Z",
                "updatedAt": "2026-11-19T21:10:00.000Z"
            }],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &["sources", "folders", "media", "--parent", "f0"],
        "",
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    listed.assert();
    assert!(stdout.contains("/media/campaigns") && stdout.contains("Campaigns"));
}
