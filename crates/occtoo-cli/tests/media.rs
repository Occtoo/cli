#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use httpmock::prelude::*;
use serde_json::{Value, json};

/// `occtoo` with an API key against `server`, with no terminal.
fn command(server: &MockServer, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_occtoo"));
    command
        .args(args)
        .env("OCCTOO_API_URL", server.base_url())
        .env("OCCTOO_API_KEY", "key")
        .env_remove("OCCTOO_CLIENT_ID")
        .env_remove("OCCTOO_CLIENT_SECRET")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Runs `occtoo` against `server` with nothing on stdin.
fn occtoo(server: &MockServer, args: &[&str]) -> Output {
    command(server, args).stdin(Stdio::null()).output().unwrap()
}

/// Runs `occtoo` against `server`, piping `stdin` to it.
fn occtoo_piped(server: &MockServer, args: &[&str], stdin: &str) -> Output {
    let mut child = command(server, args).stdin(Stdio::piped()).spawn().unwrap();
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

/// An empty folder for one test, with `photos/shoes/front.jpg`, `photos/hero.jpg` and a hidden
/// file in it.
fn photos(test: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("photos/shoes")).unwrap();
    std::fs::write(root.join("photos/hero.jpg"), "HERO").unwrap();
    std::fs::write(root.join("photos/shoes/front.jpg"), "FRONT").unwrap();
    std::fs::write(root.join("photos/.DS_Store"), "x").unwrap();
    root.join("photos")
}

fn folder(id: &str, parent: Option<&str>, name: &str) -> Value {
    json!({
        "id": id,
        "parentId": parent,
        "displayName": name,
        "safeName": name.to_lowercase(),
        "path": name,
        "isSystem": parent.is_none(),
        "createdAt": "2026-11-19T20:58:35.123Z",
        "updatedAt": "2026-11-19T21:10:00.000Z"
    })
}

fn folders(server: &MockServer, items: Value) {
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/images/folders");
        then.status(200)
            .json_body(json!({ "items": items, "after": null, "totalCount": null }));
    });
}

fn stored(filename: &str, size: u64) -> Value {
    json!({
        "filename": filename,
        "mimeType": "image/jpeg",
        "size": size,
        "publicUrl": format!("https://cdn.example.test/{filename}"),
        "width": 10,
        "height": 10
    })
}

#[test]
fn media_upload_folder_mirrors_folders_skips_what_is_stored_and_confirms() {
    let server = MockServer::start();
    let photos = photos("upload_folder");
    folders(
        &server,
        json!([
            folder("root", None, "Images"),
            folder("f-photos", Some("root"), "Photos"),
            folder("f-shoes", Some("f-photos"), "Shoes"),
        ]),
    );
    server.mock(|when, then| {
        when.method(GET)
            .path("/v1/assets/images")
            .query_param("key", "hero")
            .query_param("key", "front");
        then.status(200).json_body(json!({
            "hero": {
                "status": "Completed",
                "filename": "hero.jpg",
                "mimeType": "image/jpeg",
                "size": 4,
                "publicUrl": "https://cdn.example.test/hero.jpg"
            }
        }));
    });
    let registered = server.mock(|when, then| {
        when.method(PUT).path("/v1/assets/images").json_body(json!({
            "folderId": "f-shoes",
            "assets": [{ "entryKey": "front", "filename": "front.jpg" }]
        }));
        then.status(200).json_body(json!({
            "initialized": { "front": {
                "uploadUrl": server.url("/blob/front.jpg?sig=1"),
                "expiresAt": "2026-11-20T13:30:00+00:00"
            }},
            "failed": {}
        }));
    });
    let sent = server.mock(|when, then| {
        when.method(PUT)
            .path("/blob/front.jpg")
            .query_param("sig", "1")
            .header("x-ms-blob-type", "BlockBlob")
            .header("content-length", "5")
            .header_missing("x-api-key")
            .header_missing("transfer-encoding")
            .body("FRONT");
        then.status(201);
    });
    let confirmed = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/assets/images/complete")
            .json_body(json!({ "assets": [{ "entryKey": "front", "filename": "front.jpg" }] }));
        then.status(200)
            .json_body(json!({ "completed": { "front": stored("front.jpg", 5) }, "failed": {} }));
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "upload",
            photos.to_str().unwrap(),
            "--to",
            "images",
            "--output",
            "json",
        ],
    );

    let outcomes = stdout_json(&output);
    registered.assert();
    sent.assert();
    confirmed.assert();
    assert_eq!(outcomes.as_array().unwrap().len(), 2);
    assert_eq!(outcomes[0]["key"], "hero");
    assert_eq!(outcomes[0]["status"], "skipped");
    assert_eq!(outcomes[1]["status"], "uploaded");
    assert_eq!(
        outcomes[1]["publicUrl"],
        "https://cdn.example.test/front.jpg"
    );
}

#[test]
fn media_upload_creates_the_folders_the_source_does_not_have() {
    let server = MockServer::start();
    let photos = photos("upload_missing_folder");
    folders(&server, json!([folder("root", None, "Images")]));
    let created_photos = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/images/folders")
            .json_body(json!({
                "parentId": "root", "displayName": "photos", "safeName": "photos"
            }));
        then.status(201)
            .json_body(folder("f-photos", Some("root"), "photos"));
    });
    let created_shoes = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/images/folders")
            .json_body(json!({
                "parentId": "f-photos", "displayName": "shoes", "safeName": "shoes"
            }));
        then.status(201)
            .json_body(folder("f-shoes", Some("f-photos"), "shoes"));
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/assets/images");
        then.status(200).json_body(json!({}));
    });
    let link = |file: &str| json!({ "uploadUrl": server.url(format!("/blob/{file}")), "expiresAt": "2026-11-20T13:30:00+00:00" });
    let hero = server.mock(|when, then| {
        when.method(PUT).path("/v1/assets/images").json_body(json!({
            "folderId": "f-photos",
            "assets": [{ "entryKey": "hero", "filename": "hero.jpg" }]
        }));
        then.status(200)
            .json_body(json!({ "initialized": { "hero": link("hero.jpg") }, "failed": {} }));
    });
    let front = server.mock(|when, then| {
        when.method(PUT).path("/v1/assets/images").json_body(json!({
            "folderId": "f-shoes",
            "assets": [{ "entryKey": "front", "filename": "front.jpg" }]
        }));
        then.status(200)
            .json_body(json!({ "initialized": { "front": link("front.jpg") }, "failed": {} }));
    });
    server.mock(|when, then| {
        when.method(PUT).path_prefix("/blob/");
        then.status(201);
    });
    server.mock(|when, then| {
        when.method(POST).path("/v1/assets/images/complete");
        then.status(200).json_body(json!({
            "completed": { "hero": stored("hero.jpg", 4), "front": stored("front.jpg", 5) },
            "failed": {}
        }));
    });
    let arguments = [
        "media",
        "upload",
        photos.to_str().unwrap(),
        "--to",
        "images",
    ];

    let planned = occtoo(&server, &[&arguments[..], &["--dry-run"]].concat());
    assert!(
        String::from_utf8_lossy(&planned.stderr)
            .contains("Would create the folders: photos, photos/shoes")
    );
    created_photos.assert_calls(0);

    let output = occtoo(&server, &[&arguments[..], &["--output", "json"]].concat());

    let outcomes = stdout_json(&output);
    created_photos.assert();
    created_shoes.assert();
    hero.assert();
    front.assert();
    assert_eq!(outcomes.as_array().unwrap().len(), 2);
    assert_eq!(outcomes[1]["status"], "uploaded");
}

#[test]
fn media_upload_dry_run_flatten_plans_without_writing() {
    let server = MockServer::start();
    let photos = photos("upload_dry_run");
    folders(
        &server,
        json!([
            folder("root", None, "Images"),
            folder("f1", Some("root"), "Spring")
        ]),
    );
    server.mock(|when, then| {
        when.method(GET).path("/v1/assets/images");
        then.status(200).json_body(json!({}));
    });
    let written = server.mock(|when, then| {
        when.method(PUT);
        then.status(500);
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "upload",
            photos.to_str().unwrap(),
            "--to",
            "images/spring",
            "--flatten",
            "--dry-run",
            "--output",
            "json",
        ],
    );

    let plan = stdout_json(&output);
    written.assert_calls(0);
    assert_eq!(plan[1]["key"], "front");
    assert_eq!(plan[1]["folder"], "spring");
    assert_eq!(plan[1]["action"], "new");
}

#[test]
fn media_upload_without_destination_or_terminal_names_the_flag() {
    let server = MockServer::start();
    let photos = photos("upload_no_destination");

    let output = occtoo(&server, &["media", "upload", photos.to_str().unwrap()]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--to <SOURCE>"));
}

/// A conversion job `j1` with this status, result and error.
fn job(status: &str, result: Value, error: Value) -> Value {
    json!({
        "id": "j1",
        "status": status,
        "position": null,
        "queuedAt": "2026-11-20T12:30:00+00:00",
        "result": result,
        "error": error
    })
}

#[test]
fn media_convert_preset_saves_the_result_next_to_the_image() {
    let server = MockServer::start();
    let image = photos("convert").join("hero.jpg");
    server.mock(|when, then| {
        when.method(POST)
            .path("/v1/image-conversions")
            .json_body(json!({ "filename": "hero.jpg" }));
        then.status(201).json_body(json!({
            "id": "c1",
            "uploadUrl": server.url("/originals/hero.jpg"),
            "uploadExpiresAt": "2026-11-20T13:30:00+00:00",
            "maxFileSize": 1000
        }));
    });
    let sent = server.mock(|when, then| {
        when.method(PUT)
            .path("/originals/hero.jpg")
            .header("x-ms-blob-type", "BlockBlob")
            .header("content-length", "4")
            .body("HERO");
        then.status(201);
    });
    let converted = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/image-conversions/c1/convert")
            .json_body(json!({ "preset": "thumb" }));
        then.status(202)
            .json_body(job("Queued", Value::Null, Value::Null));
    });
    let read = server.mock(|when, then| {
        when.method(GET).path("/v1/image-conversions/jobs/j1");
        then.status(200).json_body(job(
            "Completed",
            json!({
                "url": server.url("/results/hero.webp"),
                "expiresAt": "2026-11-20T13:30:00+00:00",
                "filename": "hero.webp",
                "contentType": "image/webp",
                "size": 4
            }),
            Value::Null,
        ));
    });
    server.mock(|when, then| {
        when.method(GET).path("/results/hero.webp");
        then.status(200).body("WEBP");
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "convert",
            image.to_str().unwrap(),
            "--preset",
            "thumb",
        ],
    );

    let result = image.with_file_name("hero-thumb.webp");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    sent.assert();
    converted.assert();
    read.assert();
    assert_eq!(std::fs::read_to_string(&result).unwrap(), "WEBP");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        result.to_str().unwrap()
    );
}

#[test]
fn media_convert_failed_job_reports_its_error() {
    let server = MockServer::start();
    let image = photos("convert_failed").join("hero.jpg");
    server.mock(|when, then| {
        when.method(POST).path("/v1/image-conversions");
        then.status(201).json_body(json!({
            "id": "c1",
            "uploadUrl": server.url("/originals/hero.jpg"),
            "uploadExpiresAt": "2026-11-20T13:30:00+00:00",
            "maxFileSize": 1000
        }));
    });
    server.mock(|when, then| {
        when.method(PUT).path("/originals/hero.jpg");
        then.status(201);
    });
    server.mock(|when, then| {
        when.method(POST).path("/v1/image-conversions/c1/convert");
        then.status(202)
            .json_body(job("Queued", Value::Null, Value::Null));
    });
    let read = server.mock(|when, then| {
        when.method(GET).path("/v1/image-conversions/jobs/j1");
        then.status(200).json_body(job(
            "Failed",
            Value::Null,
            json!("The uploaded file can't be converted."),
        ));
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "convert",
            image.to_str().unwrap(),
            "--preset",
            "thumb",
        ],
    );

    assert!(!output.status.success());
    read.assert();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("conversion `thumb` failed"), "{stderr}");
    assert!(
        stderr.contains("The uploaded file can't be converted."),
        "{stderr}"
    );
    assert!(output.stdout.is_empty());
    assert!(!image.with_file_name("hero-thumb.webp").exists());
}

#[test]
fn media_convert_parameters_sends_the_new_settings() {
    let server = MockServer::start();
    let image = photos("convert_parameters").join("hero.jpg");
    server.mock(|when, then| {
        when.method(POST).path("/v1/image-conversions");
        then.status(201).json_body(json!({
            "id": "c1",
            "uploadUrl": server.url("/originals/hero.jpg"),
            "uploadExpiresAt": "2026-11-20T13:30:00+00:00",
            "maxFileSize": 1000
        }));
    });
    server.mock(|when, then| {
        when.method(PUT).path("/originals/hero.jpg");
        then.status(201);
    });
    server.mock(|when, then| {
        when.method(GET).path("/v1/image-conversions/jobs/j1");
        then.status(200).json_body(job(
            "Completed",
            json!({
                "url": server.url("/results/hero.webp"),
                "expiresAt": "2026-11-20T13:30:00+00:00",
                "filename": "hero.webp",
                "contentType": "image/webp",
                "size": 4
            }),
            Value::Null,
        ));
    });
    server.mock(|when, then| {
        when.method(GET).path("/results/hero.webp");
        then.status(200).body("WEBP");
    });
    let converted = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/image-conversions/c1/convert")
            .json_body(json!({ "parameters": {
                "mode": "FillBackground",
                "targetSize": null,
                "aspectRatio": "1:1",
                "paddingPercent": 10,
                "background": null,
                "outputFormat": "Webp",
                "quality": 85,
                "enlarge": false,
                "trim": true,
                "minimumSize": 1200,
                "metadata": "None",
                "colorProfile": "Srgb"
            }}));
        then.status(202)
            .json_body(job("Queued", Value::Null, Value::Null));
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "convert",
            image.to_str().unwrap(),
            "--mode",
            "fill-background",
            "--padding",
            "10",
            "--trim",
            "--minimum-size",
            "1200",
            "--metadata",
            "none",
            "--color-profile",
            "srgb",
        ],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    converted.assert();
    let result = image.with_file_name("hero-converted.webp");
    assert_eq!(std::fs::read_to_string(&result).unwrap(), "WEBP");
}

#[test]
fn media_convert_preset_with_a_parameter_flag_is_rejected() {
    let server = MockServer::start();
    let image = photos("convert_preset_and_flag").join("hero.jpg");

    let output = occtoo(
        &server,
        &[
            "media",
            "convert",
            image.to_str().unwrap(),
            "--preset",
            "thumb",
            "--trim",
        ],
    );

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn media_presets_show_reads_a_preset_without_target_size() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/conversion-presets/packshot");
        then.status(200).json_body(json!({
            "id": "packshot",
            "displayName": "Packshot",
            "description": null,
            "version": 1,
            "parameters": {
                "mode": "FillBackground",
                "targetSize": null,
                "aspectRatio": "1:1",
                "paddingPercent": 10,
                "background": null,
                "outputFormat": "Png",
                "quality": 100,
                "enlarge": false,
                "trim": true,
                "minimumSize": 1200,
                "metadata": "Copyright",
                "colorProfile": "Srgb"
            },
            "createdAt": "2026-12-01T10:00:00+00:00",
            "updatedAt": "2026-12-01T10:00:00+00:00"
        }));
    });

    let json = occtoo(
        &server,
        &["media", "presets", "show", "packshot", "--output", "json"],
    );
    let table = occtoo(&server, &["media", "presets", "show", "packshot"]);

    let preset = stdout_json(&json);
    assert_eq!(preset["parameters"]["targetSize"], Value::Null);
    assert_eq!(preset["parameters"]["trim"], json!(true));
    assert_eq!(preset["parameters"]["colorProfile"], "Srgb");
    let stdout = String::from_utf8_lossy(&table.stdout);
    assert!(table.status.success(), "{stdout}");
    assert!(stdout.contains("FillBackground"), "{stdout}");
}

#[test]
fn media_presets_edit_keeps_settings_it_does_not_know() {
    let server = MockServer::start();
    let parameters = json!({
        "mode": "Fit",
        "targetSize": 1600,
        "aspectRatio": "1:1",
        "paddingPercent": null,
        "background": null,
        "outputFormat": "Webp",
        "quality": 85,
        "enlarge": false,
        "trim": false,
        "minimumSize": null,
        "metadata": "Copyright",
        "colorProfile": "None",
        "sharpen": true
    });
    let preset = |name: &str| {
        json!({
            "id": "web-large",
            "displayName": name,
            "version": 3,
            "parameters": parameters,
            "createdAt": "2026-12-01T10:00:00+00:00",
            "updatedAt": "2026-12-01T10:00:00+00:00"
        })
    };
    server.mock(|when, then| {
        when.method(GET).path("/v1/conversion-presets/web-large");
        then.status(200).json_body(preset("Web"));
    });
    let replaced = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/conversion-presets/web-large")
            .json_body(json!({ "displayName": "Web large", "parameters": parameters }));
        then.status(200).json_body(preset("Web large"));
    });

    let output = occtoo_piped(
        &server,
        &["media", "presets", "edit", "web-large", "--output", "json"],
        r#"{"displayName": "Web large"}"#,
    );

    replaced.assert();
    assert_eq!(stdout_json(&output)["parameters"]["sharpen"], json!(true));
}

fn fit_parameters() -> Value {
    json!({
        "mode": "Fit",
        "targetSize": 1600,
        "aspectRatio": "1:1",
        "paddingPercent": null,
        "background": null,
        "outputFormat": "Webp",
        "quality": 85,
        "enlarge": false,
        "trim": false,
        "minimumSize": null,
        "metadata": "Copyright",
        "colorProfile": "None"
    })
}

fn web_large(name: &str, description: Value) -> Value {
    json!({
        "id": "web-large",
        "displayName": name,
        "description": description,
        "version": 1,
        "parameters": fit_parameters(),
        "createdAt": "2026-12-01T10:00:00+00:00",
        "updatedAt": "2026-12-01T10:00:00+00:00"
    })
}

#[test]
fn media_presets_edit_keeps_the_description() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/conversion-presets/web-large");
        then.status(200)
            .json_body(web_large("Web", json!("Product pages")));
    });
    let replaced = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/conversion-presets/web-large")
            .json_body(json!({
                "displayName": "Web large",
                "description": "Product pages",
                "parameters": fit_parameters()
            }));
        then.status(200)
            .json_body(web_large("Web large", json!("Product pages")));
    });

    let output = occtoo_piped(
        &server,
        &["media", "presets", "edit", "web-large", "--output", "json"],
        r#"{"displayName": "Web large"}"#,
    );

    replaced.assert();
    assert_eq!(stdout_json(&output)["description"], "Product pages");
}

#[test]
fn media_presets_edit_null_description_clears_it() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/conversion-presets/web-large");
        then.status(200)
            .json_body(web_large("Web", json!("Product pages")));
    });
    let replaced = server.mock(|when, then| {
        when.method(PUT)
            .path("/v1/conversion-presets/web-large")
            .json_body(json!({
                "displayName": "Web",
                "parameters": fit_parameters()
            }));
        then.status(200).json_body(web_large("Web", Value::Null));
    });

    let output = occtoo_piped(
        &server,
        &["media", "presets", "edit", "web-large", "--output", "json"],
        r#"{"description": null}"#,
    );

    replaced.assert();
    assert_eq!(stdout_json(&output)["description"], Value::Null);
}

#[test]
fn media_presets_create_from_file_sends_the_description() {
    let server = MockServer::start();
    let created = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/conversion-presets")
            .json_body(json!({
                "id": "web-large",
                "displayName": "Web large",
                "description": "Product pages",
                "parameters": fit_parameters()
            }));
        then.status(201)
            .json_body(web_large("Web large", json!("Product pages")));
    });
    let preset = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("preset_with_description.json");
    std::fs::write(
        &preset,
        json!({
            "id": "web-large",
            "displayName": "Web large",
            "description": "Product pages",
            "parameters": fit_parameters()
        })
        .to_string(),
    )
    .unwrap();

    let output = occtoo(
        &server,
        &[
            "media",
            "presets",
            "create",
            "--file",
            preset.to_str().unwrap(),
        ],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    created.assert();
}

#[test]
fn media_show_lists_a_key_without_an_asset_as_not_found() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/v1/assets/images");
        then.status(200).json_body(json!({
            "hero": {
                "status": "Completed",
                "filename": "hero.jpg",
                "mimeType": "image/jpeg",
                "size": 4,
                "publicUrl": "https://cdn.example.test/hero.jpg"
            }
        }));
    });

    let output = occtoo(&server, &["media", "show", "images", "hero", "gone"]);

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("https://cdn.example.test/hero.jpg"));
    assert!(stdout.contains("not found"));
}

#[test]
fn media_delete_needs_yes_without_a_terminal() {
    let server = MockServer::start();
    let deleted = server.mock(|when, then| {
        when.method(DELETE)
            .path("/v1/assets/images")
            .query_param("key", "hero");
        then.status(204);
    });

    let refused = occtoo(&server, &["media", "delete", "images", "hero"]);
    assert!(!refused.status.success());
    deleted.assert_calls(0);

    let done = occtoo(&server, &["media", "delete", "images", "hero", "--yes"]);
    assert!(done.status.success());
    deleted.assert_calls(1);
}

fn property(id: &str, kind: &str, delimiter: Option<&str>) -> Value {
    json!({
        "id": id,
        "displayName": id,
        "description": null,
        "type": kind,
        "delimiter": delimiter,
        "state": "Active"
    })
}

fn properties(server: &MockServer) {
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/images/properties");
        then.status(200).json_body(json!({
            "items": [
                property("occtoosysfilename", "Text", None),
                property("title", "LocalizedText", None),
                property("tags", "List", Some("|")),
                property("photographer", "Text", None)
            ],
            "after": null,
            "totalCount": null
        }));
    });
}

#[test]
fn media_upload_metadata_sets_properties_keys_and_describes_stored_files_too() {
    let server = MockServer::start();
    let photos = photos("upload_metadata");
    let metadata = photos.join("photos.csv");
    std::fs::write(
        &metadata,
        "file;key;title(en);tags\nshoes/front.jpg;sku-1-front;Front view;shoe|summer\nhero.jpg;;Hero;\n",
    )
    .unwrap();
    folders(&server, json!([folder("root", None, "Images")]));
    properties(&server);
    server.mock(|when, then| {
        when.method(GET).path("/v1/assets/images");
        then.status(200).json_body(json!({
            "hero": {
                "status": "Completed",
                "filename": "hero.jpg",
                "mimeType": "image/jpeg",
                "size": 4,
                "publicUrl": "https://cdn.example.test/hero.jpg"
            }
        }));
    });
    let described = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/images").json_body(
            json!({ "entries": [{ "id": "hero", "properties": [
                { "id": "photographer", "value": "Ann Lee" },
                { "id": "title", "value": "Hero", "language": "en" }
            ]}]}),
        );
        then.status(202).json_body(json!({
            "correlationId": "83b538a7-df7c-4cf4-b988-cd3b71c4cd90",
            "sourceId": "images",
            "acceptedAt": "2026-11-20T13:58:35Z",
            "acceptedEntryCount": 1,
            "newPropertiesFound": []
        }));
    });
    let registered = server.mock(|when, then| {
        when.method(PUT).path("/v1/assets/images").json_body(json!({
            "folderId": null,
            "assets": [{ "entryKey": "sku-1-front", "filename": "front.jpg", "properties": [
                { "id": "photographer", "value": "Ann Lee" },
                { "id": "title", "value": "Front view", "language": "en" },
                { "id": "tags", "value": ["shoe", "summer"] }
            ]}]
        }));
        then.status(200).json_body(json!({
            "initialized": { "sku-1-front": {
                "uploadUrl": server.url("/blob/front.jpg"),
                "expiresAt": "2026-11-20T13:30:00+00:00"
            }},
            "failed": {}
        }));
    });
    server.mock(|when, then| {
        when.method(PUT).path("/blob/front.jpg");
        then.status(201);
    });
    let confirmed = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/assets/images/complete")
            .json_body(
                json!({ "assets": [{ "entryKey": "sku-1-front", "filename": "front.jpg" }] }),
            );
        then.status(200).json_body(
            json!({ "completed": { "sku-1-front": stored("front.jpg", 5) }, "failed": {} }),
        );
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "upload",
            photos.to_str().unwrap(),
            "--to",
            "images",
            "--flatten",
            "--metadata",
            metadata.to_str().unwrap(),
            "--set",
            "photographer=Ann Lee",
            "--output",
            "json",
        ],
    );

    let outcomes = stdout_json(&output);
    assert!(String::from_utf8_lossy(&output.stderr).contains("it is the metadata file"));
    described.assert();
    registered.assert();
    confirmed.assert();
    assert_eq!(outcomes.as_array().unwrap().len(), 2);
    assert_eq!(outcomes[0]["status"], "properties set");
    assert_eq!(outcomes[1]["key"], "sku-1-front");
    assert_eq!(outcomes[1]["status"], "uploaded");
}

#[test]
fn media_upload_metadata_that_does_not_fit_stops_before_anything_is_written() {
    let server = MockServer::start();
    let photos = photos("upload_metadata_unfit");
    let metadata = photos.with_file_name("unfit.csv");
    std::fs::write(&metadata, "file,colour\nhero.jpg,red\n").unwrap();
    folders(&server, json!([folder("root", None, "Images")]));
    properties(&server);
    let put = server.mock(|when, then| {
        when.method(PUT);
        then.status(500);
    });
    let posted = server.mock(|when, then| {
        when.method(POST);
        then.status(500);
    });

    let output = occtoo(
        &server,
        &[
            "media",
            "upload",
            photos.to_str().unwrap(),
            "--to",
            "images",
            "--flatten",
            "--metadata",
            metadata.to_str().unwrap(),
        ],
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("no property `colour`"), "{stderr}");
    put.assert_calls(0);
    posted.assert_calls(0);
}

#[test]
fn media_manifest_writes_a_row_per_file_and_a_column_per_property() {
    let server = MockServer::start();
    let photos = photos("manifest");
    folders(&server, json!([folder("root", None, "Images")]));
    properties(&server);

    let output = occtoo(
        &server,
        &[
            "media",
            "manifest",
            photos.to_str().unwrap(),
            "--to",
            "images",
            "--languages",
            "en,sv",
        ],
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[0], "file,key,title(en),title(sv),tags,photographer");
    assert_eq!(lines.len(), 3);
    assert!(lines[1].ends_with("photos/hero.jpg,hero,,,,"), "{stdout}");
    assert!(
        lines[2].ends_with("photos/shoes/front.jpg,front,,,,"),
        "{stdout}"
    );
}
