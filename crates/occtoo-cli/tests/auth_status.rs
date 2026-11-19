use std::process::Command;

use httpmock::prelude::*;
use serde_json::json;

#[test]
fn auth_status_application_credentials_reaches_api_with_token_and_trace_context() {
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.method(POST)
            .path("/oauth2/token")
            .body_includes("grant_type=client_credentials")
            .body_includes("client_id=app")
            .body_includes("client_secret=shh")
            .body_includes("audience=https%3A%2F%2Fapi.occtoo.com");
        then.status(200).json_body(
            json!({ "access_token": "tok", "expires_in": 3600, "token_type": "bearer" }),
        );
    });
    let sources = server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources")
            .header("authorization", "Bearer tok")
            .header_prefix("user-agent", "occtoo-cli/")
            .header_prefix("traceparent", "00-")
            .header_suffix("traceparent", "-01");
        then.status(200)
            .json_body(json!({ "items": [], "after": null, "totalCount": null }));
    });

    let output = Command::new(env!("CARGO_BIN_EXE_occtoo"))
        .args(["auth", "status"])
        .env("OCCTOO_API_URL", server.base_url())
        .env("OCCTOO_AUTH_URL", server.base_url())
        .env("OCCTOO_CLIENT_ID", "app")
        .env("OCCTOO_CLIENT_SECRET", "shh")
        .env_remove("OCCTOO_API_KEY")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    token.assert();
    sources.assert();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "Authenticated as application app\n"
    );
}

#[test]
fn auth_status_rejected_api_key_fails_with_trace_id() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/sources")
            .header("x-api-key", "bad");
        then.status(401).body("unauthorized");
    });

    let output = Command::new(env!("CARGO_BIN_EXE_occtoo"))
        .args(["auth", "status"])
        .env("OCCTOO_API_URL", server.base_url())
        .env("OCCTOO_API_KEY", "bad")
        .env_remove("OCCTOO_CLIENT_ID")
        .env_remove("OCCTOO_CLIENT_SECRET")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("401") && stderr.contains("trace id"),
        "{stderr}"
    );
}
