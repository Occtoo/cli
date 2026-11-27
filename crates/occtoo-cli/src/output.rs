use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use clap::ValueEnum;
use comfy_table::presets::UTF8_FULL_CONDENSED;
use comfy_table::{ContentArrangement, Table};
use serde::Serialize;
use serde_json::Value;

/// How a command prints what it read: for people, or for programs.
#[derive(Clone, Copy, ValueEnum)]
pub enum Output {
    Table,
    Json,
}

/// Prints `value` to stdout as indented JSON.
pub fn print_json(value: &impl Serialize) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).context("could not encode the output")?
    );
    Ok(())
}

/// An empty table in the CLI's one table style.
pub fn table(header: &[&str]) -> Table {
    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(header.to_vec());
    table
}

/// Saves a file that is being downloaded to `path`, piece by piece, and gives its size in
/// bytes. The pieces go to `<path>.part`, which takes the name `path` only once all of them are
/// there, so a download that breaks off never leaves half a file under the final name.
pub async fn save(mut download: occtoo::Download, path: &Path) -> Result<u64> {
    let name = path
        .file_name()
        .with_context(|| format!("`{}` is not a file name", path.display()))?;
    let part = path.with_file_name(format!("{}.part", name.to_string_lossy()));
    let unwritable = || format!("could not write `{}`", part.display());
    let mut file = std::fs::File::create(&part).with_context(unwritable)?;
    let mut size = 0u64;
    loop {
        match download.next().await {
            Ok(Some(piece)) => {
                file.write_all(&piece).with_context(unwritable)?;
                size += piece.len() as u64;
            }
            Ok(None) => break,
            Err(error) => {
                // Best effort: what is left of a broken download is of no use.
                let _ = std::fs::remove_file(&part);
                return Err(anyhow::Error::new(error).context("the download broke off"));
            }
        }
    }
    file.flush().with_context(unwritable)?;
    std::fs::rename(&part, path)
        .with_context(|| format!("could not write `{}`", path.display()))?;
    Ok(size)
}

/// A stored value as a person reads it: text as it is, the items of a list separated by
/// commas, nothing for a cleared value.
pub fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(value_text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

// ponytail: cuts an RFC 3339 timestamp to minutes and assumes it is UTC, which is what the API
// returns. Parse it with a date library if timestamps with other offsets ever appear.
pub fn short_time(timestamp: &str) -> String {
    timestamp
        .get(..16)
        .map_or_else(|| timestamp.to_owned(), |minutes| minutes.replace('T', " "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_text_list_is_comma_separated() {
        assert_eq!(value_text(&serde_json::json!(["a", "b"])), "a, b");
        assert_eq!(value_text(&serde_json::json!(12.5)), "12.5");
        assert_eq!(value_text(&Value::Null), "");
    }

    #[test]
    fn short_time_rfc3339_is_cut_to_minutes() {
        assert_eq!(short_time("2026-11-19T20:58:35.123Z"), "2026-11-19 20:58");
        assert_eq!(short_time("soon"), "soon");
    }
}
