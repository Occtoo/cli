#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use httpmock::prelude::*;
use serde_json::{Value, json};

fn occtoo(env: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_occtoo"))
        .args(["whoami", "--output", "json"])
        .env_remove("OCCTOO_API_KEY")
        .env_remove("OCCTOO_CLIENT_ID")
        .env_remove("OCCTOO_CLIENT_SECRET")
        .envs(env.iter().copied())
        .output()
        .unwrap()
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
fn whoami_application_credentials_prints_identity_from_the_token() {
    let server = MockServer::start();
    let claims = json!({ "azp": "app", "external_org_id": "tenant-1", "scope": "sources:read" });
    let token = format!("h.{}.s", URL_SAFE_NO_PAD.encode(claims.to_string()));
    server.mock(|when, then| {
        when.method(POST).path("/oauth2/token");
        then.status(200)
            .json_body(json!({ "access_token": token, "expires_in": 3600 }));
    });

    let output = occtoo(&[
        ("OCCTOO_AUTH_URL", &server.base_url()),
        ("OCCTOO_CLIENT_ID", "app"),
        ("OCCTOO_CLIENT_SECRET", "shh"),
    ]);

    let identity = stdout_json(&output);
    assert_eq!(identity["method"], "application");
    assert_eq!(identity["applicationId"], "app");
    assert_eq!(identity["organization"]["id"], "tenant-1");
    assert_eq!(identity["permissions"], json!(["sources:read"]));
    assert_eq!(identity["userId"], Value::Null);
}

#[test]
fn whoami_api_key_prints_the_method_without_calling_anything() {
    let output = occtoo(&[("OCCTOO_API_KEY", "key")]);

    let identity = stdout_json(&output);
    assert_eq!(identity["method"], "api-key");
    assert_eq!(identity["organization"], Value::Null);
}
