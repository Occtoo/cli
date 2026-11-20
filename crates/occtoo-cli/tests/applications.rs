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

fn application(name: &str, tags: &[&str]) -> Value {
    json!({
        "id": "a1",
        "name": name,
        "description": "Web shop",
        "clientId": "client-1",
        "tags": tags,
        "scopeKeys": ["read:sources"],
        "resourceSelectors": ["source:products"],
        "apiSelectors": [],
        "audiences": ["https://api.occtoo.com"],
        "etag": 7,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "lastModifiedAt": "2026-11-19T21:10:00.000Z"
    })
}

#[test]
fn applications_list_sends_name_and_every_tag() {
    let server = MockServer::start();
    let listed = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/applications")
            .query_param("name", "store")
            .query_param("tags", "web")
            .query_param("tags", "eu");
        then.status(200).json_body(json!({
            "items": [application("Storefront", &["web", "eu"])],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &[
            "apps", "list", "--name", "store", "--tag", "web", "--tag", "eu", "--output", "json",
        ],
        "",
    );

    let applications = stdout_json(&output);
    listed.assert();
    assert_eq!(applications[0]["clientId"], "client-1");
}

#[test]
fn applications_create_json_prints_the_secret_once() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST).path("/v1/applications").json_body(json!({
            "name": "Storefront",
            "tags": [],
            "scopeKeys": ["read:sources"],
            "resourceSelectors": [],
            "apiSelectors": []
        }));
        then.status(201).json_body(json!({
            "application": application("Storefront", &[]),
            "clientSecret": "not-a-real-secret"
        }));
    });

    let output = occtoo(
        &server,
        &["applications", "create"],
        r#"{"name": "Storefront", "scopeKeys": ["read:sources"]}"#,
    );

    created.assert();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("Client secret") && stdout.contains("not-a-real-secret"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("shown this once"));
}

#[test]
fn applications_edit_json_keeps_what_the_input_leaves_out() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/applications/a1");
        then.status(200)
            .json_body(application("Storefront", &["web"]));
    });
    let replaced = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/applications/a1")
            .json_body(json!({
                "name": "Storefront",
                "etag": 7,
                "description": null,
                "tags": ["eu"],
                "scopeKeys": ["read:sources"],
                "resourceSelectors": ["source:products"],
                "apiSelectors": []
            }));
        then.status(200)
            .json_body(application("Storefront", &["eu"]));
    });

    let output = occtoo(
        &server,
        &["applications", "edit", "a1", "--output", "json"],
        r#"{"tags": ["eu"], "description": null}"#,
    );

    let application = stdout_json(&output);
    replaced.assert();
    assert_eq!(application["tags"], json!(["eu"]));
}

#[test]
fn applications_edit_unknown_field_is_rejected_before_any_request() {
    let server = MockServer::start();
    let requested = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });

    let output = occtoo(
        &server,
        &["applications", "edit", "a1"],
        r#"{"tag": ["eu"]}"#,
    );

    assert!(!output.status.success());
    requested.assert_calls(0);
}

#[test]
fn applications_delete_without_yes_or_terminal_deletes_nothing() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/applications/a1");
        then.status(200).json_body(application("Storefront", &[]));
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE).path("/v1/applications/a1");
        then.status(204);
    });

    let refused = occtoo(&server, &["applications", "delete", "a1"], "");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    deleted.assert_calls(0);

    let done = occtoo(&server, &["applications", "delete", "a1", "--yes"], "");
    assert!(done.status.success());
    deleted.assert_calls(1);
}

#[test]
fn applications_access_table_says_which_field_a_key_goes_into() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/applications/access-catalog");
        then.status(200).json_body(json!([{
            "key": "sources",
            "grantType": "Group",
            "label": "Sources",
            "description": null,
            "resourceId": null,
            "audience": null,
            "children": [{
                "key": "source:products",
                "grantType": "Resource",
                "label": "Products",
                "description": null,
                "resourceId": "products",
                "audience": null,
                "children": []
            }]
        }]));
    });

    let output = occtoo(&server, &["applications", "access"], "");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("Sources / Products") && stdout.contains("resourceSelectors"));
}
