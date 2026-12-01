use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use comfy_table::Table;
use futures_util::StreamExt;
use occtoo::{
    AssetState, AssetStatus, Client, EntryValue, NewAsset, SourceEntry, SourceFilter, SourceFolder,
    SourceType,
};
use serde::Serialize;

use super::{KEY_BATCH, PICK_LIMIT, PICK_ROWS};
use crate::Endpoints;
use crate::commands::auth;
use crate::commands::sources::folders::create_path;
use crate::import::Column;
use crate::input::can_prompt;
use crate::output::{Output, print_json, table, value_text};
use crate::rows;
use crate::upload::{self, Action, KeyFrom, LocalFile, Metadata, Upload};

/// The API takes this many assets when registering.
const REGISTER_BATCH: usize = 25;
const PARALLEL_UPLOADS: usize = 4;
const FOLDER_LIMIT: usize = 5000;
const PROPERTY_LIMIT: usize = 1000;
/// The API takes this many entries when setting properties without a file.
const VALUES_BATCH: usize = 500;
/// How long to wait for Occtoo to process uploaded files before leaving them to finish alone.
const PROCESSING_LIMIT: Duration = Duration::from_secs(300);
/// The first pause between two looks at the uploaded files; it doubles up to `POLL_MAX`.
const POLL_START: Duration = Duration::from_millis(500);
const POLL_MAX: Duration = Duration::from_secs(5);
/// The widest a file name, value or address is shown in a table; `--output json` has them whole.
const CELL_WIDTH: usize = 40;

/// How to upload, apart from which files.
pub(super) struct Job<'a> {
    pub to: Option<&'a str>,
    pub force: bool,
    pub dry_run: bool,
    /// The property columns of the metadata file.
    pub columns: &'a [Column],
    /// `property=value` to set on every file.
    pub set: &'a [String],
    pub output: Option<Output>,
}

/// One file of a dry run.
#[derive(Serialize)]
struct Planned {
    key: String,
    file: String,
    folder: String,
    action: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    properties: Vec<EntryValue>,
}

/// What happened to one file of an upload.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Outcome {
    key: String,
    file: String,
    status: &'static str,
    public_url: Option<String>,
    error: Option<String>,
}

/// Reads a metadata file.
pub(super) fn read_metadata(path: &Path) -> Result<Metadata> {
    upload::metadata(rows::all_rows(path)?)
        .with_context(|| format!("`{}` cannot be used as a metadata file", path.display()))
}

/// `files` without the metadata file, which often lies in the folder it describes and would
/// otherwise be uploaded as a file of its own. Says so when it leaves it out.
pub(super) fn without(files: Vec<LocalFile>, metadata: Option<&Path>) -> Vec<LocalFile> {
    let Some(metadata) = metadata.and_then(|path| std::fs::canonicalize(path).ok()) else {
        return files;
    };
    let (left_out, kept): (Vec<LocalFile>, Vec<LocalFile>) = files
        .into_iter()
        .partition(|file| std::fs::canonicalize(&file.path).is_ok_and(|path| path == metadata));
    for file in &left_out {
        eprintln!(
            "Left out `{}`: it is the metadata file, not a file to upload.",
            file.path.display()
        );
    }
    kept
}

/// Finds the files behind `paths`: a file as it is, a folder with everything in it. With
/// `flatten` no file remembers the folder it came from.
pub(super) fn scan(paths: &[PathBuf], flatten: bool) -> Result<Vec<LocalFile>> {
    let found = paths
        .iter()
        .map(|path| {
            let metadata = std::fs::metadata(path)
                .with_context(|| format!("could not read `{}`", path.display()))?;
            if !metadata.is_dir() {
                return Ok(vec![LocalFile {
                    path: path.clone(),
                    folders: Vec::new(),
                    size: metadata.len(),
                }]);
            }
            let name = std::fs::canonicalize(path)
                .with_context(|| format!("could not read `{}`", path.display()))?
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .with_context(|| format!("`{}` has no folder name", path.display()))?;
            walk(path, vec![name])
        })
        .collect::<Result<Vec<_>>>()?
        .concat();
    if found.is_empty() {
        bail!("there are no files to upload");
    }
    Ok(found
        .into_iter()
        .map(|file| LocalFile {
            folders: if flatten { Vec::new() } else { file.folders },
            ..file
        })
        .collect())
}

/// The files in `directory` and below, each with the folder names that lead to it. Hidden
/// entries and symbolic links are left out.
fn walk(directory: &Path, folders: Vec<String>) -> Result<Vec<LocalFile>> {
    let unreadable = || format!("could not read `{}`", directory.display());
    let mut entries = std::fs::read_dir(directory)
        .with_context(unreadable)?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(unreadable)?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut files = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().with_context(unreadable)?;
        if name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            files.extend(walk(&entry.path(), [folders.clone(), vec![name]].concat())?);
        } else if kind.is_file() {
            files.push(LocalFile {
                path: entry.path(),
                folders: folders.clone(),
                size: entry.metadata().with_context(unreadable)?.len(),
            });
        }
    }
    Ok(files)
}

/// Writes a metadata file to fill for `paths` to stdout: a row per file, a column per property
/// of the source.
pub(super) async fn manifest(
    endpoints: &Endpoints,
    paths: &[PathBuf],
    to: Option<&str>,
    key_from: KeyFrom,
    languages: &[String],
) -> Result<()> {
    let uploads = upload::planned(scan(paths, false)?, key_from, None, None)?;
    let client = auth::client(endpoints).await?;
    let (source_id, _, _) = destination(&client, to).await?;
    let properties = client
        .list_source_properties(&source_id, PROPERTY_LIMIT)
        .await?;
    let (header, left_out) = upload::metadata_header(&properties, languages);
    let mut csv = csv::Writer::from_writer(std::io::stdout().lock());
    let unwritable = "could not write to stdout";
    csv.write_record(&header).context(unwritable)?;
    for upload in &uploads {
        let file = upload.file.path.display().to_string();
        let named = [file.trim_start_matches("./"), upload.key.as_str()];
        let empty = std::iter::repeat_n("", header.len().saturating_sub(named.len()));
        csv.write_record(named.into_iter().chain(empty))
            .context(unwritable)?;
    }
    csv.flush().context(unwritable)?;
    if !left_out.is_empty() {
        eprintln!(
            "Left out the properties that have a value per language ({}): pass --languages, \
             for example --languages en,sv",
            left_out.join(", ")
        );
    }
    eprintln!(
        "{} files. Fill in the cells, then upload with --to {source_id} --metadata <FILE>. \
         An empty cell leaves a value as it is.",
        uploads.len()
    );
    Ok(())
}

/// Where to upload to: the source, the folders below its top, and all folders of the source.
async fn destination(
    client: &Client,
    to: Option<&str>,
) -> Result<(String, Vec<String>, Vec<SourceFolder>)> {
    match to {
        Some(to) => {
            let (source_id, base) = upload::destination(to).context(
                "--to takes a source id, optionally followed by a folder: <SOURCE>/<FOLDER>",
            )?;
            let folders = client
                .list_source_folders(source_id, None, FOLDER_LIMIT)
                .await?;
            Ok((source_id.to_owned(), base, folders))
        }
        None if can_prompt() => pick_destination(client).await,
        None => bail!("pass where to upload to: --to <SOURCE>[/<FOLDER>]"),
    }
}

pub(super) async fn upload_all(
    endpoints: &Endpoints,
    uploads: Vec<Upload>,
    job: &Job<'_>,
) -> Result<()> {
    let (force, dry_run, output) = (job.force, job.dry_run, job.output);
    let client = auth::client(endpoints).await?;
    let (source_id, base, folders) = destination(&client, job.to).await?;
    let missing = missing_folders(&uploads, &base, &folders);
    let plain = job.columns.is_empty() && job.set.is_empty();
    let values: BTreeMap<String, Vec<EntryValue>> = match plain {
        true => BTreeMap::new(),
        false => {
            let properties = client
                .list_source_properties(&source_id, PROPERTY_LIMIT)
                .await?;
            upload::properties(&uploads, job.columns, job.set, &properties)?
        }
    };
    let keys: Vec<String> = uploads.iter().map(|upload| upload.key.clone()).collect();
    let mut states: BTreeMap<String, AssetState> = BTreeMap::new();
    for batch in keys.chunks(KEY_BATCH) {
        states.extend(client.asset_states(&source_id, batch).await?);
    }
    let planned: Vec<(&Upload, Action)> = uploads
        .iter()
        .map(|upload| {
            (
                upload,
                upload::action(upload, states.get(&upload.key), force),
            )
        })
        .collect();
    if dry_run {
        if !missing.is_empty() {
            let paths: Vec<String> = missing.iter().map(|names| names.join("/")).collect();
            eprintln!("Would create the folders: {}", paths.join(", "));
        }
        return print_plan(&planned, &base, &values, output);
    }
    let mut folders = folders;
    for names in &missing {
        let created = create_path(&client, &source_id, &folders, names, None)
            .await
            .context("pass --flatten to put every file into one folder instead")?;
        eprintln!("Created folder {}", names.join("/"));
        folders.extend(created);
    }
    let targets = targets(&uploads, &base, &folders);
    // A file that is already stored is not sent again, so its values go in on their own.
    let updates: Vec<SourceEntry> = planned
        .iter()
        .filter(|(_, action)| *action == Action::Skip)
        .filter_map(|(upload, _)| {
            Some(SourceEntry {
                id: upload.key.clone(),
                properties: values.get(&upload.key)?.clone(),
            })
        })
        .collect();
    for batch in updates.chunks(VALUES_BATCH) {
        client
            .ingest_source_entries(&source_id, batch)
            .await
            .context("could not set the properties of the files that are already stored")?;
    }
    let skipped = planned
        .iter()
        .filter(|(_, action)| *action == Action::Skip)
        .map(|(upload, _)| Outcome {
            key: upload.key.clone(),
            file: upload.file.path.display().to_string(),
            status: match values.contains_key(&upload.key) {
                true => "properties set",
                false => "skipped",
            },
            public_url: states
                .get(&upload.key)
                .and_then(|state| state.public_url.clone()),
            error: None,
        });
    let pending: Vec<(&Upload, Action)> = planned
        .iter()
        .copied()
        .filter(|(_, action)| *action != Action::Skip)
        .collect();
    let progress = cliclack::progress_bar(pending.len() as u64);
    progress.start(format!("Uploading to {source_id}"));
    let mut sent: Vec<Outcome> = Vec::new();
    for (folder_id, group) in grouped(&pending, &targets) {
        for batch in group.chunks(REGISTER_BATCH) {
            let sending = Sending {
                client: &client,
                source_id: &source_id,
                folder_id: folder_id.as_deref(),
                values: &values,
            };
            match send(&sending, batch, &progress).await {
                Ok(outcomes) => sent.extend(outcomes),
                Err(error) => {
                    progress.error("Upload stopped");
                    return Err(error.context(
                        "run the command again to continue: files that are already stored are skipped",
                    ));
                }
            }
        }
    }
    let stored: Vec<String> = sent
        .iter()
        .filter(|outcome| outcome.error.is_none())
        .map(|outcome| outcome.key.clone())
        .collect();
    progress.stop(format!("Sent {} of {} files", stored.len(), pending.len()));
    let done = match stored.is_empty() {
        true => BTreeMap::new(),
        false => processed(&client, &source_id, &stored).await,
    };
    let outcomes: Vec<Outcome> = skipped.chain(settled(sent, &done)).collect();
    let count = |status: &str| {
        outcomes
            .iter()
            .filter(|outcome| outcome.status == status)
            .count()
    };
    let (failed, processing) = (count("failed"), count("processing"));
    match output {
        Some(Output::Json) => print_json(&outcomes)?,
        _ => println!("{}", outcomes_table(&outcomes)),
    }
    if processing > 0 {
        eprintln!(
            "{processing} files are still being processed: `occtoo media show {source_id} <KEY>` \
             tells when they are ready."
        );
    }
    if failed > 0 {
        bail!("{failed} of {} files could not be uploaded", outcomes.len());
    }
    Ok(())
}

/// Waits until Occtoo has processed the files behind `keys`, and gives the state of each one
/// that is done: completed or failed. A file that is not done in time is left out.
async fn processed(
    client: &Client,
    source_id: &str,
    keys: &[String],
) -> BTreeMap<String, AssetState> {
    let spinner = cliclack::spinner();
    spinner.start(format!(
        "Waiting for Occtoo to process {} files",
        keys.len()
    ));
    let deadline = Instant::now() + PROCESSING_LIMIT;
    let mut done: BTreeMap<String, AssetState> = BTreeMap::new();
    let mut pause = POLL_START;
    while done.len() < keys.len() && Instant::now() < deadline {
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(POLL_MAX);
        let waiting: Vec<String> = keys
            .iter()
            .filter(|key| !done.contains_key(*key))
            .cloned()
            .collect();
        for batch in waiting.chunks(KEY_BATCH) {
            match client.asset_states(source_id, batch).await {
                Ok(states) => done.extend(states.into_iter().filter(|(_, state)| {
                    matches!(state.status, AssetStatus::Completed | AssetStatus::Failed)
                })),
                Err(error) => {
                    // The files are stored; only knowing when they are processed is lost.
                    spinner.error(format!("Stopped waiting: {error}"));
                    return done;
                }
            }
        }
    }
    spinner.stop(format!("Processed {} of {} files", done.len(), keys.len()));
    done
}

/// The outcomes of the files that were sent, once Occtoo is done with them: a file it could not
/// process has failed, and one it has not finished is still processing.
fn settled(sent: Vec<Outcome>, done: &BTreeMap<String, AssetState>) -> Vec<Outcome> {
    sent.into_iter()
        .map(|outcome| match (&outcome.error, done.get(&outcome.key)) {
            (Some(_), _) => outcome,
            (None, Some(state)) if state.status == AssetStatus::Failed => Outcome {
                status: "failed",
                error: Some("Occtoo could not process the file".to_owned()),
                ..outcome
            },
            (None, Some(_)) => outcome,
            (None, None) => Outcome {
                status: "processing",
                ..outcome
            },
        })
        .collect()
}

/// The folders the uploads go into that the source does not have yet, as the names that lead
/// to each, an upper folder before the ones in it.
fn missing_folders(
    uploads: &[Upload],
    base: &[String],
    folders: &[SourceFolder],
) -> Vec<Vec<String>> {
    uploads
        .iter()
        .map(|upload| [base, &upload.file.folders[..]].concat())
        .filter(|names| upload::folder(folders, names).is_none())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The id of the folder every upload goes into, by entry key. `None` is the root of the source.
fn targets(
    uploads: &[Upload],
    base: &[String],
    folders: &[SourceFolder],
) -> BTreeMap<String, Option<String>> {
    uploads
        .iter()
        .map(|upload| {
            let names = [base, &upload.file.folders[..]].concat();
            let folder = upload::folder(folders, &names)
                .filter(|folder| folder.parent_id.is_some())
                .map(|folder| folder.id.clone());
            (upload.key.clone(), folder)
        })
        .collect()
}

/// The uploads by the folder they go into, because a request registers assets for one folder.
fn grouped<'a>(
    pending: &[(&'a Upload, Action)],
    targets: &BTreeMap<String, Option<String>>,
) -> BTreeMap<Option<String>, Vec<(&'a Upload, Action)>> {
    pending
        .iter()
        .fold(BTreeMap::new(), |mut groups, (upload, action)| {
            let folder = targets.get(&upload.key).cloned().flatten();
            groups
                .entry(folder)
                .or_insert_with(Vec::new)
                .push((*upload, *action));
            groups
        })
}

/// Where a batch goes and what its files are described with.
struct Sending<'a> {
    client: &'a Client,
    source_id: &'a str,
    folder_id: Option<&'a str>,
    /// The values to set, by entry key.
    values: &'a BTreeMap<String, Vec<EntryValue>>,
}

/// Registers one batch, uploads its files a few at a time and confirms them.
async fn send(
    sending: &Sending<'_>,
    batch: &[(&Upload, Action)],
    progress: &cliclack::ProgressBar,
) -> Result<Vec<Outcome>> {
    let (client, source_id) = (sending.client, sending.source_id);
    let asset = |upload: &Upload| NewAsset {
        entry_key: upload.key.clone(),
        filename: upload.filename.clone(),
        properties: Vec::new(),
    };
    let assets: Vec<NewAsset> = batch
        .iter()
        .map(|(upload, _)| NewAsset {
            properties: sending.values.get(&upload.key).cloned().unwrap_or_default(),
            ..asset(upload)
        })
        .collect();
    let links = client
        .replace_assets(source_id, sending.folder_id, &assets)
        .await?;
    let transfers: Vec<(&Upload, Action, Result<(), String>)> =
        futures_util::stream::iter(batch.iter().copied())
            .map(|(upload, action)| {
                let link = links.initialized.get(&upload.key);
                let refusal = links.failed.get(&upload.key);
                async move {
                    let transfer = match (link, refusal) {
                        (Some(link), _) => transfer(client, upload, &link.upload_url).await,
                        (None, Some(reason)) => Err(reason.clone()),
                        (None, None) => Err("the API gave no upload link".to_owned()),
                    };
                    progress.inc(1);
                    (upload, action, transfer)
                }
            })
            .buffer_unordered(PARALLEL_UPLOADS)
            .collect()
            .await;
    let uploaded: Vec<NewAsset> = transfers
        .iter()
        .filter(|(_, _, transfer)| transfer.is_ok())
        .map(|(upload, _, _)| asset(upload))
        .collect();
    let confirmed = match uploaded.is_empty() {
        true => None,
        false => Some(client.complete_assets(source_id, &uploaded).await?),
    };
    Ok(transfers
        .into_iter()
        .map(|(upload, action, transfer)| {
            let stored = confirmed
                .as_ref()
                .and_then(|confirmed| confirmed.completed.get(&upload.key));
            let error = transfer.err().or_else(|| match stored {
                Some(_) => None,
                None => Some(
                    confirmed
                        .as_ref()
                        .and_then(|confirmed| confirmed.failed.get(&upload.key).cloned())
                        .unwrap_or_else(|| "the upload was not confirmed".to_owned()),
                ),
            });
            Outcome {
                key: upload.key.clone(),
                file: upload.file.path.display().to_string(),
                status: match (&error, action) {
                    (Some(_), _) => "failed",
                    (None, Action::Replace) => "replaced",
                    (None, _) => "uploaded",
                },
                public_url: stored.map(|stored| stored.public_url.clone()),
                error,
            }
        })
        .collect())
}

/// Sends the bytes of one file. The error is text, to be reported next to the file.
async fn transfer(client: &Client, upload: &Upload, url: &str) -> Result<(), String> {
    super::send_file(client, &upload.file.path, url)
        .await
        .map_err(|error| format!("{error:#}"))
}

/// Asks which media source and which of its folders to upload to.
async fn pick_destination(client: &Client) -> Result<(String, Vec<String>, Vec<SourceFolder>)> {
    let filter = SourceFilter {
        kind: Some(SourceType::Media),
        ..SourceFilter::default()
    };
    let sources = client.list_sources(&filter, PICK_LIMIT).await?;
    if sources.is_empty() {
        bail!("there is no media source to upload to: create one with `occtoo sources create`");
    }
    let source_id = sources
        .iter()
        .fold(
            cliclack::select("Media source (type to filter)"),
            |select, source| select.item(source.id.clone(), &source.name, &source.id),
        )
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    let folders = client
        .list_source_folders(&source_id, None, FOLDER_LIMIT)
        .await?;
    let base = match folders.len() {
        0 | 1 => Vec::new(),
        _ => folders
            .iter()
            .fold(
                cliclack::select("Folder (type to filter)"),
                |select, folder| {
                    let names = upload::names(&folders, folder);
                    let label = match names.is_empty() {
                        true => "/ (top of the source)".to_owned(),
                        false => names.join("/"),
                    };
                    select.item(names, label, "")
                },
            )
            .filter_mode()
            .max_rows(PICK_ROWS)
            .interact()?,
    };
    Ok((source_id, base, folders))
}

fn print_plan(
    planned: &[(&Upload, Action)],
    base: &[String],
    values: &BTreeMap<String, Vec<EntryValue>>,
    output: Option<Output>,
) -> Result<()> {
    let rows: Vec<Planned> = planned
        .iter()
        .map(|(upload, action)| {
            let properties = values.get(&upload.key).cloned().unwrap_or_default();
            Planned {
                key: upload.key.clone(),
                file: upload.file.path.display().to_string(),
                folder: [base, &upload.file.folders[..]].concat().join("/"),
                action: match (action, properties.is_empty()) {
                    (Action::New, _) => "new",
                    (Action::Replace, _) => "replace",
                    (Action::Skip, true) => "skip",
                    (Action::Skip, false) => "set properties",
                },
                properties,
            }
        })
        .collect();
    if let Some(Output::Json) = output {
        return print_json(&rows);
    }
    let described = rows.iter().any(|row| !row.properties.is_empty());
    let titles: &[&str] = match described {
        true => &["Key", "File", "Folder", "Would", "Properties"],
        false => &["Key", "File", "Folder", "Would"],
    };
    let mut table = table(titles);
    table.add_rows(rows.iter().map(|row| {
        let properties = row
            .properties
            .iter()
            .map(|value| {
                let text = match &value.language {
                    Some(language) => {
                        format!("{}({language}) = {}", value.id, value_text(&value.value))
                    }
                    None => format!("{} = {}", value.id, value_text(&value.value)),
                };
                console::truncate_str(&text, CELL_WIDTH, "…").into_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let file = ending(&row.file);
        [&row.key, &file, &row.folder, row.action, &properties]
            .into_iter()
            .take(titles.len())
            .map(str::to_owned)
            .collect::<Vec<String>>()
    }));
    println!("{table}");
    eprintln!("Nothing was uploaded: this was a dry run.");
    Ok(())
}

fn outcomes_table(outcomes: &[Outcome]) -> Table {
    let mut table = table(&["Key", "File", "Status", "Public address"]);
    table.add_rows(outcomes.iter().map(|outcome| {
        vec![
            outcome.key.clone(),
            ending(&outcome.file),
            match &outcome.error {
                Some(error) => format!("failed: {error}"),
                None => outcome.status.to_owned(),
            },
            ending(outcome.public_url.as_deref().unwrap_or_default()),
        ]
    }));
    table
}

/// The end of a path or address, which is where it tells files apart, cut to `CELL_WIDTH`.
fn ending(text: &str) -> String {
    let length = text.chars().count();
    match length > CELL_WIDTH {
        true => {
            let kept: String = text.chars().skip(length - CELL_WIDTH + 1).collect();
            format!("…{kept}")
        }
        false => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(key: &str) -> Outcome {
        Outcome {
            key: key.to_owned(),
            file: format!("{key}.jpg"),
            status: "uploaded",
            public_url: None,
            error: None,
        }
    }

    fn state(status: AssetStatus) -> AssetState {
        AssetState {
            status,
            filename: None,
            mime_type: None,
            size: None,
            public_url: None,
        }
    }

    #[test]
    fn settled_failed_processing_fails_and_unfinished_is_processing() {
        let done = BTreeMap::from([
            ("a".to_owned(), state(AssetStatus::Completed)),
            ("b".to_owned(), state(AssetStatus::Failed)),
        ]);

        let settled = settled(vec![outcome("a"), outcome("b"), outcome("c")], &done);

        let statuses: Vec<&str> = settled.iter().map(|outcome| outcome.status).collect();
        assert_eq!(statuses, ["uploaded", "failed", "processing"]);
        assert!(settled[1].error.is_some());
    }

    #[test]
    fn ending_long_text_keeps_its_end() {
        let url = format!("https://cdn.example.test/{}/hero.jpg", "x".repeat(60));

        let shown = ending(&url);

        assert_eq!(shown.chars().count(), CELL_WIDTH);
        assert!(shown.starts_with('…') && shown.ends_with("xx/hero.jpg"));
        assert_eq!(ending("hero.jpg"), "hero.jpg");
    }
}
