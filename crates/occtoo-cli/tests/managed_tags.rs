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

fn tag(name: &str, parent: Option<&str>) -> Value {
    json!({
        "id": "t1",
        "displayName": name,
        "type": "Text",
        "parentId": parent,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "lastModifiedAt": "2026-11-19T21:10:00.000Z",
        "createdBy": null,
        "updatedBy": null
    })
}

fn value(text: &str, order: f64) -> Value {
    json!({
        "key": "red",
        "value": text,
        "order": order,
        "parentKey": "warm",
        "createdAt": "2026-11-19T20:58:35.123Z",
        "lastModifiedAt": null,
        "createdBy": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
        "updatedBy": null
    })
}

#[test]
fn managed_tags_show_json_has_the_tag_and_its_values() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/managed-tags/t1");
        then.status(200).json_body(tag("Colors", None));
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/managed-tags/t1/values");
        then.status(200).json_body(json!({
            "items": [value("Red", 1.0)],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(&server, &["tags", "show", "t1", "--output", "json"], "");

    let details = stdout_json(&output);
    assert_eq!(details["displayName"], "Colors");
    assert_eq!(details["values"][0]["value"], "Red");
}

#[test]
fn managed_tags_create_json_misspelled_type_is_rejected_before_any_request() {
    let server = MockServer::start();
    let requested = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });

    let output = occtoo(
        &server,
        &["managed-tags", "create"],
        r#"{"displayName": "Colors", "type": "Txt"}"#,
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Text or LocalizedText"));
    requested.assert_calls(0);
}

#[test]
fn managed_tags_edit_json_null_parent_removes_it_and_keeps_the_name() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/managed-tags/t1");
        then.status(200).json_body(tag("Colors", Some("t0")));
    });
    let replaced = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/managed-tags/t1")
            .json_body(json!({ "displayName": "Colors", "parentId": null }));
        then.status(200).json_body(tag("Colors", None));
    });

    let output = occtoo(
        &server,
        &["managed-tags", "edit", "t1"],
        r#"{"parentId": null}"#,
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    replaced.assert();
}

#[test]
fn managed_tags_values_create_json_posts_the_value() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/managed-tags/t1/values")
            .json_body(json!({ "key": "red", "value": { "singleValue": "Red" }, "order": 1.0 }));
        then.status(201).json_body(value("Red", 1.0));
    });

    let output = occtoo(
        &server,
        &["managed-tags", "values", "create", "t1", "--output", "json"],
        r#"{"key": "red", "value": {"singleValue": "Red"}, "order": 1}"#,
    );

    let value = stdout_json(&output);
    created.assert();
    assert_eq!(value["key"], "red");
}

#[test]
fn managed_tags_values_edit_json_keeps_what_the_input_leaves_out() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/managed-tags/t1/values/red");
        then.status(200).json_body(value("Red", 1.0));
    });
    let replaced = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/managed-tags/t1/values/red")
            .json_body(json!({
                "value": { "singleValue": "Red" },
                "order": 2.0,
                "parentKey": "warm"
            }));
        then.status(200).json_body(value("Red", 2.0));
    });

    let output = occtoo(
        &server,
        &["managed-tags", "values", "edit", "t1", "red"],
        r#"{"order": 2}"#,
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    replaced.assert();
}

#[test]
fn managed_tags_values_delete_yes_deletes_the_value() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(DELETE).path("/v1/managed-tags/t1/values/red");
        then.status(204);
    });

    let output = occtoo(
        &server,
        &["managed-tags", "values", "delete", "t1", "red", "--yes"],
        "",
    );

    assert!(output.status.success());
    deleted.assert();
}
