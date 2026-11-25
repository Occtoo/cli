#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

fn source(id: &str, description: &str) -> Value {
    json!({
        "id": id,
        "name": id,
        "description": description,
        "status": "Active",
        "type": "Generic",
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

fn receipt(count: usize) -> Value {
    json!({
        "correlationId": "83b538a7-df7c-4cf4-b988-cd3b71c4cd90",
        "sourceId": "demoProducts",
        "acceptedAt": "2026-11-20T10:15:30Z",
        "acceptedEntryCount": count,
        "newPropertiesFound": []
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

#[test]
fn demo_seed_json_creates_sources_properties_and_entries() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path_matches(r"^/v1/sources/demo\w+$");
        then.status(404).json_body(json!({ "title": "Not Found" }));
    });
    let created = server.mock(|when, then| {
        when.method(POST).path("/v1/sources").json_body_includes(
            r#"{"id": "demoProducts", "description": "Demo data from the Occtoo CLI: profile ecommerce, 2 entries"}"#,
        );
        then.status(201).json_body(source("demoProducts", ""));
    });
    let created_others = server.mock(|when, then| {
        when.method(POST).path("/v1/sources");
        then.status(201).json_body(source("demoOther", ""));
    });
    let properties = server.mock(|when, then| {
        when.method(PUT)
            .path_matches(r"^/v1/sources/demo\w+/properties/\w+$");
        then.status(200).json_body(json!({
            "id": "name",
            "displayName": "Name",
            "description": null,
            "type": "Text",
            "delimiter": null,
            "state": "Active"
        }));
    });
    let products = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/demoProducts")
            .json_body_includes(
                r#"{"entries": [{"id": "product-00001"}, {"id": "product-00002"}]}"#,
            );
        then.status(202).json_body(receipt(2));
    });
    let variants = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/demoVariants")
            .json_body_includes(
                r#"{"entries": [{"id": "variant-00001", "properties": [{"id": "productId", "value": "product-00001"}]}]}"#,
            );
        then.status(202).json_body(receipt(3));
    });
    let others = server.mock(|when, then| {
        when.method(POST)
            .path_matches(r"^/v1/sources/demo(Prices|Stock)$");
        then.status(202).json_body(receipt(1));
    });

    let output = occtoo(
        &server,
        &["demo", "seed", "ecommerce", "--output", "json"],
        r#"{"entries": {"demoProducts": 2, "demoVariants": 3, "demoPrices": 1, "demoStock": 1}}"#,
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    created.assert();
    created_others.assert_calls(3);
    properties.assert_calls(21);
    products.assert();
    variants.assert();
    others.assert_calls(2);
    let seeded: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        seeded[0],
        json!({ "sourceId": "demoProducts", "entries": 2 })
    );
}

#[test]
fn demo_seed_existing_source_of_the_user_is_left_untouched() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/demoProducts");
        then.status(200)
            .json_body(source("demoProducts", "Our real products"));
    });
    let written = server.mock(|when, then| {
        when.any_request().method(POST);
        then.status(500);
    });

    let output = occtoo(&server, &["demo", "seed", "ecommerce"], "{}");

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("was not created by"));
    written.assert_calls(0);
}

#[test]
fn demo_cleanup_purges_and_deletes_only_what_seed_created() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/demoProducts");
        then.status(200).json_body(source(
            "demoProducts",
            "Demo data from the Occtoo CLI: profile ecommerce, 5 entries",
        ));
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/demoVariants");
        then.status(200)
            .json_body(source("demoVariants", "Our own variants"));
    });
    server.mock(|when, then| {
        when.method(GET)
            .path_matches(r"^/v1/sources/demo(Prices|Stock)$");
        then.status(404).json_body(json!({ "title": "Not Found" }));
    });
    let purged = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/demoProducts/purge");
        then.status(202).json_body(source("demoProducts", ""));
    });
    let deleted = server.mock(|when, then| {
        when.method(DELETE).path("/v1/sources/demoProducts");
        then.status(204);
    });
    let other = server.mock(|when, then| {
        when.path_prefix("/v1/sources/demoVariants/");
        then.status(500);
    });
    let other_deleted = server.mock(|when, then| {
        when.method(DELETE).path("/v1/sources/demoVariants");
        then.status(500);
    });

    let refused = occtoo(&server, &["demo", "cleanup", "ecommerce"], "");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    purged.assert_calls(0);
    deleted.assert_calls(0);

    let output = occtoo(
        &server,
        &["demo", "cleanup", "ecommerce", "--yes", "--output", "json"],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    purged.assert_calls(1);
    deleted.assert_calls(1);
    other.assert_calls(0);
    other_deleted.assert_calls(0);
    assert!(
        stderr.contains("`demoVariants` was not created by"),
        "{stderr}"
    );
    let cleaned: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        cleaned,
        json!([
            { "sourceId": "demoProducts", "status": "deleted" },
            { "sourceId": "demoVariants", "status": "left alone" }
        ])
    );
}

#[test]
fn demo_cleanup_source_in_use_is_reported_and_fails() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/demoCampaigns");
        then.status(200).json_body(source(
            "demoCampaigns",
            "Demo data from the Occtoo CLI: profile marketing, 20 entries",
        ));
    });
    server.mock(|when, then| {
        when.method(GET)
            .path_matches(r"^/v1/sources/demo(Customers|Orders)$");
        then.status(404).json_body(json!({ "title": "Not Found" }));
    });
    server.mock(|when, then| {
        when.method(POST).path("/v1/sources/demoCampaigns/purge");
        then.status(202).json_body(source("demoCampaigns", ""));
    });
    server.mock(|when, then| {
        when.method(DELETE).path("/v1/sources/demoCampaigns");
        then.status(409).json_body(
            json!({ "title": "Conflict", "detail": "A card definition uses the source." }),
        );
    });

    let output = occtoo(&server, &["demo", "cleanup", "marketing", "--yes"], "");

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("A card definition uses the source."));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("1 demo source(s) could not be deleted")
    );
}
