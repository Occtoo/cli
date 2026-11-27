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

fn current() -> Value {
    json!({
        "defaultLanguage": "en",
        "items": [{ "code": "en", "name": "English" }, { "code": "sv", "name": null }]
    })
}

fn read(server: &MockServer) {
    server.mock(|when, then| {
        when.method(GET).path("/v1/languages");
        then.status(200).json_body(current());
    });
}

#[test]
fn languages_set_adds_to_what_is_there_and_marks_the_default() {
    let server = MockServer::start();
    read(&server);
    let wanted = json!({
        "defaultLanguage": "de",
        "items": [
            { "code": "en", "name": "English" },
            { "code": "sv", "name": null },
            { "code": "de", "name": "German" }
        ]
    });
    let saved = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/languages")
            .json_body(wanted.clone());
        then.status(200).json_body(wanted.clone());
    });

    let output = occtoo(
        &server,
        &["languages", "set", "de", "--name", "German", "--default"],
        "",
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    saved.assert();
    assert!(stdout.contains("German"), "{stdout}");
}

#[test]
fn languages_remove_needs_yes_and_refuses_the_default() {
    let server = MockServer::start();
    read(&server);
    let saved = server.mock(|when, then| {
        when.method(PUT).path("/v1/languages").json_body(json!({
            "defaultLanguage": "en",
            "items": [{ "code": "en", "name": "English" }]
        }));
        then.status(200).json_body(current());
    });

    let unconfirmed = occtoo(&server, &["languages", "remove", "sv"], "");
    let default = occtoo(&server, &["languages", "remove", "en", "--yes"], "");
    assert!(!unconfirmed.status.success());
    assert!(!default.status.success());
    assert!(String::from_utf8_lossy(&default.stderr).contains("--default"));
    saved.assert_calls(0);

    let done = occtoo(&server, &["languages", "remove", "sv", "--yes"], "");
    assert!(done.status.success());
    saved.assert_calls(1);
}

#[test]
fn languages_replace_asks_before_it_removes_a_language() {
    let server = MockServer::start();
    read(&server);
    let wanted = r#"{"defaultLanguage": "en", "items": [{"code": "en", "name": "English"}]}"#;
    let saved = server.mock(|when, then| {
        when.method(PUT).path("/v1/languages");
        then.status(200).json_body(current());
    });

    let unconfirmed = occtoo(&server, &["languages", "replace"], wanted);
    assert!(!unconfirmed.status.success());
    assert!(String::from_utf8_lossy(&unconfirmed.stderr).contains("Remove the languages sv"));
    saved.assert_calls(0);

    let done = occtoo(&server, &["languages", "replace", "--yes"], wanted);
    assert!(done.status.success());
    saved.assert_calls(1);
}
