use anyhow::Result;
use comfy_table::Table;
use occtoo::StoredEntry;

use super::BATCH;
use crate::Endpoints;
use crate::commands::auth;
use crate::input::confirmed;
use crate::output::{Output, print_json, short_time, table, value_text};

/// The most entries the API reads in one request.
const READ_BATCH: usize = 100;

pub(super) async fn show(
    endpoints: &Endpoints,
    source_id: &str,
    ids: &[String],
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let mut entries: Vec<StoredEntry> = Vec::with_capacity(ids.len());
    for batch in ids.chunks(READ_BATCH) {
        entries.extend(client.source_entries(source_id, batch).await?);
    }
    match output {
        Some(Output::Json) => print_json(&entries)?,
        _ if entries.is_empty() => {}
        _ => println!("{}", entries_table(&entries)),
    }
    let missing: Vec<&str> = ids
        .iter()
        .filter(|id| {
            !entries
                .iter()
                .any(|entry| entry.id.eq_ignore_ascii_case(id))
        })
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        eprintln!("Not found in {source_id}: {}", missing.join(", "));
    }
    Ok(())
}

pub(super) async fn delete(
    endpoints: &Endpoints,
    source_id: &str,
    ids: &[String],
    yes: bool,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let question = match ids {
        [id] => format!("Delete entry `{id}` from source `{source_id}`?"),
        _ => format!("Delete {} entries from source `{source_id}`?", ids.len()),
    };
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    for batch in ids.chunks(BATCH) {
        client.delete_source_entries(source_id, batch).await?;
    }
    eprintln!(
        "Occtoo accepted the deletion of {} entries and removes them in the background.",
        ids.len()
    );
    Ok(())
}

/// One row per stored value. The id of an entry is on its first row only.
fn entries_table(entries: &[StoredEntry]) -> Table {
    let mut table = table(&["Entry", "Property", "Language", "Value", "Type", "Updated"]);
    table.add_rows(entries.iter().flat_map(|entry| {
        let values = entry.properties.iter().map(|value| {
            vec![
                value.id.clone(),
                value.language.clone().unwrap_or_default(),
                value_text(&value.value),
                value.kind.map(|kind| kind.to_string()).unwrap_or_default(),
                value
                    .last_updated
                    .as_deref()
                    .map(short_time)
                    .unwrap_or_default(),
            ]
        });
        // An entry without values still gets its row.
        let rows: Vec<Vec<String>> = match entry.properties.is_empty() {
            true => vec![vec![String::new(); 5]],
            false => values.collect(),
        };
        rows.into_iter().enumerate().map(|(index, row)| {
            let id = match index {
                0 => entry.id.clone(),
                _ => String::new(),
            };
            [vec![id], row].concat()
        })
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_table_names_an_entry_on_its_first_row_only() {
        let entries: Vec<StoredEntry> = serde_json::from_value(serde_json::json!([{
            "id": "sku-1",
            "lastUpdated": "2026-11-20T13:58:35Z",
            "properties": [
                { "id": "name", "value": "Chair", "type": "LocalizedText", "delimiter": null,
                  "lastUpdated": "2026-11-20T13:58:35Z", "language": "en" },
                { "id": "tags", "value": ["a", "b"], "type": "List", "delimiter": ",",
                  "lastUpdated": "2026-11-20T13:58:35Z", "language": null }
            ]
        }]))
        .unwrap();

        let table = entries_table(&entries).to_string();

        assert_eq!(table.matches("sku-1").count(), 1);
        assert!(table.contains("a, b"), "{table}");
        assert!(table.contains("2026-11-20 13:58"), "{table}");
    }
}
