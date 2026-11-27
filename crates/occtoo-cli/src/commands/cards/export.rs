use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use occtoo::{CardExport, Client, ExportFormat, ExportStatus, NewCardExport};
use serde::Serialize;

use super::FormatArg;
use crate::Endpoints;
use crate::commands::auth;
use crate::output::{Output, print_json, save};

const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// What `cards export` was asked for.
pub(super) struct Request<'a> {
    pub out: Option<&'a Path>,
    pub format: Option<FormatArg>,
    pub filter: Option<&'a str>,
    pub properties: Vec<String>,
    pub languages: Vec<String>,
    pub language: Option<String>,
    pub timestamps: bool,
    pub delimiter: Option<String>,
    /// An export that was started before, to wait for and download.
    pub id: Option<&'a str>,
}

/// An export together with where its file was saved, as `export` prints it in JSON.
#[derive(Serialize)]
struct Exported<'a> {
    #[serde(flatten)]
    export: &'a CardExport,
    path: String,
}

pub(super) async fn run(
    endpoints: &Endpoints,
    card_id: &str,
    request: Request<'_>,
    output: Option<Output>,
) -> Result<()> {
    let format = format(request.format, request.out)?;
    let filter = request
        .filter
        .map(serde_json::from_str)
        .transpose()
        .context("--where takes a search predicate as JSON")?;
    let client = auth::client(endpoints).await?;
    let export_id = match request.id {
        Some(id) => id.to_owned(),
        None => {
            let some = |values: Vec<String>| Some(values).filter(|values| !values.is_empty());
            let export = NewCardExport {
                format,
                filter,
                language: request.language,
                properties: some(request.properties),
                languages: some(request.languages),
                include_timestamp: request.timestamps,
                delimiter: request.delimiter,
                filename: None,
            };
            let started = client.start_card_export(card_id, &export).await?;
            eprintln!(
                "Started export {}. If the waiting is interrupted, continue with --id {}",
                started.id, started.id
            );
            started.id
        }
    };
    let export = finished(&client, card_id, &export_id).await?;
    let file = match (&export.status, &export.file) {
        (ExportStatus::Completed, Some(file)) => file,
        (ExportStatus::Completed, None) => bail!(
            "export {export_id} is completed, but its file is no longer kept (it expired {})",
            export.expires_at
        ),
        (status, _) => bail!("export {export_id} ended as {status:?}; start a new one"),
    };
    let path = saved_at(request.out, &file.name)?;
    let download = client
        .download(&file.url)
        .await
        .context("could not download the exported file")?;
    save(download, &path).await?;
    match output {
        Some(Output::Json) => print_json(&Exported {
            export: &export,
            path: path.display().to_string(),
        }),
        _ => {
            println!("{}", path.display());
            Ok(())
        }
    }
}

/// Waits until an export will not change any more, with its progress on stderr.
async fn finished(client: &Client, card_id: &str, export_id: &str) -> Result<CardExport> {
    let progress = cliclack::progress_bar(100);
    progress.start(format!("Exporting {card_id}"));
    loop {
        let export = match client.card_export(card_id, export_id).await {
            Ok(export) => export,
            Err(error) => {
                progress.error("Stopped waiting");
                return Err(error.into());
            }
        };
        progress.set_position(export.progress.map_or(0, |percent| percent as u64));
        if export.status.is_final() {
            match export.status {
                ExportStatus::Completed => progress.stop(format!(
                    "Exported {} entries",
                    export.total_entries.unwrap_or_default()
                )),
                status => progress.error(format!("Export ended as {status:?}")),
            }
            return Ok(export);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// The format to export in: the one asked for, or the one the name of the file stands for;
/// CSV when neither says.
fn format(asked: Option<FormatArg>, out: Option<&Path>) -> Result<ExportFormat> {
    let named = out
        .and_then(Path::extension)
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let from_name = match named.as_deref() {
        Some("csv") => Some(ExportFormat::Csv),
        Some("xlsx") => Some(ExportFormat::Excel),
        _ => None,
    };
    let asked = asked.map(|format| match format {
        FormatArg::Csv => ExportFormat::Csv,
        FormatArg::Excel => ExportFormat::Excel,
    });
    match (asked, from_name) {
        (Some(asked), Some(from_name)) if asked != from_name => bail!(
            "--format and the name given to --out disagree: a {asked:?} file does not end in .{}",
            named.unwrap_or_default()
        ),
        (asked, from_name) => Ok(asked.or(from_name).unwrap_or(ExportFormat::Csv)),
    }
}

/// Where the file is saved: as `out` says, inside `out` when that is a folder, or in the
/// current folder. Of the name the API gave only the file name is used, so that it cannot
/// point the file somewhere else.
fn saved_at(out: Option<&Path>, name: &str) -> Result<PathBuf> {
    let name = Path::new(name)
        .file_name()
        .with_context(|| format!("the API named the file `{name}`, which is not a file name"))?;
    Ok(match out {
        Some(out) if out.is_dir() => out.join(name),
        Some(out) => out.to_owned(),
        None => PathBuf::from(name),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_at_keeps_only_the_file_name_the_api_gave() {
        assert_eq!(
            saved_at(None, "../../.ssh/authorized_keys").unwrap(),
            PathBuf::from("authorized_keys")
        );
        assert_eq!(
            saved_at(None, "/etc/product.csv").unwrap(),
            PathBuf::from("product.csv")
        );
        assert!(saved_at(None, "..").is_err());
        assert_eq!(
            saved_at(Some(Path::new("exports/mine.csv")), "../x.csv").unwrap(),
            PathBuf::from("exports/mine.csv")
        );
    }

    #[test]
    fn format_follows_the_file_name_unless_asked_otherwise() {
        let named = |name: &'static str| Some(Path::new(name));
        assert_eq!(format(None, None).unwrap(), ExportFormat::Csv);
        assert_eq!(
            format(None, named("a/Products.XLSX")).unwrap(),
            ExportFormat::Excel
        );
        assert_eq!(
            format(Some(FormatArg::Excel), named("exports")).unwrap(),
            ExportFormat::Excel
        );
        assert!(format(Some(FormatArg::Excel), named("products.csv")).is_err());
    }
}
