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
fn sources_create_with_properties_saves_them_together_and_prints_them() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources")
            .json_body(json!({ "id": "products", "name": "Products" }));
        then.status(201).json_body(source("products", "Products"));
    });
    let saved = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/sources/products/properties")
            .json_body(json!({ "properties": [
                { "id": "sku", "displayName": "SKU", "type": "Text" },
                { "id": "tags", "displayName": "tags", "type": "List", "delimiter": "," }
            ]}));
        then.status(200).json_body(json!({ "items": [
            property("sku", "SKU", "Text"),
            property("tags", "tags", "List")
        ]}));
    });

    let output = occtoo(
        &server,
        &["sources", "create", "--output", "json"],
        SOURCE_WITH_PROPERTIES,
    );

    let printed = stdout_json(&output);
    created.assert();
    saved.assert();
    assert_eq!(printed["id"], "products");
    assert_eq!(printed["properties"][0]["id"], "sku");
    assert_eq!(printed["properties"][1]["type"], "List");
}

#[test]
fn sources_create_properties_rejected_says_the_source_exists_without_them() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/v1/sources");
        then.status(201).json_body(source("products", "Products"));
    });
    server.mock(|when, then| {
        when.method("PATCH").path("/v1/sources/products/properties");
        then.status(400)
            .json_body(json!({ "title": "Bad request", "detail": "Delimiter is not allowed." }));
    });

    let output = occtoo(&server, &["sources", "create"], SOURCE_WITH_PROPERTIES);

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("now exists without its properties"),
        "{stderr}"
    );
    assert!(stderr.contains("Delimiter is not allowed."), "{stderr}");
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
        &["sources", "folders", "list", "media", "--parent", "f0"],
        "",
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    listed.assert();
    assert!(stdout.contains("/media/campaigns") && stdout.contains("Campaigns"));
}

fn folder(id: &str, parent: Option<&str>, name: &str, path: &str) -> Value {
    json!({
        "id": id,
        "parentId": parent,
        "displayName": name,
        "safeName": name.replace(' ', ""),
        "path": path,
        "isSystem": parent.is_none(),
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

fn folders(server: &MockServer, items: Value) {
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/media/folders");
        then.status(200)
            .json_body(json!({ "items": items, "after": null, "totalCount": null }));
    });
}

#[test]
fn sources_properties_set_without_a_property_saves_several_and_keeps_their_names() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/products/properties");
        then.status(200).json_body(json!({
            "items": [property("price", "Price", "Text")], "after": null, "totalCount": null
        }));
    });
    let saved = server.mock(|when, then| {
        when.method("PATCH")
            .path("/v1/sources/products/properties")
            .json_body(json!({ "properties": [
                { "id": "price", "displayName": "Price", "type": "Decimal" },
                { "id": "tags", "displayName": "tags", "type": "List", "delimiter": "|" }
            ]}));
        then.status(200).json_body(json!({ "items": [
            property("price", "Price", "Decimal"),
            property("tags", "tags", "List")
        ]}));
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "properties",
            "set",
            "products",
            "--output",
            "json",
        ],
        r#"{"properties": [
            {"id": "price", "type": "Decimal"},
            {"id": "tags", "type": "List", "delimiter": "|"}
        ]}"#,
    );

    let printed = stdout_json(&output);
    saved.assert();
    assert_eq!(printed[0]["type"], "Decimal");
}

#[test]
fn sources_properties_delete_several_sends_one_request() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/sources/products/properties")
            .query_param("id", "old")
            .query_param("id", "older");
        then.status(204);
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "properties",
            "delete",
            "products",
            "old",
            "older",
            "--yes",
        ],
        "",
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    deleted.assert();
}

#[test]
fn sources_delete_needs_yes_without_a_terminal() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(DELETE).path("/v1/sources/products");
        then.status(204);
    });

    let refused = occtoo(&server, &["sources", "delete", "products"], "");
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(&server, &["sources", "delete", "products", "--yes"], "");
    assert!(done.status.success());
    deleted.assert_calls(1);
}

#[test]
fn sources_purge_wait_returns_the_source_once_it_is_no_longer_purging() {
    let server = MockServer::start();
    let started = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/products/purge");
        then.status(202).json_body(json!({
            "id": "products",
            "name": "Products",
            "description": null,
            "status": "Purging",
            "type": "Generic",
            "createdAt": "2026-11-19T20:58:35.123Z",
            "updatedAt": "2026-11-19T21:10:00.000Z"
        }));
    });
    let read = server.mock(|when, then| {
        when.method(GET).path("/v1/sources/products");
        then.status(200).json_body(source("products", "Products"));
    });

    let output = occtoo(
        &server,
        &[
            "sources", "purge", "products", "--yes", "--wait", "--output", "json",
        ],
        "",
    );

    let printed = stdout_json(&output);
    started.assert();
    read.assert();
    assert_eq!(printed["status"], "Active");
}

#[test]
fn sources_folders_create_parents_creates_every_folder_that_is_missing() {
    let server = MockServer::start();
    folders(&server, json!([folder("root", None, "Media", "")]));
    let campaigns = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/media/folders")
            .json_body(json!({
                "parentId": "root", "displayName": "campaigns", "safeName": "campaigns"
            }));
        then.status(201)
            .json_body(folder("f1", Some("root"), "campaigns", "campaigns"));
    });
    let spring = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/media/folders")
            .json_body(json!({
                "parentId": "f1", "displayName": "Spring 2026", "safeName": "Spring2026"
            }));
        then.status(201).json_body(folder(
            "f2",
            Some("f1"),
            "Spring 2026",
            "campaigns/Spring2026",
        ));
    });
    let arguments = [
        "sources",
        "folders",
        "create",
        "media",
        "campaigns/Spring 2026",
    ];

    let alone = occtoo(&server, &arguments, "");
    assert!(!alone.status.success());
    assert!(String::from_utf8_lossy(&alone.stderr).contains("--parents"));
    campaigns.assert_calls(0);

    let output = occtoo(
        &server,
        &[&arguments[..], &["--parents", "--output", "json"]].concat(),
        "",
    );

    let created = stdout_json(&output);
    campaigns.assert();
    spring.assert();
    assert_eq!(created[1]["path"], "campaigns/Spring2026");
}

#[test]
fn sources_folders_move_finds_both_folders_by_path() {
    let server = MockServer::start();
    folders(
        &server,
        json!([
            folder("root", None, "Media", ""),
            folder("f1", Some("root"), "Campaigns", "campaigns"),
            folder("f2", Some("f1"), "Spring", "campaigns/spring"),
            folder("f3", Some("root"), "Archive", "archive")
        ]),
    );
    let moved = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/media/folders/f2/move")
            .json_body(json!({ "parentId": "f3" }));
        then.status(200)
            .json_body(folder("f2", Some("f3"), "Spring", "archive/spring"));
    });
    let to_top = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/media/folders/f2/move")
            .json_body(json!({ "parentId": "root" }));
        then.status(200)
            .json_body(folder("f2", Some("root"), "Spring", "spring"));
    });
    let arguments = ["sources", "folders", "move", "media", "campaigns/spring"];

    let into = occtoo(&server, &[&arguments[..], &["archive"]].concat(), "");
    let top = occtoo(&server, &[&arguments[..], &["/"]].concat(), "");
    let missing = occtoo(&server, &[&arguments[..], &["nowhere"]].concat(), "");

    assert!(
        into.status.success(),
        "{}",
        String::from_utf8_lossy(&into.stderr)
    );
    assert!(
        top.status.success(),
        "{}",
        String::from_utf8_lossy(&top.stderr)
    );
    moved.assert();
    to_top.assert();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("has no folder `nowhere`"));
}

#[test]
fn sources_folders_delete_refuses_the_top_folder_and_needs_yes() {
    let server = MockServer::start();
    folders(
        &server,
        json!([
            folder("root", None, "Media", ""),
            folder("f1", Some("root"), "Campaigns", "campaigns")
        ]),
    );
    let deleted = server.mock(|when, then| {
        when.method(DELETE).path("/v1/sources/media/folders/f1");
        then.status(204);
    });

    let top = occtoo(
        &server,
        &["sources", "folders", "delete", "media", "/", "--yes"],
        "",
    );
    let unconfirmed = occtoo(
        &server,
        &["sources", "folders", "delete", "media", "campaigns"],
        "",
    );
    assert!(String::from_utf8_lossy(&top.stderr).contains("top folder"));
    assert!(!unconfirmed.status.success());
    deleted.assert_calls(0);

    let done = occtoo(
        &server,
        &[
            "sources",
            "folders",
            "delete",
            "media",
            "campaigns",
            "--yes",
        ],
        "",
    );
    assert!(done.status.success());
    deleted.assert_calls(1);
}
