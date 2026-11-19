use std::time::SystemTime;

use httpmock::prelude::*;
use occtoo::{Authority, Error, http_client};
use serde_json::json;

async fn server_with_device_code() -> MockServer {
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/oauth2/device/auth")
                .body_includes("client_id=cli");
            then.status(200).json_body(json!({
                "device_code": "dev",
                "user_code": "ABCD",
                "verification_uri": "https://example.test/device",
                "expires_in": 60,
                "interval": 0
            }));
        })
        .await;
    server
}

#[tokio::test]
async fn finish_device_login_confirmed_code_returns_fresh_session() {
    let server = server_with_device_code().await;
    let token = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/oauth2/token")
                .body_includes("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code")
                .body_includes("client_id=cli")
                .body_includes("device_code=dev");
            then.status(200).json_body(
                json!({ "access_token": "access", "refresh_token": "refresh", "expires_in": 3600 }),
            );
        })
        .await;
    let authority = Authority::new(http_client("test/0").unwrap(), server.base_url());

    let code = authority.start_device_login("cli").await.unwrap();
    let session = authority.finish_device_login("cli", &code).await.unwrap();

    token.assert_async().await;
    assert_eq!(session.access_token, "access");
    assert_eq!(session.refresh_token.as_deref(), Some("refresh"));
    assert!(session.is_fresh(SystemTime::now()));
}

#[tokio::test]
async fn finish_device_login_declined_code_fails_with_denied() {
    let server = server_with_device_code().await;
    server
        .mock_async(|when, then| {
            when.method(POST).path("/oauth2/token");
            then.status(400)
                .json_body(json!({ "error": "access_denied" }));
        })
        .await;
    let authority = Authority::new(http_client("test/0").unwrap(), server.base_url());

    let code = authority.start_device_login("cli").await.unwrap();
    let outcome = authority.finish_device_login("cli", &code).await;

    assert!(matches!(outcome, Err(Error::Denied { code, .. }) if code == "access_denied"));
}
