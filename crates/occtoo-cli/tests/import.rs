#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use apache_avro::types::{Record, Value as AvroValue};
use apache_avro::{Schema, Writer};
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

/// A file for one test, with `content` in it.
fn file(name: &str, content: &[u8]) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, content).unwrap();
    path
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

fn properties(server: &MockServer, items: Value) {
    server.mock(|when, then| {
        when.method(GET).path("/v1/sources/products/properties");
        then.status(200)
            .json_body(json!({ "items": items, "after": null, "totalCount": null }));
    });
}

fn accepted(count: usize) -> Value {
    json!({
        "correlationId": "83b538a7-df7c-4cf4-b988-cd3b71c4cd90",
        "sourceId": "products",
        "acceptedAt": "2026-11-20T13:58:35Z",
        "acceptedEntryCount": count,
        "newPropertiesFound": []
    })
}

#[test]
fn sources_import_csv_sends_typed_entries_and_lists_the_rows_left_out() {
    let server = MockServer::start();
    properties(
        &server,
        json!([
            property("name", "LocalizedText", None),
            property("price", "Decimal", None),
            property("tags", "List", Some("|")),
        ]),
    );
    let csv = file(
        "import.csv",
        "\u{feff}sku;name(en);price;tags\n\
         sku-1;Chair;12.5;a|b\n\
         sku 2;Stool;1;x\n\
         sku-3;Table;abc;\n\
         ;;;\n\
         sku-4;Lamp;7;c\n"
            .as_bytes(),
    );
    let refused = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/products")
            .body_includes("sku-4");
        then.status(400).json_body(json!({
            "title": "Invalid typed ingest payload",
            "errors": { "entries[1].properties[0].language": ["Language 'en' is not allowed."] }
        }));
    });
    let sent = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/products").json_body(
            json!({ "entries": [{ "id": "sku-1", "properties": [
                { "id": "name", "value": "Chair", "language": "en" },
                { "id": "price", "value": 12.5 },
                { "id": "tags", "value": ["a", "b"] },
            ]}]}),
        );
        then.status(202).json_body(accepted(1));
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "import",
            "products",
            csv.to_str().unwrap(),
            "--yes",
            "--output",
            "json",
        ],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    refused.assert();
    sent.assert();
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("3 row(s) were not imported"), "{stderr}");
    let imported: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(imported["rows"], 4);
    assert_eq!(imported["accepted"], 1);
    assert_eq!(imported["failed"], 3);
    let errors: Vec<Value> = std::fs::read_to_string(imported["errorsFile"].as_str().unwrap())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(errors.len(), 3);
    assert_eq!(errors[0]["row"], 3);
    assert_eq!(errors[0]["id"], "sku 2");
    assert_eq!(errors[1]["errors"][0], "price: `abc` is not a number");
    assert_eq!(errors[2]["row"], 6);
    assert_eq!(errors[2]["errors"][0], "Language 'en' is not allowed.");
}

/// The fixture has a header in row 1, `sku-1` with a number, a date and a boolean in row 2,
/// nothing in row 3 and `sku-2` with empty stock and date cells in row 4.
#[test]
fn sources_import_xlsx_keeps_numbers_dates_and_empty_cells() {
    let server = MockServer::start();
    properties(
        &server,
        json!([
            property("name", "LocalizedText", None),
            property("price", "Decimal", None),
            property("stock", "Integer", None),
            property("updated", "Timestamp", None),
            property("active", "Boolean", None),
        ]),
    );
    let sent = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/products")
            .json_body(json!({ "entries": [
                { "id": "sku-1", "properties": [
                    { "id": "name", "value": "Blue chair", "language": "en" },
                    { "id": "price", "value": 100.5 },
                    { "id": "stock", "value": 7 },
                    { "id": "updated", "value": "2026-11-20T13:58:35Z" },
                    { "id": "active", "value": true },
                ]},
                { "id": "sku-2", "properties": [
                    { "id": "name", "value": "Table", "language": "en" },
                    { "id": "price", "value": 20 },
                    { "id": "stock", "value": null },
                    { "id": "updated", "value": null },
                    { "id": "active", "value": false },
                ]},
            ]}));
        then.status(202).json_body(accepted(2));
    });
    let workbook = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/products.xlsx");

    let output = occtoo(
        &server,
        &["sources", "import", "products", workbook, "--yes"],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    sent.assert();
    assert!(stderr.contains("Blue chair"), "{stderr}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("products"));
}

#[test]
fn sources_import_avro_reads_one_entry_per_record() {
    let server = MockServer::start();
    properties(&server, json!([property("name", "LocalizedText", None)]));
    let schema = Schema::parse_str(
        r#"{ "type": "record", "name": "Product", "fields": [
            { "name": "name", "type": { "type": "map", "values": "string" } },
            { "name": "id", "type": "string" },
            { "name": "stock", "type": "long" },
            { "name": "updated", "type": { "type": "long", "logicalType": "timestamp-millis" } },
            { "name": "tags", "type": { "type": "array", "items": "string" } },
            { "name": "note", "type": ["null", "string"] }
        ]}"#,
    )
    .unwrap();
    let mut record = Record::new(&schema).unwrap();
    record.put(
        "name",
        AvroValue::Map(HashMap::from([(
            "en".to_owned(),
            AvroValue::String("Chair".to_owned()),
        )])),
    );
    record.put("id", "sku-1");
    record.put("stock", 7i64);
    record.put("updated", AvroValue::TimestampMillis(1_795_183_115_000));
    record.put(
        "tags",
        AvroValue::Array(vec![AvroValue::String("summer".to_owned())]),
    );
    record.put("note", AvroValue::Union(0, Box::new(AvroValue::Null)));
    let mut writer = Writer::new(&schema, Vec::new()).unwrap();
    writer.append_value(record).unwrap();
    let avro = file("import.avro", &writer.into_inner().unwrap());
    let sent = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/products").json_body(
            json!({ "entries": [{ "id": "sku-1", "properties": [
                { "id": "name", "value": "Chair", "language": "en" },
                { "id": "stock", "value": 7 },
                { "id": "updated", "value": "2026-11-20T13:58:35Z" },
                { "id": "tags", "value": ["summer"] },
            ]}]}),
        );
        then.status(202).json_body(accepted(1));
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "import",
            "products",
            avro.to_str().unwrap(),
            "--yes",
        ],
        "",
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    sent.assert();
}

#[test]
fn sources_import_id_column_that_is_not_first_holds_the_entry_id() {
    let server = MockServer::start();
    properties(&server, json!([property("name", "Text", None)]));
    let csv = file(
        "import_id_column.csv",
        b"name,ID,sku\nChair,entry-1,sku-1\n",
    );
    let sent = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/products").json_body(
            json!({ "entries": [{ "id": "entry-1", "properties": [
                { "id": "name", "value": "Chair" },
                { "id": "sku", "value": "sku-1" },
            ]}]}),
        );
        then.status(202).json_body(accepted(1));
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "import",
            "products",
            csv.to_str().unwrap(),
            "--yes",
        ],
        "",
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    sent.assert();
}

#[test]
fn sources_import_without_yes_or_terminal_shows_the_sample_and_writes_nothing() {
    let server = MockServer::start();
    properties(&server, json!([]));
    let csv = file("import_unconfirmed.csv", b"sku,name\nsku-1,Chair\n");
    let written = server.mock(|when, then| {
        when.method(POST);
        then.status(500);
    });

    let output = occtoo(
        &server,
        &["sources", "import", "products", csv.to_str().unwrap()],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("new property"), "{stderr}");
    assert!(stderr.contains("--yes"), "{stderr}");
    written.assert_calls(0);
}

#[test]
fn sources_import_bad_header_stops_before_anything_is_written() {
    let server = MockServer::start();
    properties(&server, json!([]));
    let csv = file("import_bad_header.csv", b"sku,1st,name,name\nsku-1,a,b,c\n");
    let written = server.mock(|when, then| {
        when.method(POST);
        then.status(500);
    });

    let output = occtoo(
        &server,
        &[
            "sources",
            "import",
            "products",
            csv.to_str().unwrap(),
            "--yes",
        ],
        "",
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("must start with a letter"), "{stderr}");
    assert!(stderr.contains("used more than once"), "{stderr}");
    written.assert_calls(0);
}

#[test]
fn sources_ingest_json_writes_and_deletes() {
    let server = MockServer::start();
    let written = server.mock(|when, then| {
        when.method(POST).path("/v1/sources/products").json_body(
            json!({ "entries": [{ "id": "sku-1", "properties": [
                { "id": "price", "value": 100.5 },
                { "id": "name", "value": "Chair", "language": "en" },
            ]}]}),
        );
        then.status(202).json_body(accepted(1));
    });
    let deleted = server.mock(|when, then| {
        when.method(POST)
            .path("/v1/sources/products")
            .json_body(json!({ "entries": [{ "id": "sku-old", "delete": true }] }));
        then.status(202).json_body(accepted(1));
    });

    let output = occtoo(
        &server,
        &["sources", "ingest", "products", "--output", "json"],
        r#"{"entries": [
            {"id": "sku-1", "properties": [
                {"id": "price", "value": 100.5},
                {"id": "name", "value": "Chair", "language": "en"}
            ]},
            {"id": "sku-old", "delete": true}
        ]}"#,
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    written.assert();
    deleted.assert();
    let ingested: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(ingested["written"], 1);
    assert_eq!(ingested["deleted"], 1);
}
