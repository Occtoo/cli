#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

const ID: &str = "8a6f0c1e-58d1-4b7e-9f0e-0c7b1f6f2a11";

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
    assert_success(output);
    serde_json::from_slice(&output.stdout).unwrap()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn definition() -> Value {
    json!({
        "name": "Ready to publish",
        "steps": [{
            "slug": "basics",
            "name": "Basics",
            "rules": [{
                "slug": "has-title",
                "severity": "Error",
                "message": "A title is required",
                "assertion": { "hasValue": { "property": "title" } }
            }]
        }]
    })
}

fn lifecycle(state: &str, etag: u32, pending: Value) -> Value {
    json!({
        "id": ID,
        "cardDefinitionId": "product",
        "etag": etag,
        "state": state,
        "activeRevision": null,
        "pendingDefinition": pending,
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z",
        "updatedBy": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10"
    })
}

fn lifecycle_is_read(server: &MockServer, state: &str, etag: u32) {
    server.mock(|when, then| {
        when.method(GET).path(format!("/v1/lifecycles/{ID}"));
        then.status(200)
            .json_body(lifecycle(state, etag, definition()));
    });
}

#[test]
fn lifecycles_list_state_filter_reaches_the_api_and_json_keeps_its_fields() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/card-definitions/product/lifecycles")
            .query_param("state", "Draft");
        then.status(200).json_body(json!({
            "items": [lifecycle("Draft", 1, definition())],
            "after": null,
            "totalCount": null
        }));
    });

    let output = occtoo(
        &server,
        &[
            "lifecycles",
            "list",
            "product",
            "--state",
            "draft",
            "-o",
            "json",
        ],
        "",
    );

    let lifecycles = stdout_json(&output);
    assert_eq!(lifecycles[0]["cardDefinitionId"], "product");
    assert_eq!(
        lifecycles[0]["pendingDefinition"]["steps"][0]["rules"][0]["assertion"],
        json!({ "hasValue": { "property": "title" } })
    );
}

#[test]
fn lifecycles_show_table_lists_the_steps_of_the_pending_definition() {
    let server = MockServer::start();
    lifecycle_is_read(&server, "Draft", 1);

    let output = occtoo(&server, &["lifecycles", "show", ID], "");

    assert_success(&output);
    let table = String::from_utf8_lossy(&output.stdout);
    assert!(table.contains("Ready to publish"), "{table}");
    assert!(table.contains("basics"), "{table}");
}

#[test]
fn lifecycles_create_json_posts_the_definition_untouched() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/lifecycles")
            .json_body(json!({ "definition": definition() }));
        then.status(201)
            .json_body(lifecycle("Draft", 1, definition()));
    });

    let output = occtoo(
        &server,
        &["lifecycles", "create", "product", "-o", "json"],
        &definition().to_string(),
    );

    assert_eq!(stdout_json(&output)["id"], ID);
    created.assert();
}

#[test]
fn lifecycles_create_json_array_is_rejected_before_any_request() {
    let server = MockServer::start();
    let requested = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });

    let output = occtoo(&server, &["lifecycles", "create", "product"], "[]");

    assert!(!output.status.success());
    requested.assert_calls(0);
}

#[test]
fn lifecycles_edit_json_sends_the_etag_of_the_latest_read_as_if_match() {
    let server = MockServer::start();
    lifecycle_is_read(&server, "Draft", 7);
    let saved = server.mock(|when, then| {
        when.method(PATCH)
            .path(format!("/v1/lifecycles/{ID}"))
            .header("If-Match", "\"7\"")
            .json_body(json!({ "pendingDefinition": definition() }));
        then.status(200)
            .json_body(lifecycle("Draft", 8, definition()));
    });

    let output = occtoo(
        &server,
        &["lifecycles", "edit", ID],
        &definition().to_string(),
    );

    assert_success(&output);
    saved.assert();
}

#[test]
fn lifecycles_discard_yes_sends_a_null_pending_definition() {
    let server = MockServer::start();
    lifecycle_is_read(&server, "Ready", 7);
    let discarded = server.mock(|when, then| {
        when.method(PATCH)
            .path(format!("/v1/lifecycles/{ID}"))
            .header("If-Match", "\"7\"")
            .json_body(json!({ "pendingDefinition": null }));
        then.status(200)
            .json_body(lifecycle("Ready", 8, Value::Null));
    });

    let output = occtoo(&server, &["lifecycles", "discard", ID, "--yes"], "");

    assert_success(&output);
    discarded.assert();
}

#[test]
fn lifecycles_preview_table_names_the_step_an_entry_is_stuck_at() {
    let server = MockServer::start();
    let previewed = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/card-definitions/product/lifecycles/preview")
            .json_body(json!({ "definition": definition(), "sampleSize": 5 }));
        then.status(200).json_body(json!({
            "samplingMethod": "EntryIdAscending",
            "requestedSampleSize": 5,
            "actualSampleSize": 1,
            "evaluatedAt": "2026-11-19T21:10:00.000Z",
            "definition": definition(),
            "sampleDistribution": { "complete": 0, "incomplete": 1, "notApplicable": 0 },
            "entries": [{
                "entryId": "sku-1",
                "assessment": {
                    "applicable": true,
                    "state": "Incomplete",
                    "firstIncompleteStepId": "0b0e5a39-6f3a-4f0e-8d53-6f1f0c9f2a10",
                    "steps": [{
                        "stepId": "0b0e5a39-6f3a-4f0e-8d53-6f1f0c9f2a10",
                        "slug": "basics",
                        "requirementsSatisfied": false,
                        "complete": false,
                        "locked": false,
                        "completionReason": null,
                        "rules": []
                    }]
                }
            }]
        }));
    });

    let output = occtoo(
        &server,
        &["lifecycles", "preview", "product", "--sample-size", "5"],
        &definition().to_string(),
    );

    assert_success(&output);
    previewed.assert();
    let tables = String::from_utf8_lossy(&output.stdout);
    assert!(tables.contains("sku-1"), "{tables}");
    assert!(tables.contains("basics"), "{tables}");
}

#[test]
fn lifecycles_activate_sends_a_request_id_and_waits_until_ready() {
    let server = MockServer::start();
    lifecycle_is_read(&server, "Ready", 7);
    let activated = server.mock(|when, then| {
        when.method(POST)
            .path(format!("/v1/lifecycles/{ID}/activations"))
            .header("If-Match", "\"7\"")
            .body_matches(r#"^\{"requestId":"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"\}$"#);
        then.status(202)
            .json_body(lifecycle("Initializing", 8, Value::Null));
    });
    let polled = server.mock(|when, then| {
        when.method(GET)
            .path(format!("/v1/lifecycles/{ID}/initialization"));
        then.status(200).json_body(json!({
            "lifecycleId": ID,
            "activeRevision": 1,
            "state": "Ready",
            "activationId": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
            "startedAt": "2026-11-19T21:10:00.000Z",
            "identifiedEntries": 200,
            "assessedEntries": 200,
            "projectedEntries": 200,
            "failedBatches": 0,
            "reported": true,
            "scanComplete": true
        }));
    });

    let output = occtoo(&server, &["lifecycles", "activate", ID], "");

    assert_success(&output);
    activated.assert();
    polled.assert();
    assert!(String::from_utf8_lossy(&output.stderr).contains("is ready"));
}

#[test]
fn lifecycles_delete_without_yes_and_without_a_terminal_deletes_nothing() {
    let server = MockServer::start();
    lifecycle_is_read(&server, "Draft", 7);
    let deleted = server.mock(|when, then| {
        when.method(DELETE);
        then.status(204);
    });

    let output = occtoo(&server, &["lifecycles", "delete", ID], "");

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--yes"));
    deleted.assert_calls(0);
}

#[test]
fn lifecycles_delete_yes_sends_the_etag_as_if_match() {
    let server = MockServer::start();
    lifecycle_is_read(&server, "Draft", 7);
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path(format!("/v1/lifecycles/{ID}"))
            .header("If-Match", "\"7\"");
        then.status(204);
    });

    let output = occtoo(&server, &["lifecycles", "delete", ID, "--yes"], "");

    assert_success(&output);
    deleted.assert();
}

#[test]
fn lifecycles_revision_json_keeps_the_definition() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path(format!("/v1/lifecycles/{ID}/revisions/3"));
        then.status(200).json_body(json!({
            "revision": 3,
            "definitionFormat": 1,
            "definition": definition(),
            "activationId": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
            "activatedAt": "2026-11-19T21:10:00.000Z",
            "activatedBy": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
            "readyAt": null
        }));
    });

    let output = occtoo(
        &server,
        &["lifecycles", "revision", ID, "3", "-o", "json"],
        "",
    );

    let revision = stdout_json(&output);
    assert_eq!(revision["revision"], 3);
    assert_eq!(revision["definition"], definition());
}

#[test]
fn lifecycles_assessment_finds_the_card_and_lists_every_rule() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path(format!("/v1/lifecycles/{ID}"));
        then.status(200)
            .json_body(lifecycle("Ready", 3, Value::Null));
    });
    let read = server.mock(|when, then| {
        when.method(GET).path(format!(
            "/v1/card-definitions/product/entries/sku-1/lifecycles/{ID}"
        ));
        then.status(200).json_body(json!({
            "lifecycleId": ID,
            "activeRevision": 2,
            "definition": definition(),
            "assessment": {
                "revision": 2,
                "evaluatedAt": "2026-11-20T13:58:35Z",
                "state": "Incomplete",
                "firstIncompleteStepId": "s1",
                "steps": [{
                    "stepId": "s1",
                    "slug": "basics",
                    "requirementsSatisfied": false,
                    "complete": false,
                    "locked": false,
                    "completionReason": null,
                    "rules": [{
                        "ruleId": "r1",
                        "slug": "has-title",
                        "severity": "Error",
                        "message": "A title is required",
                        "outcome": "Failed",
                        "skippedReason": null,
                        "evidence": null
                    }]
                }]
            }
        }));
    });

    let output = occtoo(&server, &["lifecycles", "assessment", ID, "sku-1"], "");

    assert_success(&output);
    read.assert();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Incomplete"), "{stdout}");
    assert!(stdout.contains("basics (incomplete)"), "{stdout}");
    assert!(stdout.contains("A title is required"), "{stdout}");
}
