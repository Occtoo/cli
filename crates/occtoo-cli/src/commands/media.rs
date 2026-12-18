use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    AssetState, Body, Client, ColorProfile, Conversion, ConversionJobStatus, ConversionMetadata,
    ConversionMode, ConversionParameters, ConversionPreset, ConversionPresetSettings,
    ConvertedImage, ImageConversion, ImageConversionJob, ImageFormat, NewConversionPreset,
};
use serde::{Deserialize, Serialize};

use super::auth;
use crate::Endpoints;
use crate::input::{confirmed, explicit, json_input};
use crate::output::{Output, print_json, save, short_time, table};
use crate::upload::KeyFrom;

mod upload;

/// The API takes this many keys when reading or deleting.
const KEY_BATCH: usize = 50;
const PICK_LIMIT: usize = 500;
const PICK_ROWS: usize = 15;
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Subcommand)]
pub enum MediaCommand {
    /// Upload files or whole folders into a media source
    #[command(
        after_help = "A folder is uploaded with everything in it: `photos/shoes/front.jpg` goes into the \
        folder photos/shoes below the destination, which is created when the source does not have \
        it. Hidden files are left out.\n\n\
        The entry key of a file is its name without the extension, so `sku-123.jpg` becomes the entry \
        `sku-123`. Characters other than letters, digits, `_` and `-` become `-`.\n\n\
        Uploading again is safe: a file whose name and size match what is stored is skipped, a changed \
        one replaces what is there.\n\n\
        --metadata takes a CSV or Excel file with a row per file. Column `file` names the file, by \
        its name or as much of its path as tells it apart; column `key`, when there is one, sets its \
        entry key; every other column is a property of the source, named `title`, or `title(en)` for \
        a value in one language:\n    \
        file,key,title(en),photographer,tags\n    \
        shoes/front.jpg,sku-1-front,Front view,Ann Lee,shoe|summer\n  \
        An empty cell leaves a value as it is. `occtoo media manifest` writes such a file to fill. \
        --set gives every file the same value; a row of the metadata file wins over it, and an \
        empty value (`--set title=`) clears the property.\n\n\
        Examples:\n  \
        occtoo media upload hero.jpg --to productImages\n  \
        occtoo media upload ./photos --to productImages --metadata photos.csv\n  \
        occtoo media upload ./photos --to productImages --set photographer=\"Ann Lee\"\n  \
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
        /// A CSV or Excel file that gives files their properties, and optionally their entry keys
        #[arg(long, value_name = "FILE")]
        metadata: Option<PathBuf>,
        /// Set this property on every file. Repeat for several
        #[arg(long, value_name = "PROPERTY=VALUE")]
        set: Vec<String>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Write a metadata file to fill for an upload: a row per file, a column per property
    #[command(
        after_help = "The file is CSV, written to stdout. Fill in the cells, by hand, in a \
        spreadsheet or by a script, and pass it to `occtoo media upload --metadata`. The `key` \
        column holds the entry key each file would get; change it to give a file another key.\n\n\
        Examples:\n  \
        occtoo media manifest ./photos --to productImages > photos.csv\n  \
        occtoo media manifest ./photos --to productImages --languages en,sv > photos.csv\n  \
        occtoo media upload ./photos --to productImages --metadata photos.csv"
    )]
    Manifest {
        /// Files and folders that will be uploaded
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// The media source they will go to. Left out in a terminal, you pick from a list
        #[arg(long, value_name = "SOURCE")]
        to: Option<String>,
        /// What entry keys are made from
        #[arg(long, value_enum, default_value = "name")]
        key_from: KeyFrom,
        /// A column per language for every property that has a value per language
        #[arg(long, value_delimiter = ',', value_name = "LANGUAGES")]
        languages: Vec<String>,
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
        after_help = "Convert with one or more presets, or with the parameters given here: without \
        --preset, the flags below and their defaults decide. The result is saved as \
        <name>-<preset>.<format>, or <name>-converted.<format> without a preset.\n\n\
        Examples:\n  \
        occtoo media convert hero.jpg --preset web-large --preset thumbnail\n  \
        occtoo media convert hero.jpg --size 1200 --format webp --quality 80\n  \
        occtoo media convert hero.png --size 800 --mode fill-background --padding 5 --background FFFFFF\n  \
        occtoo media convert packshot.png --mode fill-background --padding 10 --trim --format png \
        --quality 100 --color-profile srgb"
    )]
    Convert {
        /// The image to convert
        file: PathBuf,
        /// Convert with this preset. Repeat it for several results
        #[arg(long = "preset", conflicts_with = "ParameterArgs")]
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
    /// Longer side of the canvas in pixels, from 1 to 8000. Optional with fit and
    /// fill-background, where leaving it out keeps the image's size; needed with crop and auto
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
    /// Padding on each side, from 0 to 100 percent of the image's longer side. Needed with
    /// --mode fill-background
    #[arg(long)]
    padding: Option<u32>,
    /// Colour behind transparent areas and padding, as six hex digits: FFFFFF
    #[arg(long)]
    background: Option<String>,
    /// Scale up an image smaller than the canvas. Needs --size
    #[arg(long)]
    enlarge: bool,
    /// Cut away edges that are transparent or exactly the colour of the top-left pixel
    #[arg(long)]
    trim: bool,
    /// Fail when the result's shorter side would be under this many pixels, from 1 to 8000
    #[arg(long)]
    minimum_size: Option<u32>,
    /// Which metadata of the original the result keeps
    #[arg(long, value_enum, default_value = "copyright")]
    metadata: MetadataArg,
    /// Which colour profile the result embeds. Its pixels are sRGB either way
    #[arg(long, value_enum, default_value = "none")]
    color_profile: ColorProfileArg,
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
    #[command(after_help = "JSON input:\n  \
        {\n    \
          \"id\": \"web-large\", \"displayName\": \"Web large\", \
          \"description\": \"Product pages\",\n    \
          \"parameters\": {\"mode\": \"Fit\", \"targetSize\": 1600, \"aspectRatio\": \"4:3\",\n                   \
          \"outputFormat\": \"Webp\", \"quality\": 85}\n  \
        }\n\n\
        Optional: description; in parameters targetSize (with Fit and FillBackground), aspectRatio \
        (with Fit), paddingPercent, background, enlarge, trim, minimumSize, metadata and \
        colorProfile.\n\n\
        Modes: Fit, FillBackground (needs paddingPercent), Crop and Auto (need targetSize)\n\
        Formats: Jpg, Png, Webp\n\
        Metadata: Copyright, None\n\
        Colour profiles: None, Srgb\n\n\
        Examples:\n  \
        occtoo media presets create --file preset.json")]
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
        after_help = "JSON input, every field optional. A field left out stays as it is, a null \
        description removes it, and parameters, when given, replace all current parameters:\n  \
        {\"displayName\": \"Web large\", \"description\": \"Product pages\", \
        \"parameters\": {\"mode\": \"Fit\", \"targetSize\": 2000, \"aspectRatio\": \"4:3\", \
        \"outputFormat\": \"Webp\", \"quality\": 85}}\n\n\
        The parameter fields and their values are listed in \
        `occtoo media presets create --help`.\n\n\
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

#[derive(Clone, Copy, ValueEnum)]
pub enum MetadataArg {
    /// Keep the copyright and author fields
    Copyright,
    /// Keep no metadata
    None,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ColorProfileArg {
    /// Embed no profile
    None,
    /// Embed an sRGB profile
    Srgb,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PresetChanges {
    display_name: Option<String>,
    #[serde(default, deserialize_with = "explicit")]
    description: Option<Option<String>>,
    parameters: Option<ConversionParameters>,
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
            metadata,
            set,
            output,
        } => {
            let described = metadata.as_deref().map(upload::read_metadata).transpose()?;
            let files = upload::without(upload::scan(&paths, flatten)?, metadata.as_deref());
            let uploads =
                crate::upload::planned(files, key_from, key.as_deref(), described.as_ref())?;
            let job = upload::Job {
                to: to.as_deref(),
                force,
                dry_run,
                columns: described
                    .as_ref()
                    .map_or(&[], |described| &described.columns),
                set: &set,
                output,
            };
            upload::upload_all(endpoints, uploads, &job).await
        }
        MediaCommand::Manifest {
            paths,
            to,
            key_from,
            languages,
        } => upload::manifest(endpoints, &paths, to.as_deref(), key_from, &languages).await,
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
            let conversions = conversions(presets, &parameters);
            convert(endpoints, &file, conversions, out.as_deref(), output).await
        }
        MediaCommand::Presets(command) => presets(command, endpoints).await,
    }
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

/// What to convert with, each under the name its result is saved by: the presets, or the
/// parameters when there are none.
fn conversions(presets: Vec<String>, arguments: &ParameterArgs) -> Vec<(String, Conversion)> {
    if !presets.is_empty() {
        return presets
            .into_iter()
            .map(|preset| (preset.clone(), Conversion::Preset(preset)))
            .collect();
    }
    let parameters = ConversionParameters {
        mode: match arguments.mode {
            ModeArg::Fit => ConversionMode::Fit,
            ModeArg::FillBackground => ConversionMode::FillBackground,
            ModeArg::Crop => ConversionMode::Crop,
            ModeArg::Auto => ConversionMode::Auto,
        },
        target_size: arguments.size,
        aspect_ratio: Some(arguments.ratio.clone()),
        padding_percent: arguments.padding,
        background: arguments.background.clone(),
        output_format: match arguments.format {
            FormatArg::Jpg => ImageFormat::Jpg,
            FormatArg::Png => ImageFormat::Png,
            FormatArg::Webp => ImageFormat::Webp,
        },
        quality: arguments.quality,
        enlarge: arguments.enlarge,
        trim: arguments.trim,
        minimum_size: arguments.minimum_size,
        metadata: match arguments.metadata {
            MetadataArg::Copyright => ConversionMetadata::Copyright,
            MetadataArg::None => ConversionMetadata::None,
        },
        color_profile: match arguments.color_profile {
            ColorProfileArg::None => ColorProfile::None,
            ColorProfileArg::Srgb => ColorProfile::Srgb,
        },
        other: serde_json::Map::new(),
    };
    vec![("converted".to_owned(), Conversion::Parameters(parameters))]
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
    let size = std::fs::metadata(file)
        .with_context(|| format!("could not read `{}`", file.display()))?
        .len();
    let folder = out
        .or_else(|| file.parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let client = auth::client(endpoints).await?;
    let conversion = client.start_image_conversion(filename).await?;
    if size >= conversion.max_file_size {
        bail!(
            "`{}` is {size} bytes; an image to convert must be smaller than {} bytes",
            file.display(),
            conversion.max_file_size
        );
    }
    let spinner = cliclack::spinner();
    spinner.start("Converting");
    let saved = match convert_each(&client, &conversion, file, folder, &conversions).await {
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

/// Sends the file at `path` to a signed address. It is read as it is sent, so it never has to
/// fit in memory.
async fn send_file(client: &Client, path: &Path, url: &str) -> Result<()> {
    let unreadable = || format!("could not read `{}`", path.display());
    let file = tokio::fs::File::open(path).await.with_context(unreadable)?;
    let size = file.metadata().await.with_context(unreadable)?.len();
    client.upload(url, Body::from(file), size).await?;
    Ok(())
}

/// Uploads the original once, then converts and saves it once per conversion.
async fn convert_each(
    client: &Client,
    conversion: &ImageConversion,
    file: &Path,
    folder: &Path,
    conversions: &[(String, Conversion)],
) -> Result<Vec<Saved>> {
    send_file(client, file, &conversion.upload_url).await?;
    let mut saved: Vec<Saved> = Vec::new();
    for (name, how) in conversions {
        let job = client.convert_image(&conversion.id, how).await?;
        let converted = finished(client, job, name).await?;
        let path = folder.join(result_name(file, name, &converted.filename));
        save(client.download(&converted.url).await?, &path).await?;
        saved.push(Saved {
            conversion: name.clone(),
            path: path.display().to_string(),
            content_type: converted.content_type,
            size: converted.size,
        });
    }
    Ok(saved)
}

/// Waits until a conversion job ends and returns the converted image. `name` is what the
/// conversion's result is saved by.
async fn finished(
    client: &Client,
    queued: ImageConversionJob,
    name: &str,
) -> Result<ConvertedImage> {
    let id = queued.id.clone();
    if let Some(outcome) = outcome(queued, name) {
        return outcome;
    }
    loop {
        tokio::time::sleep(POLL_INTERVAL).await;
        if let Some(outcome) = outcome(client.conversion_job(&id).await?, name) {
            return outcome;
        }
    }
}

/// The converted image of a completed job or the error of a failed one, or `None` while the job
/// has not ended.
fn outcome(job: ImageConversionJob, name: &str) -> Option<Result<ConvertedImage>> {
    match job.status {
        ConversionJobStatus::Completed => Some(
            job.result
                .with_context(|| format!("conversion `{name}` finished but returned no result")),
        ),
        ConversionJobStatus::Failed => Some(Err(anyhow!(
            "conversion `{name}` failed: {}",
            job.error.as_deref().unwrap_or("no reason given")
        ))),
        ConversionJobStatus::Queued
        | ConversionJobStatus::Running
        | ConversionJobStatus::Unknown => None,
    }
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
                    description: changes.description.unwrap_or(current.description),
                    parameters: changes
                        .parameters
                        .map(known)
                        .transpose()?
                        .unwrap_or(current.parameters),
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

/// Rejects a misspelled mode, format, metadata, colour profile or field before it is sent.
fn known(parameters: ConversionParameters) -> Result<ConversionParameters> {
    if parameters.mode == ConversionMode::Unknown {
        bail!("unknown mode: use Fit, FillBackground, Crop or Auto");
    }
    if parameters.output_format == ImageFormat::Unknown {
        bail!("unknown output format: use Jpg, Png or Webp");
    }
    if parameters.metadata == ConversionMetadata::Unknown {
        bail!("unknown metadata: use Copyright or None");
    }
    if parameters.color_profile == ColorProfile::Unknown {
        bail!("unknown colour profile: use None or Srgb");
    }
    if !parameters.other.is_empty() {
        let fields = parameters
            .other
            .keys()
            .map(|field| format!("`{field}`"))
            .collect::<Vec<_>>()
            .join(", ");
        bail!(
            "unknown field {fields} in parameters; use only the fields listed in \
            `occtoo media presets create --help`"
        );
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
        description: prompt_optional_text("Description", "have no description", None)?,
        parameters: prompt_parameters(None)?,
    })
}

fn prompt_changes(current: &ConversionPreset) -> Result<ConversionPresetSettings> {
    if let Some(field) = unknown_setting(&current.parameters) {
        bail!(
            "preset `{}` has a {field} this version of the CLI doesn't know, so the prompts can't \
            show it; give the changes as JSON through --file or stdin, with all parameters, or \
            update the CLI",
            current.id
        );
    }
    cliclack::intro(format!("Edit preset {}", current.id))?;
    let display_name: String = cliclack::input("Name")
        .default_input(&current.display_name)
        .interact()?;
    Ok(ConversionPresetSettings {
        display_name,
        description: prompt_optional_text(
            "Description",
            "have no description",
            current.description.as_deref(),
        )?,
        parameters: prompt_parameters(Some(&current.parameters))?,
    })
}

/// The first setting, by its JSON name, whose value this version reads as unknown.
fn unknown_setting(parameters: &ConversionParameters) -> Option<&'static str> {
    [
        ("mode", parameters.mode == ConversionMode::Unknown),
        (
            "outputFormat",
            parameters.output_format == ImageFormat::Unknown,
        ),
        (
            "metadata",
            parameters.metadata == ConversionMetadata::Unknown,
        ),
        (
            "colorProfile",
            parameters.color_profile == ColorProfile::Unknown,
        ),
    ]
    .into_iter()
    .find(|(_, unknown)| *unknown)
    .map(|(field, _)| field)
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
    let current_size = current.and_then(|current| current.target_size);
    let target_size = match mode {
        ConversionMode::Fit | ConversionMode::FillBackground => prompt_optional_number(
            "Longer side in pixels (1 to 8000)",
            "keep the image's size",
            current_size,
        )?,
        _ => Some(
            cliclack::input("Longer side in pixels (1 to 8000)")
                .default_input(&current_size.unwrap_or(1600).to_string())
                .interact()?,
        ),
    };
    let aspect_ratio: String = cliclack::input("Canvas as width:height")
        .default_input(
            current
                .and_then(|current| current.aspect_ratio.as_deref())
                .unwrap_or("1:1"),
        )
        .interact()?;
    let padding_percent = match mode {
        ConversionMode::FillBackground => Some(
            cliclack::input(
                "Padding on each side in percent of the image's longer side (0 to 100)",
            )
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
    let background = prompt_optional_text(
        "Background as six hex digits",
        "use the image's own background",
        current.and_then(|current| current.background.as_deref()),
    )?;
    let trim = cliclack::confirm("Cut away edges that are transparent or the top-left colour?")
        .initial_value(current.is_some_and(|current| current.trim))
        .interact()?;
    let enlarge = match target_size {
        Some(_) => cliclack::confirm("Scale up an image smaller than the canvas?")
            .initial_value(current.is_some_and(|current| current.enlarge))
            .interact()?,
        None => false,
    };
    let minimum_size = prompt_optional_number(
        "Shortest side the result must have in pixels (1 to 8000)",
        "skip the check",
        current.and_then(|current| current.minimum_size),
    )?;
    let output_format = cliclack::select("Output format")
        .item(ImageFormat::Webp, "Webp", "")
        .item(ImageFormat::Jpg, "Jpg", "")
        .item(ImageFormat::Png, "Png", "")
        .initial_value(current.map_or(ImageFormat::Webp, |current| current.output_format))
        .interact()?;
    let quality: u32 = cliclack::input("Quality (1 to 100)")
        .default_input(&current.map_or(85, |current| current.quality).to_string())
        .interact()?;
    let metadata = cliclack::select("Metadata")
        .item(
            ConversionMetadata::Copyright,
            "Copyright",
            "keep the copyright and author fields",
        )
        .item(ConversionMetadata::None, "None", "keep no metadata")
        .initial_value(current.map_or(ConversionMetadata::default(), |current| current.metadata))
        .interact()?;
    let color_profile = cliclack::select("Colour profile")
        .item(ColorProfile::None, "None", "embed no profile")
        .item(ColorProfile::Srgb, "Srgb", "embed an sRGB profile")
        .initial_value(current.map_or(ColorProfile::default(), |current| current.color_profile))
        .interact()?;
    Ok(ConversionParameters {
        mode,
        target_size,
        aspect_ratio: Some(aspect_ratio),
        padding_percent,
        background,
        output_format,
        quality,
        enlarge,
        trim,
        minimum_size,
        metadata,
        color_profile,
        other: current
            .map(|current| current.other.clone())
            .unwrap_or_default(),
    })
}

/// What to do with the current value of an optional setting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Keep,
    Replace,
    Clear,
}

/// Asks whether to keep, replace or clear the current value of an optional setting; without one,
/// the answer is to replace it. `none` says what none does.
fn prompt_change(prompt: &str, none: &str, current: Option<&str>) -> Result<Change> {
    match current {
        Some(current) => Ok(cliclack::select(prompt)
            .item(Change::Keep, current, "keep it")
            .item(Change::Replace, "Another value", "")
            .item(Change::Clear, "None", none)
            .interact()?),
        None => Ok(Change::Replace),
    }
}

/// Asks for an optional whole number. With a current one, the user first keeps, replaces or
/// clears it; when typing, empty means none. `none` says what none does.
fn prompt_optional_number(prompt: &str, none: &str, current: Option<u32>) -> Result<Option<u32>> {
    let current_text = current.map(|current| current.to_string());
    match prompt_change(prompt, none, current_text.as_deref())? {
        Change::Keep => Ok(current),
        Change::Clear => Ok(None),
        Change::Replace => {
            let answer: String = cliclack::input(format!("{prompt}, empty to {none}"))
                .required(false)
                .validate(|answer: &String| {
                    match answer.is_empty() || answer.parse::<u32>().is_ok() {
                        true => Ok(()),
                        false => Err("a whole number, or nothing"),
                    }
                })
                .interact()?;
            Ok(answer.parse().ok())
        }
    }
}

/// Asks for optional text. With a current one, the user first keeps, replaces or clears it;
/// when typing, empty means none. `none` says what none does.
fn prompt_optional_text(prompt: &str, none: &str, current: Option<&str>) -> Result<Option<String>> {
    match prompt_change(prompt, none, current)? {
        Change::Keep => Ok(current.map(str::to_owned)),
        Change::Clear => Ok(None),
        Change::Replace => {
            let answer: String = cliclack::input(format!("{prompt}, empty to {none}"))
                .required(false)
                .interact()?;
            Ok(Some(answer).filter(|answer| !answer.is_empty()))
        }
    }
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
            preset
                .parameters
                .target_size
                .map(|size| size.to_string())
                .unwrap_or_default(),
            preset.parameters.aspect_ratio.clone().unwrap_or_default(),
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

    fn arguments() -> ParameterArgs {
        ParameterArgs {
            size: None,
            mode: ModeArg::Fit,
            ratio: "4:3".to_owned(),
            format: FormatArg::Webp,
            quality: 80,
            padding: None,
            background: None,
            enlarge: false,
            trim: false,
            minimum_size: None,
            metadata: MetadataArg::Copyright,
            color_profile: ColorProfileArg::None,
        }
    }

    #[test]
    fn conversions_presets_are_named_after_their_id() {
        let conversions = conversions(vec!["thumb".to_owned()], &arguments());
        assert_eq!(conversions[0].0, "thumb");
    }

    #[test]
    fn conversions_without_preset_converts_with_the_parameters() {
        let conversions = conversions(Vec::new(), &arguments());
        let [(name, Conversion::Parameters(parameters))] = conversions.as_slice() else {
            panic!("expected one conversion with parameters");
        };
        assert_eq!(name, "converted");
        assert_eq!(parameters.target_size, None);
    }

    #[test]
    fn known_parameters_with_an_unknown_field_are_rejected() {
        let parameters: ConversionParameters = serde_json::from_value(serde_json::json!({
            "mode": "Fit",
            "targetSize": 800,
            "aspectRatio": "1:1",
            "outputFormat": "Webp",
            "quality": 80,
            "trimm": true
        }))
        .unwrap();
        let error = known(parameters).unwrap_err();
        assert!(error.to_string().contains("`trimm`"));
    }

    fn stored(colour_profile: &str) -> ConversionParameters {
        serde_json::from_value(serde_json::json!({
            "mode": "Fit",
            "targetSize": 800,
            "aspectRatio": "1:1",
            "outputFormat": "Webp",
            "quality": 80,
            "colorProfile": colour_profile
        }))
        .unwrap()
    }

    #[test]
    fn unknown_setting_names_a_colour_profile_this_version_does_not_know() {
        assert_eq!(unknown_setting(&stored("Original")), Some("colorProfile"));
    }

    #[test]
    fn unknown_setting_known_values_are_none() {
        assert_eq!(unknown_setting(&stored("Srgb")), None);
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
