use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use comfy_table::Table;
use futures_util::StreamExt;
use occtoo::{
    AssetState, Client, Conversion, ConversionMode, ConversionParameters, ConversionPreset,
    ConversionPresetSettings, ImageConversion, ImageFormat, NewAsset, NewConversionPreset,
    SourceFilter, SourceFolder, SourceType,
};
use serde::{Deserialize, Serialize};

use super::auth;
use crate::Endpoints;
use crate::input::{can_prompt, confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};
use crate::upload::{self, Action, KeyFrom, LocalFile, Upload};

/// The API takes this many assets when registering, and this many keys when reading or deleting.
const REGISTER_BATCH: usize = 25;
const KEY_BATCH: usize = 50;
const PARALLEL_UPLOADS: usize = 4;
const FOLDER_LIMIT: usize = 5000;
const PICK_LIMIT: usize = 500;
const PICK_ROWS: usize = 15;

#[derive(Subcommand)]
pub enum MediaCommand {
    /// Upload files or whole folders into a media source
    #[command(
        after_help = "A folder is uploaded with everything in it: `photos/shoes/front.jpg` goes into the \
        folder photos/shoes below the destination. Hidden files are left out.\n\n\
        The entry key of a file is its name without the extension, so `sku-123.jpg` becomes the entry \
        `sku-123`. Characters other than letters, digits, `_` and `-` become `-`.\n\n\
        Uploading again is safe: a file whose name and size match what is stored is skipped, a changed \
        one replaces what is there.\n\n\
        Examples:\n  \
        occtoo media upload hero.jpg --to productImages\n  \
        occtoo media upload *.jpg --to productImages/campaigns/spring\n  \
        occtoo media upload ./photos --to productImages --dry-run\n  \
        occtoo media upload ./photos          (in a terminal: pick the source and folder)"
    )]
    Upload {
        /// Files and folders to upload
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Where to: a media source id, optionally followed by a folder, as <SOURCE>/<FOLDER>.
        /// Left out in a terminal, you pick from a list
        #[arg(long, value_name = "SOURCE[/FOLDER]")]
        to: Option<String>,
        /// Entry key for the file, when uploading a single one
        #[arg(long)]
        key: Option<String>,
        /// What entry keys are made from
        #[arg(long, value_enum, default_value = "name")]
        key_from: KeyFrom,
        /// Put every file straight into the destination folder instead of mirroring local folders
        #[arg(long)]
        flatten: bool,
        /// Upload again even when a file of the same name and size is already stored
        #[arg(long)]
        force: bool,
        /// Show what would be uploaded, replaced and skipped, without changing anything
        #[arg(long)]
        dry_run: bool,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show the state and public address of assets
    Show {
        /// Media source id
        source: String,
        /// Entry keys
        #[arg(required = true)]
        keys: Vec<String>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete assets and the files behind them
    Delete {
        /// Media source id
        source: String,
        /// Entry keys
        #[arg(required = true)]
        keys: Vec<String>,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Convert an image and save the result next to it
    #[command(
        after_help = "Convert with one or more presets, or with parameters given here. The result is \
        saved as <name>-<preset>.<format>, or <name>-converted.<format> without a preset.\n\n\
        Examples:\n  \
        occtoo media convert hero.jpg --preset web-large --preset thumbnail\n  \
        occtoo media convert hero.jpg --size 1200 --format webp --quality 80\n  \
        occtoo media convert hero.png --size 800 --mode fill-background --padding 5 --background FFFFFF"
    )]
    Convert {
        /// The image to convert
        file: PathBuf,
        /// Convert with this preset. Repeat it for several results
        #[arg(long = "preset")]
        presets: Vec<String>,
        #[command(flatten)]
        parameters: ParameterArgs,
        /// Folder to save the results in. Defaults to the folder of the image
        #[arg(long)]
        out: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Manage conversion presets: stored conversion parameters to convert with by name
    #[command(subcommand)]
    Presets(PresetsCommand),
}

#[derive(Args)]
pub struct ParameterArgs {
    /// Longer side of the result in pixels, from 1 to 8000. Converts without a preset
    #[arg(long)]
    size: Option<u32>,
    /// How the image is placed on the canvas
    #[arg(long, value_enum, default_value = "fit")]
    mode: ModeArg,
    /// The canvas as width:height
    #[arg(long, default_value = "1:1")]
    ratio: String,
    /// File format of the result
    #[arg(long, value_enum, default_value = "webp")]
    format: FormatArg,
    /// Quality of the result, from 1 to 100
    #[arg(long, default_value_t = 85)]
    quality: u32,
    /// Padding on each side in percent, from 0 to 49. Needed with --mode fill-background
    #[arg(long)]
    padding: Option<u32>,
    /// Colour behind transparent areas and padding, as six hex digits: FFFFFF
    #[arg(long)]
    background: Option<String>,
}

#[derive(Subcommand)]
pub enum PresetsCommand {
    /// List conversion presets
    List {
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a conversion preset
    Show {
        /// Preset id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a conversion preset: answer prompts in a terminal, or give JSON through --file or
    /// stdin
    #[command(
        after_help = "JSON input (paddingPercent and background are optional):\n  \
        {\n    \
          \"id\": \"web-large\", \"displayName\": \"Web large\",\n    \
          \"parameters\": {\"mode\": \"Fit\", \"targetSize\": 1600, \"aspectRatio\": \"4:3\",\n                   \
          \"outputFormat\": \"Webp\", \"quality\": 85}\n  \
        }\n\n\
        Modes: Fit, FillBackground (needs paddingPercent), Crop, Auto\n\
        Formats: Jpg, Png, Webp\n\n\
        Examples:\n  \
        occtoo media presets create --file preset.json"
    )]
    Create {
        /// Read the preset from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change a conversion preset: prompts in a terminal, or JSON through --file or stdin
    #[command(
        after_help = "JSON input, both fields optional. A field left out stays as it is; parameters, when \
        given, replace all current parameters:\n  \
        {\"displayName\": \"Web large\", \"parameters\": {\"mode\": \"Fit\", \"targetSize\": 2000, \
        \"aspectRatio\": \"4:3\", \"outputFormat\": \"Webp\", \"quality\": 85}}\n\n\
        Examples:\n  \
        echo '{\"displayName\": \"Web XL\"}' | occtoo media presets edit web-large"
    )]
    Edit {
        /// Preset id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a conversion preset
    Delete {
        /// Preset id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ModeArg {
    /// Scale to fit inside the canvas
    Fit,
    /// Fit inside the canvas minus padding, fill the rest with the background
    FillBackground,
    /// Fill the canvas, crop from the centre
    Crop,
    /// Crop when image and canvas have the same orientation, fit otherwise
    Auto,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum FormatArg {
    Jpg,
    Png,
    Webp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PresetChanges {
    display_name: Option<String>,
    parameters: Option<ConversionParameters>,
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

/// One converted image that was saved.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    conversion: String,
    path: String,
    content_type: String,
    size: u64,
}

pub async fn run(command: MediaCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        MediaCommand::Upload {
            paths,
            to,
            key,
            key_from,
            flatten,
            force,
            dry_run,
            output,
        } => {
            let files = scan(&paths, flatten)?;
            let uploads = upload::planned(files, key_from, key.as_deref())?;
            upload_all(endpoints, uploads, to.as_deref(), force, dry_run, output).await
        }
        MediaCommand::Show {
            source,
            keys,
            output,
        } => show(endpoints, &source, &keys, output).await,
        MediaCommand::Delete { source, keys, yes } => delete(endpoints, &source, &keys, yes).await,
        MediaCommand::Convert {
            file,
            presets,
            parameters,
            out,
            output,
        } => {
            let conversions = conversions(presets, &parameters)?;
            convert(endpoints, &file, conversions, out.as_deref(), output).await
        }
        MediaCommand::Presets(command) => presets(command, endpoints).await,
    }
}

/// Finds the files behind `paths`: a file as it is, a folder with everything in it. With
/// `flatten` no file remembers the folder it came from.
fn scan(paths: &[PathBuf], flatten: bool) -> Result<Vec<LocalFile>> {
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

async fn upload_all(
    endpoints: &Endpoints,
    uploads: Vec<Upload>,
    to: Option<&str>,
    force: bool,
    dry_run: bool,
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let (source_id, base, folders) = match to {
        Some(to) => {
            let (source_id, base) = upload::destination(to).context(
                "--to takes a source id, optionally followed by a folder: <SOURCE>/<FOLDER>",
            )?;
            let folders = client
                .list_source_folders(source_id, None, FOLDER_LIMIT)
                .await?;
            (source_id.to_owned(), base, folders)
        }
        None if can_prompt() => pick_destination(&client).await?,
        None => bail!("pass where to upload to: --to <SOURCE>[/<FOLDER>]"),
    };
    let targets = targets(&uploads, &base, &folders, &source_id)?;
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
        return print_plan(&planned, &base, output);
    }
    let skipped = planned
        .iter()
        .filter(|(_, action)| *action == Action::Skip)
        .map(|(upload, _)| Outcome {
            key: upload.key.clone(),
            file: upload.file.path.display().to_string(),
            status: "skipped",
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
            match send(&client, &source_id, folder_id.as_deref(), batch, &progress).await {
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
    let outcomes: Vec<Outcome> = skipped.chain(sent).collect();
    let failed = outcomes
        .iter()
        .filter(|outcome| outcome.error.is_some())
        .count();
    progress.stop(format!(
        "{} uploaded, {} skipped, {failed} failed",
        pending.len() - failed,
        outcomes.len() - pending.len()
    ));
    match output {
        Some(Output::Json) => print_json(&outcomes)?,
        _ => println!("{}", outcomes_table(&outcomes)),
    }
    if failed > 0 {
        bail!("{failed} of {} files could not be uploaded", outcomes.len());
    }
    Ok(())
}

/// The id of the folder every upload goes into, by entry key. `None` is the root of the source.
/// Fails with every folder that is missing, because the API has no way to create one.
fn targets(
    uploads: &[Upload],
    base: &[String],
    folders: &[SourceFolder],
    source_id: &str,
) -> Result<BTreeMap<String, Option<String>>> {
    let path = |upload: &Upload| [base, &upload.file.folders[..]].concat();
    let missing: Vec<String> = uploads
        .iter()
        .map(path)
        .filter(|names| !names.is_empty() && upload::folder(folders, names).is_none())
        .map(|names| names.join("/"))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if !missing.is_empty() {
        bail!(
            "source `{source_id}` has no folder {}. The API cannot create folders yet: create them \
             in Occtoo Studio, or pass --flatten to put every file into one folder",
            missing.join(", ")
        );
    }
    Ok(uploads
        .iter()
        .map(|upload| {
            let names = path(upload);
            let folder = upload::folder(folders, &names)
                .filter(|folder| folder.parent_id.is_some())
                .map(|folder| folder.id.clone());
            (upload.key.clone(), folder)
        })
        .collect())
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

/// Registers one batch, uploads its files a few at a time and confirms them.
async fn send(
    client: &Client,
    source_id: &str,
    folder_id: Option<&str>,
    batch: &[(&Upload, Action)],
    progress: &cliclack::ProgressBar,
) -> Result<Vec<Outcome>> {
    let asset = |upload: &Upload| NewAsset {
        entry_key: upload.key.clone(),
        filename: upload.filename.clone(),
    };
    let assets: Vec<NewAsset> = batch.iter().map(|(upload, _)| asset(upload)).collect();
    let links = client.replace_assets(source_id, folder_id, &assets).await?;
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
    let content = std::fs::read(&upload.file.path)
        .map_err(|error| format!("could not read the file: {error}"))?;
    client
        .upload(url, content)
        .await
        .map_err(|error| error.to_string())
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
    output: Option<Output>,
) -> Result<()> {
    let rows: Vec<BTreeMap<&str, String>> = planned
        .iter()
        .map(|(upload, action)| {
            BTreeMap::from([
                ("key", upload.key.clone()),
                ("file", upload.file.path.display().to_string()),
                (
                    "folder",
                    [base, &upload.file.folders[..]].concat().join("/"),
                ),
                ("action", format!("{action:?}").to_lowercase()),
            ])
        })
        .collect();
    if let Some(Output::Json) = output {
        return print_json(&rows);
    }
    let mut table = table(&["Key", "File", "Folder", "Would"]);
    table.add_rows(rows.iter().map(|row| {
        ["key", "file", "folder", "action"]
            .map(|column| row.get(column).cloned().unwrap_or_default())
            .to_vec()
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
            outcome.file.clone(),
            match &outcome.error {
                Some(error) => format!("failed: {error}"),
                None => outcome.status.to_owned(),
            },
            outcome.public_url.clone().unwrap_or_default(),
        ]
    }));
    table
}

async fn show(
    endpoints: &Endpoints,
    source_id: &str,
    keys: &[String],
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let mut states: BTreeMap<String, AssetState> = BTreeMap::new();
    for batch in keys.chunks(KEY_BATCH) {
        states.extend(client.asset_states(source_id, batch).await?);
    }
    if let Some(Output::Json) = output {
        return print_json(&states);
    }
    let mut table = table(&["Key", "Status", "File", "Type", "Bytes", "Public address"]);
    table.add_rows(keys.iter().map(|key| match states.get(key) {
        None => vec![key.clone(), "not found".to_owned()],
        Some(state) => vec![
            key.clone(),
            format!("{:?}", state.status),
            state.filename.clone().unwrap_or_default(),
            state.mime_type.clone().unwrap_or_default(),
            state.size.map(|size| size.to_string()).unwrap_or_default(),
            state.public_url.clone().unwrap_or_default(),
        ],
    }));
    println!("{table}");
    Ok(())
}

async fn delete(endpoints: &Endpoints, source_id: &str, keys: &[String], yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let question = format!(
        "Delete {} from `{source_id}`, with the files behind them?",
        match keys {
            [key] => format!("asset `{key}`"),
            keys => format!("{} assets", keys.len()),
        }
    );
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    for batch in keys.chunks(KEY_BATCH) {
        client.delete_assets(source_id, batch).await?;
    }
    eprintln!("Deleted {} assets", keys.len());
    Ok(())
}

/// What to convert with, each under the name its result is saved by.
fn conversions(
    presets: Vec<String>,
    arguments: &ParameterArgs,
) -> Result<Vec<(String, Conversion)>> {
    match (presets.is_empty(), arguments.size) {
        (false, Some(_)) => bail!("pass --preset or --size, not both"),
        (true, None) => bail!(
            "say how to convert: --preset <ID> (see `occtoo media presets list`), or --size <PIXELS>"
        ),
        (false, None) => Ok(presets
            .into_iter()
            .map(|preset| (preset.clone(), Conversion::Preset(preset)))
            .collect()),
        (true, Some(target_size)) => {
            let parameters = ConversionParameters {
                mode: match arguments.mode {
                    ModeArg::Fit => ConversionMode::Fit,
                    ModeArg::FillBackground => ConversionMode::FillBackground,
                    ModeArg::Crop => ConversionMode::Crop,
                    ModeArg::Auto => ConversionMode::Auto,
                },
                target_size,
                aspect_ratio: arguments.ratio.clone(),
                padding_percent: arguments.padding,
                background: arguments.background.clone(),
                output_format: match arguments.format {
                    FormatArg::Jpg => ImageFormat::Jpg,
                    FormatArg::Png => ImageFormat::Png,
                    FormatArg::Webp => ImageFormat::Webp,
                },
                quality: arguments.quality,
            };
            Ok(vec![(
                "converted".to_owned(),
                Conversion::Parameters(parameters),
            )])
        }
    }
}

/// The file name of a result: the name of the original, what it was converted with, and the
/// extension of the converted file.
fn result_name(original: &Path, conversion: &str, converted_filename: &str) -> String {
    let stem = original
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    match Path::new(converted_filename).extension() {
        Some(extension) => format!("{stem}-{conversion}.{}", extension.to_string_lossy()),
        None => format!("{stem}-{conversion}"),
    }
}

async fn convert(
    endpoints: &Endpoints,
    file: &Path,
    conversions: Vec<(String, Conversion)>,
    out: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let filename = file
        .file_name()
        .and_then(|name| name.to_str())
        .with_context(|| format!("`{}` has no usable file name", file.display()))?;
    let content =
        std::fs::read(file).with_context(|| format!("could not read `{}`", file.display()))?;
    let folder = out
        .or_else(|| file.parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let client = auth::client(endpoints).await?;
    let conversion = client.start_image_conversion(filename).await?;
    if content.len() as u64 >= conversion.max_file_size {
        bail!(
            "`{}` is {} bytes; an image to convert must be smaller than {} bytes",
            file.display(),
            content.len(),
            conversion.max_file_size
        );
    }
    let spinner = cliclack::spinner();
    spinner.start("Converting");
    let saved = match convert_each(&client, &conversion, content, file, folder, &conversions).await
    {
        Ok(saved) => saved,
        Err(error) => {
            spinner.error("Conversion failed");
            return Err(error);
        }
    };
    spinner.stop(format!("Converted {} image(s)", saved.len()));
    match output {
        Some(Output::Json) => print_json(&saved),
        _ => {
            saved.iter().for_each(|saved| println!("{}", saved.path));
            Ok(())
        }
    }
}

/// Uploads the original once, then converts and saves it once per conversion.
async fn convert_each(
    client: &Client,
    conversion: &ImageConversion,
    content: Vec<u8>,
    file: &Path,
    folder: &Path,
    conversions: &[(String, Conversion)],
) -> Result<Vec<Saved>> {
    client.upload(&conversion.upload_url, content).await?;
    let mut saved: Vec<Saved> = Vec::new();
    for (name, how) in conversions {
        let converted = client.convert_image(&conversion.id, how).await?;
        let path = folder.join(result_name(file, name, &converted.filename));
        let bytes = client.download(&converted.url).await?;
        std::fs::write(&path, bytes)
            .with_context(|| format!("could not write `{}`", path.display()))?;
        saved.push(Saved {
            conversion: name.clone(),
            path: path.display().to_string(),
            content_type: converted.content_type,
            size: converted.size,
        });
    }
    Ok(saved)
}

async fn presets(command: PresetsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        PresetsCommand::List { output } => {
            let presets = auth::client(endpoints)
                .await?
                .list_conversion_presets(PICK_LIMIT)
                .await?;
            match output {
                Some(Output::Json) => print_json(&presets),
                _ => {
                    println!("{}", presets_table(&presets));
                    Ok(())
                }
            }
        }
        PresetsCommand::Show { id, output } => {
            let preset = auth::client(endpoints)
                .await?
                .conversion_preset(&id)
                .await?;
            print_preset(&preset, output)
        }
        PresetsCommand::Create { file, output } => {
            let from_json: Option<NewConversionPreset> = json_input(file.as_deref())?;
            let preset = match from_json {
                Some(preset) => preset,
                None => prompt_preset()?,
            };
            let preset = auth::client(endpoints)
                .await?
                .create_conversion_preset(&NewConversionPreset {
                    parameters: known(preset.parameters)?,
                    ..preset
                })
                .await?;
            eprintln!("Created preset {}", preset.id);
            print_preset(&preset, output)
        }
        PresetsCommand::Edit { id, file, output } => {
            let from_json: Option<PresetChanges> = json_input(file.as_deref())?;
            let client = auth::client(endpoints).await?;
            let current = client.conversion_preset(&id).await?;
            let settings = match from_json {
                Some(changes) => ConversionPresetSettings {
                    display_name: changes.display_name.unwrap_or(current.display_name),
                    parameters: known(changes.parameters.unwrap_or(current.parameters))?,
                },
                None => prompt_changes(&current)?,
            };
            let preset = client.replace_conversion_preset(&id, &settings).await?;
            eprintln!("Updated preset {}", preset.id);
            print_preset(&preset, output)
        }
        PresetsCommand::Delete { id, yes } => {
            let client = auth::client(endpoints).await?;
            if !confirmed(&format!("Delete preset `{id}`?"), yes)? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client.delete_conversion_preset(&id).await?;
            eprintln!("Deleted preset {id}");
            Ok(())
        }
    }
}

/// Rejects a misspelled mode or format before it is sent.
fn known(parameters: ConversionParameters) -> Result<ConversionParameters> {
    if parameters.mode == ConversionMode::Unknown {
        bail!("unknown mode: use Fit, FillBackground, Crop or Auto");
    }
    if parameters.output_format == ImageFormat::Unknown {
        bail!("unknown output format: use Jpg, Png or Webp");
    }
    Ok(parameters)
}

fn prompt_preset() -> Result<NewConversionPreset> {
    cliclack::intro("Create a conversion preset")?;
    let id: String = cliclack::input("Id").placeholder("web-large").interact()?;
    let display_name: String = cliclack::input("Name").default_input(&id).interact()?;
    Ok(NewConversionPreset {
        id,
        display_name,
        parameters: prompt_parameters(None)?,
    })
}

fn prompt_changes(current: &ConversionPreset) -> Result<ConversionPresetSettings> {
    cliclack::intro(format!("Edit preset {}", current.id))?;
    let display_name: String = cliclack::input("Name")
        .default_input(&current.display_name)
        .interact()?;
    Ok(ConversionPresetSettings {
        display_name,
        parameters: prompt_parameters(Some(&current.parameters))?,
    })
}

/// Asks for conversion parameters, starting from the current ones when there are any.
fn prompt_parameters(current: Option<&ConversionParameters>) -> Result<ConversionParameters> {
    let mode = cliclack::select("Mode")
        .item(ConversionMode::Fit, "Fit", "scale to fit inside the canvas")
        .item(
            ConversionMode::FillBackground,
            "FillBackground",
            "fit with padding, fill the rest with the background",
        )
        .item(
            ConversionMode::Crop,
            "Crop",
            "fill the canvas, crop from the centre",
        )
        .item(
            ConversionMode::Auto,
            "Auto",
            "crop when the orientation matches, fit otherwise",
        )
        .initial_value(current.map_or(ConversionMode::Fit, |current| current.mode))
        .interact()?;
    let target_size: u32 = cliclack::input("Longer side in pixels (1 to 8000)")
        .default_input(
            &current
                .map_or(1600, |current| current.target_size)
                .to_string(),
        )
        .interact()?;
    let aspect_ratio: String = cliclack::input("Canvas as width:height")
        .default_input(current.map_or("1:1", |current| &current.aspect_ratio))
        .interact()?;
    let padding_percent = match mode {
        ConversionMode::FillBackground => Some(
            cliclack::input("Padding on each side in percent (0 to 49)")
                .default_input(
                    &current
                        .and_then(|current| current.padding_percent)
                        .unwrap_or(5)
                        .to_string(),
                )
                .interact()?,
        ),
        _ => None,
    };
    let background: String = cliclack::input("Background as six hex digits (optional)")
        .default_input(
            current
                .and_then(|current| current.background.as_deref())
                .unwrap_or_default(),
        )
        .required(false)
        .interact()?;
    let output_format = cliclack::select("Output format")
        .item(ImageFormat::Webp, "Webp", "")
        .item(ImageFormat::Jpg, "Jpg", "")
        .item(ImageFormat::Png, "Png", "")
        .initial_value(current.map_or(ImageFormat::Webp, |current| current.output_format))
        .interact()?;
    let quality: u32 = cliclack::input("Quality (1 to 100)")
        .default_input(&current.map_or(85, |current| current.quality).to_string())
        .interact()?;
    Ok(ConversionParameters {
        mode,
        target_size,
        aspect_ratio,
        padding_percent,
        background: Some(background).filter(|background| !background.is_empty()),
        output_format,
        quality,
    })
}

fn print_preset(preset: &ConversionPreset, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(preset),
        _ => {
            println!("{}", presets_table(std::slice::from_ref(preset)));
            Ok(())
        }
    }
}

fn presets_table(presets: &[ConversionPreset]) -> Table {
    let mut table = table(&[
        "Id",
        "Name",
        "Version",
        "Mode",
        "Size",
        "Ratio",
        "Format",
        "Quality",
        "Updated (UTC)",
    ]);
    table.add_rows(presets.iter().map(|preset| {
        vec![
            preset.id.clone(),
            preset.display_name.clone(),
            preset.version.to_string(),
            format!("{:?}", preset.parameters.mode),
            preset.parameters.target_size.to_string(),
            preset.parameters.aspect_ratio.clone(),
            format!("{:?}", preset.parameters.output_format),
            preset.parameters.quality.to_string(),
            short_time(&preset.updated_at),
        ]
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(size: Option<u32>) -> ParameterArgs {
        ParameterArgs {
            size,
            mode: ModeArg::Fit,
            ratio: "4:3".to_owned(),
            format: FormatArg::Webp,
            quality: 80,
            padding: None,
            background: None,
        }
    }

    #[test]
    fn conversions_presets_are_named_after_their_id() {
        let conversions = conversions(vec!["thumb".to_owned()], &arguments(None)).unwrap();
        assert_eq!(conversions[0].0, "thumb");
    }

    #[test]
    fn conversions_neither_preset_nor_size_is_rejected() {
        let error = conversions(Vec::new(), &arguments(None)).unwrap_err();
        assert!(error.to_string().contains("--preset"));
    }

    #[test]
    fn conversions_preset_and_size_together_are_rejected() {
        assert!(conversions(vec!["thumb".to_owned()], &arguments(Some(100))).is_err());
    }

    #[test]
    fn result_name_takes_the_extension_of_the_converted_file() {
        let name = result_name(
            Path::new("shots/hero.final.png"),
            "thumb",
            "hero.final.webp",
        );
        assert_eq!(name, "hero.final-thumb.webp");
    }
}
