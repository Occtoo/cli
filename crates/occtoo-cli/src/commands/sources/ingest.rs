use std::path::Path;

use anyhow::{Result, bail};
use occtoo::{EntryValue, IngestReceipt, PropertyType, SourceEntry, SourceProperty};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{BATCH, PICK_ROWS, PROPERTY_LIMIT, type_name};
use crate::Endpoints;
use crate::commands::auth;
use crate::import;
use crate::input::json_input;
use crate::output::{Output, print_json};

/// What `ingest` reads from JSON or collects from prompts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IngestInput {
    entries: Vec<EntryInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryInput {
    id: String,
    #[serde(default)]
    delete: bool,
    #[serde(default)]
    properties: Vec<EntryValue>,
}

/// What `ingest` prints.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Ingested<'a> {
    source_id: &'a str,
    written: usize,
    deleted: usize,
    correlation_ids: Vec<String>,
}

pub(super) async fn run(
    endpoints: &Endpoints,
    source_id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<IngestInput> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let input = match from_json {
        Some(input) => input.entries,
        None => prompt_entries(
            source_id,
            &client
                .list_source_properties(source_id, PROPERTY_LIMIT)
                .await?,
        )?,
    };
    if input.is_empty() {
        bail!("there are no entries to write");
    }
    if let Some(entry) = input
        .iter()
        .find(|entry| entry.delete && !entry.properties.is_empty())
    {
        bail!(
            "entry `{}` is deleted, so it cannot carry properties",
            entry.id
        );
    }
    let (deleted, written): (Vec<EntryInput>, Vec<EntryInput>) =
        input.into_iter().partition(|entry| entry.delete);
    let deleted: Vec<String> = deleted.into_iter().map(|entry| entry.id).collect();
    let written: Vec<SourceEntry> = written
        .into_iter()
        .map(|entry| SourceEntry {
            id: entry.id,
            properties: entry.properties,
        })
        .collect();
    let mut receipts: Vec<IngestReceipt> = Vec::new();
    for batch in written.chunks(BATCH) {
        receipts.push(client.ingest_source_entries(source_id, batch).await?);
    }
    for batch in deleted.chunks(BATCH) {
        receipts.push(client.delete_source_entries(source_id, batch).await?);
    }
    let ingested = Ingested {
        source_id,
        written: written.len(),
        deleted: deleted.len(),
        correlation_ids: receipts
            .into_iter()
            .map(|receipt| receipt.correlation_id)
            .collect(),
    };
    match output {
        Some(Output::Json) => print_json(&ingested)?,
        _ => println!(
            "{} written, {} deleted in {source_id}",
            ingested.written, ingested.deleted
        ),
    }
    eprintln!("Occtoo accepted the entries and processes them in the background.");
    Ok(())
}

fn prompt_entries(source_id: &str, properties: &[SourceProperty]) -> Result<Vec<EntryInput>> {
    if properties.is_empty() {
        bail!(
            "`{source_id}` has no properties yet: add one with `occtoo sources properties set`, \
             or import a file with `occtoo sources import`"
        );
    }
    cliclack::intro(format!("Write entries to {source_id}"))?;
    let mut entries = Vec::new();
    loop {
        entries.push(prompt_entry(properties)?);
        if !cliclack::confirm("Add another entry?")
            .initial_value(false)
            .interact()?
        {
            return Ok(entries);
        }
    }
}

fn prompt_entry(properties: &[SourceProperty]) -> Result<EntryInput> {
    let id: String = cliclack::input("Entry id")
        .placeholder("sku-123")
        .interact()?;
    let picked: Vec<usize> = properties
        .iter()
        .enumerate()
        .fold(
            cliclack::multiselect("Properties to set (space to select, type to filter)"),
            |select, (index, property)| select.item(index, &property.id, type_name(property)),
        )
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    let mut values = Vec::new();
    for property in picked.into_iter().filter_map(|index| properties.get(index)) {
        let language = match property.kind {
            Some(PropertyType::LocalizedText | PropertyType::LocalizedList) => {
                let language: String = cliclack::input(format!("Language of {}", property.id))
                    .placeholder("en")
                    .interact()?;
                Some(language)
            }
            _ => None,
        };
        let (kind, separator) = (property.kind, property.delimiter.clone());
        let text: String = cliclack::input(format!("{} ({})", property.id, type_name(property)))
            .validate(move |text: &String| {
                import::typed(&Value::String(text.clone()), kind, separator.as_deref()).map(|_| ())
            })
            .interact()?;
        let value = import::typed(&Value::String(text), kind, property.delimiter.as_deref())
            .map_err(anyhow::Error::msg)?;
        values.extend(value.map(|value| EntryValue {
            id: property.id.clone(),
            value,
            language,
        }));
    }
    Ok(EntryInput {
        id,
        delete: false,
        properties: values,
    })
}
