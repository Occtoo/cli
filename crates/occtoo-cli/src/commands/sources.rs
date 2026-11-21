use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use apache_avro::types::Value as AvroValue;
use apache_avro::{Reader as AvroReader, Schema};
use calamine::{Reader as _, Xlsx, XlsxCellReader};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    Client, EntryValue, IngestReceipt, NewSource, PropertyDefinition, PropertyType, Source,
    SourceChanges, SourceEntry, SourceFilter, SourceProperty, SourceStatus, SourceType,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::auth;
use crate::Endpoints;
use crate::import::{self, Column, Format, Row};
use crate::input::{can_prompt, confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const PICK_LIMIT: usize = 500;
const PICK_ROWS: usize = 15;
const PROPERTY_LIMIT: usize = 1000;
// ponytail: the ceiling on entries per request is set per organization and 500 is what Occtoo
// Studio sends. Read the ceiling from the API if organizations with a lower one show up.
const BATCH: usize = 500;
const SAMPLE_ROWS: usize = 3;
const SAMPLE_WIDTH: usize = 28;
const SEND_ATTEMPTS: u32 = 5;
const PROPERTY_TYPES: [(PropertyType, &str); 9] = [
    (PropertyType::Text, "one string"),
    (PropertyType::LocalizedText, "one string per language"),
    (PropertyType::List, "several strings"),
    (PropertyType::LocalizedList, "several strings per language"),
    (PropertyType::Boolean, "true or false"),
    (PropertyType::Integer, "a whole number"),
    (PropertyType::Decimal, "a number with decimals"),
    (PropertyType::Timestamp, "a point in time"),
    (PropertyType::Wildcard, "any value, stored as given"),
];

#[derive(Subcommand)]
pub enum SourcesCommand {
    /// List sources. In a terminal, type to filter and press Enter to see one
    List {
        /// Only sources whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Only sources of this type
        #[arg(long = "type", value_enum)]
        kind: Option<TypeArg>,
        /// Only sources with this status
        #[arg(long, value_enum)]
        status: Option<StatusArg>,
        /// Maximum number of sources to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Print a plain table or JSON instead of the interactive list
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a source and its properties. In a terminal a long property list is searchable
    Show {
        /// Source id. Left out in a terminal, you pick from a list
        id: Option<String>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a source and its properties: answer prompts in a terminal, or give JSON through
    /// --file or stdin
    #[command(
        after_help = "JSON input (description, type and properties are optional):\n  \
        {\n    \
          \"id\": \"products\", \"name\": \"Products\", \"description\": \"...\", \"type\": \"Generic\",\n    \
          \"properties\": [\n      \
            {\"id\": \"sku\", \"displayName\": \"SKU\", \"type\": \"Text\"},\n      \
            {\"id\": \"tags\", \"type\": \"List\", \"delimiter\": \",\"}\n    \
          ]\n  \
        }\n\n\
        Source types: Generic, Media\n\
        Property types: Text, LocalizedText, List, LocalizedList, Boolean, Integer, Decimal, \
        Timestamp, Wildcard\n\
        A property without displayName is named after its id.\n\n\
        Examples:\n  \
        occtoo sources create --file source.json\n  \
        echo '{\"id\": \"products\", \"name\": \"Products\"}' | occtoo sources create"
    )]
    Create {
        /// Read the source from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change the name or description of a source: prompts in a terminal, or JSON through
    /// --file or stdin
    #[command(
        after_help = "JSON input, both fields optional, an empty description clears it:\n  \
        {\"name\": \"Products\", \"description\": \"All products\"}\n\n\
        Examples:\n  \
        occtoo sources edit products --file changes.json\n  \
        echo '{\"name\": \"Catalogue\"}' | occtoo sources edit products"
    )]
    Edit {
        /// Source id. Left out in a terminal, you pick from a list
        id: Option<String>,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Write a few entries to a source: answer prompts in a terminal, or give JSON through
    /// --file or stdin. For a CSV, Excel or Avro file, see `occtoo sources import`
    #[command(
        after_help = "JSON input, as the API takes it. An entry with \"delete\": true is removed:\n  \
        {\"entries\": [\n    \
          {\"id\": \"sku-1\", \"properties\": [\n      \
            {\"id\": \"name\", \"value\": \"Blue chair\", \"language\": \"en\"},\n      \
            {\"id\": \"price\", \"value\": 100.5},\n      \
            {\"id\": \"tags\", \"value\": [\"summer\", \"sale\"]}\n    \
          ]},\n    \
          {\"id\": \"sku-old\", \"delete\": true}\n  \
        ]}\n\n\
        A value is a string, a number, true or false, a list of strings, or null to clear it, and \
        has to fit the type of its property. A property the source does not have yet is created \
        with the type of its first value.\n\n\
        Examples:\n  \
        occtoo sources ingest products\n  \
        occtoo sources ingest products --file entries.json"
    )]
    Ingest {
        /// Source id
        source: String,
        /// Read the entries from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Import the entries of a CSV, Excel or Avro file. Shows what it found in the file and asks
    /// before it writes
    #[command(
        after_help = "The file is read as it is sent, so its size does not matter. Rows that cannot be \
        imported are skipped and listed, with the reason, in a file whose path is printed at the end.\n\n\
        CSV (.csv, .tsv, .txt) and Excel (.xlsx, first worksheet):\n  \
        The first row names the columns. The first column holds the entry id; every other column \
        is a property, named `price`, or `name(en)` for a value in one language:\n    \
        sku,name(en),name(sv),price,tags\n    \
        sku-1,Blue chair,Blå stol,100.5,summer|sale\n  \
        CSV is UTF-8, separated by comma, semicolon, tab or pipe.\n\n\
        Avro (.avro, object container file, uncompressed or deflate):\n  \
        One record per entry. The field named `id`, or else the first field, is the entry id; \
        every other field is a property named after the field:\n    \
        string, enum, uuid               text\n    \
        int, long, float, double         number\n    \
        boolean                          true or false\n    \
        timestamp-millis/micros/nanos    timestamp\n    \
        date                             text, as 2026-11-20\n    \
        array of strings                 list\n    \
        map of strings                   one text per language, the key being the language\n    \
        map of arrays of strings         one list per language\n    \
        union with null                  null clears the value\n\n\
        A value is read as the type of its property: `12.5` becomes a number for a Decimal \
        property, `a|b` a list for a List property with the delimiter `|`. An empty cell clears the \
        value of a property that has a type. A column the source has no property for creates one from the values it gets; set \
        the type first with `occtoo sources properties set` to decide it yourself.\n\n\
        Examples:\n  \
        occtoo sources import products products.xlsx\n  \
        occtoo sources import products export.csv --delimiter ';' --yes --output json"
    )]
    Import {
        /// Source id
        source: String,
        /// The file to import
        file: PathBuf,
        /// What separates the values of a CSV file. Told from the header row when left out
        #[arg(long)]
        delimiter: Option<char>,
        /// Import without asking
        #[arg(long, short)]
        yes: bool,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Add, change and remove the properties of a source
    #[command(subcommand)]
    Properties(PropertiesCommand),
    /// List the folders of a source
    Folders {
        /// Source id
        id: String,
        /// Only the folders directly inside the folder with this id
        #[arg(long)]
        parent: Option<String>,
        /// Maximum number of folders to return
        #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

#[derive(Subcommand)]
pub enum PropertiesCommand {
    /// Create a property, or change it when it exists: prompts in a terminal, or JSON through
    /// --file or stdin
    #[command(
        after_help = "JSON input, every field optional. A field left out stays as it is; a new property \
        without displayName is named after its id:\n  \
        {\"displayName\": \"Tags\", \"type\": \"List\", \"delimiter\": \",\", \"description\": \"...\"}\n\n\
        Property types: Text, LocalizedText, List, LocalizedList, Boolean, Integer, Decimal, \
        Timestamp, Wildcard\n\
        Changing the type re-indexes the stored values in the background.\n\n\
        Examples:\n  \
        echo '{\"type\": \"Decimal\"}' | occtoo sources properties set products price"
    )]
    Set {
        /// Source id
        source: String,
        /// Property id
        property: String,
        /// Read the property from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a property and its values
    Delete {
        /// Source id
        source: String,
        /// Property id
        property: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TypeArg {
    Generic,
    Media,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StatusArg {
    Active,
    Purging,
}

impl From<TypeArg> for SourceType {
    fn from(kind: TypeArg) -> Self {
        match kind {
            TypeArg::Generic => SourceType::Generic,
            TypeArg::Media => SourceType::Media,
        }
    }
}

impl From<StatusArg> for SourceStatus {
    fn from(status: StatusArg) -> Self {
        match status {
            StatusArg::Active => SourceStatus::Active,
            StatusArg::Purging => SourceStatus::Purging,
        }
    }
}

/// What `create` reads from JSON or collects from prompts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    id: String,
    name: String,
    description: Option<String>,
    #[serde(rename = "type")]
    kind: Option<SourceType>,
    #[serde(default)]
    properties: Vec<PropertyInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PropertyInput {
    id: String,
    display_name: Option<String>,
    #[serde(rename = "type")]
    kind: Option<PropertyType>,
    delimiter: Option<String>,
    description: Option<String>,
}

/// What `properties set` reads from JSON.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PropertyChanges {
    display_name: Option<String>,
    #[serde(rename = "type")]
    kind: Option<PropertyType>,
    delimiter: Option<String>,
    description: Option<String>,
}

impl CreateInput {
    fn new_source(&self) -> NewSource {
        NewSource {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            kind: self.kind,
        }
    }
}

impl PropertyInput {
    fn definition(&self) -> PropertyDefinition {
        PropertyDefinition {
            display_name: self.display_name.clone().unwrap_or_else(|| self.id.clone()),
            kind: self.kind,
            delimiter: self.delimiter.clone(),
            description: self.description.clone(),
        }
    }
}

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

/// What `import` prints at the end.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Imported<'a> {
    source_id: &'a str,
    rows: u64,
    accepted: u64,
    failed: u64,
    errors_file: Option<String>,
}

/// A row that was not imported: one line of the errors file.
#[derive(Serialize)]
struct RowError<'a> {
    row: u64,
    id: &'a str,
    errors: &'a [String],
}

/// What one import works with.
struct ImportJob<'a> {
    client: &'a Client,
    source_id: &'a str,
    path: &'a Path,
    properties: &'a [SourceProperty],
    yes: bool,
    output: Option<Output>,
}

/// The rows of a worksheet, put together from its cells, which come row by row.
struct XlsxRows<'a> {
    cells: XlsxCellReader<'a, BufReader<File>>,
    /// The first cell of the next row: its row, its column and its value.
    ahead: Option<(u32, u32, Value)>,
    /// Whether the last cell was read. Asking the worksheet for more after that is an error.
    finished: bool,
}

impl XlsxRows<'_> {
    fn next_cell(&mut self) -> Result<Option<(u32, u32, Value)>> {
        if self.finished {
            return Ok(None);
        }
        let cell = self.cells.next_cell().context("could not read a cell")?;
        self.finished = cell.is_none();
        Ok(cell.map(|cell| {
            let (row, column) = cell.get_position();
            (row, column, import::excel_cell(cell.get_value()))
        }))
    }
}

impl Iterator for XlsxRows<'_> {
    type Item = Result<Row>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut cell = match self.ahead.take() {
            Some(cell) => Some(cell),
            None => match self.next_cell() {
                Ok(cell) => cell,
                Err(error) => return Some(Err(error)),
            },
        };
        let line = cell.as_ref()?.0;
        let mut cells: Vec<Value> = Vec::new();
        while let Some((row, column, value)) = cell.take() {
            if row != line {
                self.ahead = Some((row, column, value));
                break;
            }
            let column = column as usize;
            cells.resize(cells.len().max(column + 1), Value::Null);
            if let Some(slot) = cells.get_mut(column) {
                *slot = value;
            }
            cell = match self.next_cell() {
                Ok(cell) => cell,
                Err(error) => return Some(Err(error)),
            };
        }
        let number = u64::from(line) + 1;
        Some(Ok(Row {
            number,
            cells,
            done: number,
        }))
    }
}

/// A source together with its properties, as `show` prints it in JSON.
#[derive(Serialize)]
struct Details<'a> {
    #[serde(flatten)]
    source: &'a Source,
    properties: &'a [SourceProperty],
}

pub async fn run(command: SourcesCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        SourcesCommand::List {
            name,
            kind,
            status,
            limit,
            output,
        } => {
            let filter = SourceFilter {
                name,
                kind: kind.map(SourceType::from),
                status: status.map(SourceStatus::from),
            };
            list(endpoints, &filter, limit as usize, output).await
        }
        SourcesCommand::Show { id, output } => show(endpoints, id, output).await,
        SourcesCommand::Create { file, output } => create(endpoints, file.as_deref(), output).await,
        SourcesCommand::Edit { id, file, output } => {
            edit(endpoints, id, file.as_deref(), output).await
        }
        SourcesCommand::Ingest {
            source,
            file,
            output,
        } => ingest(endpoints, &source, file.as_deref(), output).await,
        SourcesCommand::Import {
            source,
            file,
            delimiter,
            yes,
            output,
        } => import_file(endpoints, &source, &file, delimiter, yes, output).await,
        SourcesCommand::Properties(PropertiesCommand::Set {
            source,
            property,
            file,
            output,
        }) => set_property(endpoints, &source, &property, file.as_deref(), output).await,
        SourcesCommand::Properties(PropertiesCommand::Delete {
            source,
            property,
            yes,
        }) => delete_property(endpoints, &source, &property, yes).await,
        SourcesCommand::Folders {
            id,
            parent,
            limit,
            output,
        } => folders(endpoints, &id, parent.as_deref(), limit as usize, output).await,
    }
}

async fn set_property(
    endpoints: &Endpoints,
    source_id: &str,
    property_id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<PropertyChanges> = json_input(file)?;
    if from_json.as_ref().and_then(|changes| changes.kind) == Some(PropertyType::Unknown) {
        bail!("unknown property type; see --help for the property types");
    }
    let client = auth::client(endpoints).await?;
    let current = match client.source_property(source_id, property_id).await {
        Ok(property) => Some(property),
        Err(occtoo::Error::Api { status, .. }) if status.as_u16() == 404 => None,
        Err(error) => return Err(error.into()),
    };
    let current_name = current
        .as_ref()
        .map(|property| property.display_name.clone());
    let definition = match from_json {
        Some(changes) => PropertyDefinition {
            display_name: changes
                .display_name
                .or(current_name)
                .unwrap_or_else(|| property_id.to_owned()),
            kind: changes.kind,
            delimiter: changes.delimiter,
            description: changes.description,
        },
        None => prompt_definition(property_id, current.as_ref())?,
    };
    let property = client
        .upsert_source_property(source_id, property_id, &definition)
        .await?;
    eprintln!("Saved property {}", property.id);
    match output {
        Some(Output::Json) => print_json(&property),
        _ => {
            println!("{}", property_table(&property));
            Ok(())
        }
    }
}

async fn delete_property(
    endpoints: &Endpoints,
    source_id: &str,
    property_id: &str,
    yes: bool,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let question =
        format!("Delete property `{property_id}` of source `{source_id}` and its values?");
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client
        .delete_source_property(source_id, property_id)
        .await?;
    eprintln!("Deleted property {property_id}");
    Ok(())
}

async fn folders(
    endpoints: &Endpoints,
    id: &str,
    parent_id: Option<&str>,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let folders = auth::client(endpoints)
        .await?
        .list_source_folders(id, parent_id, limit)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&folders);
    }
    let mut table = table(&["Path", "Name", "Id", "Updated (UTC)"]);
    table.add_rows(folders.iter().map(|folder| {
        vec![
            folder.path.clone(),
            folder.display_name.clone(),
            folder.id.clone(),
            short_time(&folder.updated_at),
        ]
    }));
    println!("{table}");
    Ok(())
}

async fn list(
    endpoints: &Endpoints,
    filter: &SourceFilter,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let sources = client.list_sources(filter, limit).await?;
    match output {
        Some(Output::Json) => print_json(&sources),
        _ if sources.is_empty() => {
            eprintln!("No sources found");
            Ok(())
        }
        None if can_prompt() && std::io::stdout().is_terminal() => {
            print_details(&client, pick(&sources)?, None).await
        }
        _ => {
            println!("{}", sources_table(&sources));
            Ok(())
        }
    }
}

async fn show(endpoints: &Endpoints, id: Option<String>, output: Option<Output>) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let id = match id {
        Some(id) => id,
        None => pick_id(&client).await?,
    };
    print_details(&client, &client.source(&id).await?, output).await
}

async fn create(endpoints: &Endpoints, file: Option<&Path>, output: Option<Output>) -> Result<()> {
    let from_json = json_input::<CreateInput>(file)?
        .map(validated)
        .transpose()?;
    let client = auth::client(endpoints).await?;
    let input = match from_json {
        Some(input) => input,
        None => validated(prompt_create()?)?,
    };
    let source = client.create_source(&input.new_source()).await?;
    eprintln!("Created source {}", source.id);
    let properties = create_properties(&client, &source.id, &input.properties).await?;
    print_with_properties(&source, &properties, output)
}

/// Rejects input the API would refuse only after the source already exists.
fn validated(input: CreateInput) -> Result<CreateInput> {
    if input.kind == Some(SourceType::Unknown) {
        bail!("unknown source type: use Generic or Media");
    }
    if let Some(property) = input
        .properties
        .iter()
        .find(|property| property.kind == Some(PropertyType::Unknown))
    {
        bail!(
            "property `{}` has an unknown type; see --help for the property types",
            property.id
        );
    }
    let duplicate = input
        .properties
        .iter()
        .enumerate()
        .find(|(index, property)| {
            input
                .properties
                .iter()
                .take(*index)
                .any(|earlier| earlier.id == property.id)
        });
    if let Some((_, property)) = duplicate {
        bail!("property `{}` is listed more than once", property.id);
    }
    Ok(input)
}

// ponytail: one request per property, one at a time. Send them concurrently if sources with
// hundreds of properties make create slow.
async fn create_properties(
    client: &Client,
    source_id: &str,
    inputs: &[PropertyInput],
) -> Result<Vec<SourceProperty>> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let progress = cliclack::progress_bar(inputs.len() as u64);
    progress.start("Creating properties");
    let mut created = Vec::with_capacity(inputs.len());
    for input in inputs {
        let outcome = client
            .upsert_source_property(source_id, &input.id, &input.definition())
            .await;
        match outcome {
            Ok(property) => {
                created.push(property);
                progress.inc(1);
            }
            Err(error) => {
                progress.error("Stopped");
                return Err(anyhow::Error::new(error).context(format!(
                    "source `{source_id}` now exists with {} of {} properties; \
                     property `{}` could not be created",
                    created.len(),
                    inputs.len(),
                    input.id
                )));
            }
        }
    }
    progress.stop(format!("Created {} properties", created.len()));
    Ok(created)
}

async fn edit(
    endpoints: &Endpoints,
    id: Option<String>,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<SourceChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let (id, changes) = match (id, from_json) {
        (Some(id), Some(changes)) => (id, changes),
        (None, Some(_)) => bail!("pass the id of the source to edit: occtoo sources edit <ID>"),
        (id, None) => {
            let id = match id {
                Some(id) => id,
                None => pick_id(&client).await?,
            };
            let current = client.source(&id).await?;
            (id, prompt_changes(&current)?)
        }
    };
    if changes.name.is_none() && changes.description.is_none() {
        bail!("nothing to change: give a new name, a new description, or both");
    }
    let source = client.update_source(&id, &changes).await?;
    eprintln!("Updated source {}", source.id);
    print_source(&source, output)
}

fn prompt_create() -> Result<CreateInput> {
    cliclack::intro("Create a source")?;
    let id: String = cliclack::input("Id").placeholder("products").interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let description: String = cliclack::input("Description (optional)")
        .required(false)
        .interact()?;
    let kind = cliclack::select("Type")
        .item(SourceType::Generic, "Generic", "entries with properties")
        .item(SourceType::Media, "Media", "files")
        .interact()?;
    Ok(CreateInput {
        id,
        name,
        description: Some(description).filter(|description| !description.is_empty()),
        kind: Some(kind),
        properties: prompt_properties()?,
    })
}

fn prompt_properties() -> Result<Vec<PropertyInput>> {
    let mut properties = Vec::new();
    loop {
        let question = if properties.is_empty() {
            "Add a property?"
        } else {
            "Add another property?"
        };
        if !cliclack::confirm(question).interact()? {
            return Ok(properties);
        }
        properties.push(prompt_property()?);
    }
}

fn prompt_property() -> Result<PropertyInput> {
    let id: String = cliclack::input("Property id")
        .placeholder("sku")
        .interact()?;
    let definition = prompt_definition(&id, None)?;
    Ok(PropertyInput {
        id,
        display_name: Some(definition.display_name),
        kind: definition.kind,
        delimiter: definition.delimiter,
        description: None,
    })
}

/// Asks for the name, type and delimiter of a property, starting from what it has now.
fn prompt_definition(id: &str, current: Option<&SourceProperty>) -> Result<PropertyDefinition> {
    let display_name: String = cliclack::input("Property name")
        .default_input(current.map_or(id, |property| &property.display_name))
        .interact()?;
    let kind = PROPERTY_TYPES
        .iter()
        .fold(cliclack::select("Property type"), |select, (kind, hint)| {
            select.item(*kind, kind, hint)
        })
        .initial_value(
            current
                .and_then(|property| property.kind)
                .unwrap_or(PropertyType::Text),
        )
        .interact()?;
    let delimiter = match kind {
        PropertyType::List | PropertyType::LocalizedList => Some(
            cliclack::input("List delimiter")
                .default_input(
                    current
                        .and_then(|property| property.delimiter.as_deref())
                        .unwrap_or(","),
                )
                .interact()?,
        ),
        _ => None,
    };
    Ok(PropertyDefinition {
        display_name,
        kind: Some(kind),
        delimiter,
        description: None,
    })
}

fn prompt_changes(current: &Source) -> Result<SourceChanges> {
    cliclack::intro(format!("Edit source {}", current.id))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let description: String = cliclack::input("Description (empty clears it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    Ok(changes(current, name, description))
}

/// Keeps only the answers that differ from the current source.
fn changes(current: &Source, name: String, description: String) -> SourceChanges {
    SourceChanges {
        name: Some(name).filter(|name| *name != current.name),
        description: Some(description).filter(|description| {
            description != current.description.as_deref().unwrap_or_default()
        }),
    }
}

async fn pick_id(client: &Client) -> Result<String> {
    if !can_prompt() {
        bail!("pass the source id, for example: occtoo sources show <ID>");
    }
    let sources = client
        .list_sources(&SourceFilter::default(), PICK_LIMIT)
        .await?;
    if sources.is_empty() {
        bail!("there are no sources yet: create one with `occtoo sources create`");
    }
    Ok(pick(&sources)?.id.clone())
}

fn pick(sources: &[Source]) -> Result<&Source> {
    let items: Vec<(usize, String, String)> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            (
                index,
                format!("{} ({})", source.name, source.id),
                source.kind.to_string(),
            )
        })
        .collect();
    let index = cliclack::select("Sources (type to filter)")
        .items(&items)
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    sources
        .get(index)
        .context("the selected source is no longer in the list")
}

async fn print_details(client: &Client, source: &Source, output: Option<Output>) -> Result<()> {
    let properties = client
        .list_source_properties(&source.id, PROPERTY_LIMIT)
        .await?;
    match output {
        None if properties.len() > PICK_ROWS && can_prompt() && std::io::stdout().is_terminal() => {
            println!("{}", details_table(source));
            browse_properties(&properties)
        }
        _ => print_with_properties(source, &properties, output),
    }
}

fn print_with_properties(
    source: &Source,
    properties: &[SourceProperty],
    output: Option<Output>,
) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(&Details { source, properties }),
        _ => {
            println!("{}", details_table(source));
            if !properties.is_empty() {
                println!("{}", properties_table(properties));
            }
            Ok(())
        }
    }
}

/// Lets the user search a long property list and look at one property at a time, until Esc.
fn browse_properties(properties: &[SourceProperty]) -> Result<()> {
    let items = property_items(properties);
    let title = format!(
        "{} properties (type to filter, Enter for details, Esc to leave)",
        properties.len()
    );
    loop {
        let picked = cliclack::select(&title)
            .items(&items)
            .filter_mode()
            .max_rows(PICK_ROWS)
            .interact();
        match picked {
            Ok(index) => {
                if let Some(property) = properties.get(index) {
                    println!("{}", property_table(property));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
}

/// One picker row per property: id, name and type in aligned columns, so all three can be
/// searched.
fn property_items(properties: &[SourceProperty]) -> Vec<(usize, String, String)> {
    let width = |text: fn(&SourceProperty) -> &str| {
        properties
            .iter()
            .map(|property| text(property).chars().count())
            .max()
            .unwrap_or_default()
    };
    let (id_width, name_width) = (width(|p| &p.id), width(|p| &p.display_name));
    properties
        .iter()
        .enumerate()
        .map(|(index, property)| {
            (
                index,
                format!(
                    "{:<id_width$}  {:<name_width$}  {}",
                    property.id,
                    property.display_name,
                    property
                        .kind
                        .map_or_else(|| "untyped".to_owned(), |kind| kind.to_string()),
                ),
                property.state.clone(),
            )
        })
        .collect()
}

fn print_source(source: &Source, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(source),
        _ => {
            println!("{}", details_table(source));
            Ok(())
        }
    }
}

fn sources_table(sources: &[Source]) -> Table {
    let mut table = table(&["Id", "Name", "Type", "Status", "Updated (UTC)"]);
    table.add_rows(sources.iter().map(|source| {
        vec![
            source.id.clone(),
            source.name.clone(),
            source.kind.to_string(),
            source.status.to_string(),
            short_time(&source.updated_at),
        ]
    }));
    table
}

fn details_table(source: &Source) -> Table {
    let mut table = table(&["Source", &source.id]);
    table.add_rows([
        vec!["Name".to_owned(), source.name.clone()],
        vec![
            "Description".to_owned(),
            source.description.clone().unwrap_or_default(),
        ],
        vec!["Type".to_owned(), source.kind.to_string()],
        vec!["Status".to_owned(), source.status.to_string()],
        vec!["Created (UTC)".to_owned(), short_time(&source.created_at)],
        vec!["Updated (UTC)".to_owned(), short_time(&source.updated_at)],
    ]);
    table
}

fn properties_table(properties: &[SourceProperty]) -> Table {
    let mut table = table(&["Property", "Name", "Type", "Delimiter", "State"]);
    table.add_rows(properties.iter().map(|property| {
        vec![
            property.id.clone(),
            property.display_name.clone(),
            type_name(property),
            property.delimiter.clone().unwrap_or_default(),
            property.state.clone(),
        ]
    }));
    table
}

fn type_name(property: &SourceProperty) -> String {
    property
        .kind
        .map(|kind| kind.to_string())
        .unwrap_or_default()
}

fn property_table(property: &SourceProperty) -> Table {
    let mut table = table(&["Property", &property.id]);
    table.add_rows([
        vec!["Name".to_owned(), property.display_name.clone()],
        vec![
            "Description".to_owned(),
            property.description.clone().unwrap_or_default(),
        ],
        vec!["Type".to_owned(), type_name(property)],
        vec![
            "Delimiter".to_owned(),
            property.delimiter.clone().unwrap_or_default(),
        ],
        vec!["State".to_owned(), property.state.clone()],
    ]);
    table
}

async fn ingest(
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

async fn import_file(
    endpoints: &Endpoints,
    source_id: &str,
    path: &Path,
    delimiter: Option<char>,
    yes: bool,
    output: Option<Output>,
) -> Result<()> {
    let format = import::format(path).with_context(|| {
        format!(
            "`{}` is not a file this command reads: it takes .csv, .tsv, .xlsx and .avro",
            path.display()
        )
    })?;
    let unreadable = || format!("could not read `{}`", path.display());
    let client = auth::client(endpoints).await?;
    let properties = client
        .list_source_properties(source_id, PROPERTY_LIMIT)
        .await?;
    let job = ImportJob {
        client: &client,
        source_id,
        path,
        properties: &properties,
        yes,
        output,
    };
    match format {
        Format::Csv => {
            let size = std::fs::metadata(path).with_context(unreadable)?.len();
            let mut rows = csv_rows(path, delimiter).with_context(unreadable)?;
            import_rows(&job, &mut rows, Some(size)).await
        }
        Format::Xlsx => {
            let mut workbook: Xlsx<BufReader<File>> =
                calamine::open_workbook(path).with_context(unreadable)?;
            let sheet = workbook
                .sheet_names()
                .into_iter()
                .next()
                .with_context(|| format!("`{}` has no worksheet", path.display()))?;
            let cells = workbook
                .worksheet_cells_reader(&sheet)
                .with_context(unreadable)?;
            let last_row = u64::from(cells.dimensions().end.0) + 1;
            let mut rows = XlsxRows {
                cells,
                ahead: None,
                finished: false,
            };
            import_rows(&job, &mut rows, Some(last_row)).await
        }
        Format::Avro => {
            let file = File::open(path).with_context(unreadable)?;
            let reader = AvroReader::new(BufReader::new(file)).with_context(unreadable)?;
            let mut rows = avro_rows(reader)?;
            import_rows(&job, &mut rows, None).await
        }
    }
}

/// The rows of a CSV file, read one at a time. A row's position is its line and how many bytes
/// of the file come before it.
fn csv_rows(path: &Path, delimiter: Option<char>) -> Result<impl Iterator<Item = Result<Row>>> {
    let delimiter = match delimiter {
        Some(delimiter) => {
            u8::try_from(delimiter).context("--delimiter takes one ASCII character")?
        }
        None => BufReader::new(File::open(path)?)
            .lines()
            .next()
            .transpose()?
            .map_or(b',', |header| import::delimiter(&header)),
    };
    let records = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .trim(csv::Trim::All)
        .from_path(path)?
        .into_records();
    Ok(records.map(|record| {
        let record = record.context("the file is not valid CSV in UTF-8")?;
        let (number, done) = record
            .position()
            .map_or((0, 0), |position| (position.line(), position.byte()));
        Ok(Row {
            number,
            cells: record
                .iter()
                .map(|field| Value::String(field.to_owned()))
                .collect(),
            done,
        })
    }))
}

/// The rows of an Avro file: the names of its fields first, then one row per record. The field
/// named `id`, or else the first field, is moved to the front, where the entry id is read from.
fn avro_rows<'a>(
    reader: AvroReader<'a, BufReader<File>>,
) -> Result<impl Iterator<Item = Result<Row>> + 'a> {
    let Schema::Record(record) = reader.writer_schema() else {
        bail!("the Avro file has to hold records, one per entry");
    };
    let names: Vec<Value> = record
        .fields
        .iter()
        .map(|field| Value::String(field.name.clone()))
        .collect();
    let id = names
        .iter()
        .position(|name| import::text(name).eq_ignore_ascii_case("id"))
        .unwrap_or(0);
    let id_first = move |mut cells: Vec<Value>| {
        if id < cells.len() {
            let cell = cells.remove(id);
            cells.insert(0, cell);
        }
        cells
    };
    let header = Row {
        number: 0,
        cells: id_first(names),
        done: 0,
    };
    let records = reader.zip(1u64..).map(move |(record, number)| {
        let AvroValue::Record(fields) = record.context("the file is not valid Avro")? else {
            bail!("record {number} of the Avro file is not a record");
        };
        let cells = fields
            .into_iter()
            .map(|(name, value)| {
                import::avro_cell(value).map_err(|error| anyhow!("field `{name}`: {error}"))
            })
            .collect::<Result<Vec<Value>>>()?;
        Ok(Row {
            number,
            cells: id_first(cells),
            done: number,
        })
    });
    Ok(std::iter::once(Ok(header)).chain(records))
}

fn blank(row: &Row) -> bool {
    row.cells.iter().all(|cell| import::text(cell).is_empty())
}

/// Checks the header, shows a sample and asks, then sends the rows in batches as they are read.
/// `total` is where the last row is, in the unit of `Row::done`, when the reader knows it.
async fn import_rows(
    job: &ImportJob<'_>,
    rows: &mut dyn Iterator<Item = Result<Row>>,
    total: Option<u64>,
) -> Result<()> {
    let file = job.path.display();
    let unreadable = || format!("could not read `{file}`");
    let mut rows = rows.filter(|row| !row.as_ref().is_ok_and(blank));
    let header = rows
        .next()
        .transpose()
        .with_context(unreadable)?
        .with_context(|| format!("`{file}` is empty"))?;
    let columns = import::columns(&header.cells).map_err(|errors| {
        anyhow!(
            "the header of `{file}` cannot be used, nothing was imported:\n  {}",
            errors.join("\n  ")
        )
    })?;
    if columns.is_empty() {
        bail!("`{file}` has no columns besides the entry id, so there is nothing to import");
    }
    let sample: Vec<Row> = rows
        .by_ref()
        .take(SAMPLE_ROWS)
        .collect::<Result<_>>()
        .with_context(unreadable)?;
    if sample.is_empty() {
        bail!("`{file}` has a header but no rows");
    }
    let properties: BTreeMap<String, &SourceProperty> = job
        .properties
        .iter()
        .map(|property| (property.id.to_lowercase(), property))
        .collect();
    eprintln!("{}", preview(&header, &columns, &sample, &properties));
    let question = format!("Import `{file}` into `{}`?", job.source_id);
    if !confirmed(&question, job.yes)? {
        eprintln!("Nothing was imported.");
        return Ok(());
    }

    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let errors_path = std::env::temp_dir().join(format!(
        "occtoo-import-{}-{started}-{}.jsonl",
        job.source_id,
        std::process::id()
    ));
    let unwritable = || format!("could not write `{}`", errors_path.display());
    let mut report = BufWriter::new(File::create(&errors_path).with_context(unwritable)?);
    let progress = match total {
        Some(total) => cliclack::progress_bar(total),
        None => cliclack::spinner(),
    };
    progress.start(format!("Importing into {}", job.source_id));

    // ponytail: every entry id of the file is kept in memory to spot one that comes twice, some
    // 50 MB per million rows. Check within a batch only if files get too large for that.
    let mut seen: HashSet<String> = HashSet::new();
    let mut batch: Vec<(u64, SourceEntry)> = Vec::with_capacity(BATCH);
    let (mut read, mut accepted, mut failed) = (0u64, 0u64, 0u64);
    let mut stopped: Option<anyhow::Error> = None;
    // A row of `None` after the last one sends what is left in the batch.
    let ended = std::iter::once(None);
    for row in sample
        .into_iter()
        .map(Ok)
        .chain(rows)
        .map(Some)
        .chain(ended)
    {
        let done = match row {
            Some(Ok(row)) => {
                read += 1;
                let problems = match import::entry(&row.cells, &columns, &properties) {
                    Ok(entry) if seen.insert(entry.id.clone()) => {
                        batch.push((row.number, entry));
                        Vec::new()
                    }
                    Ok(_) => vec!["The entry id is used by an earlier row.".to_owned()],
                    Err(problems) => problems,
                };
                if !problems.is_empty() {
                    failed += 1;
                    let id = row.cells.first().map(import::text).unwrap_or_default();
                    record(&mut report, row.number, &id, &problems).with_context(unwritable)?;
                }
                Some(row.done)
            }
            Some(Err(error)) => {
                stopped = Some(error.context(format!("the rest of `{file}` could not be read")));
                None
            }
            None => None,
        };
        if batch.len() == BATCH || (done.is_none() && !batch.is_empty()) {
            match send(job.client, job.source_id, &batch, &mut report).await {
                Ok(refused) => {
                    accepted += batch.len() as u64 - refused;
                    failed += refused;
                    batch.clear();
                }
                Err(error) => {
                    stopped = Some(error);
                    break;
                }
            }
        }
        match (done, total) {
            (Some(done), Some(_)) => progress.set_position(done),
            (Some(_), None) => progress.set_message(format!(
                "Importing into {}: {read} rows read",
                job.source_id
            )),
            (None, _) => break,
        }
    }

    report.flush().with_context(unwritable)?;
    let errors_file = match failed {
        // Best effort: an empty errors file left behind in the temporary folder does no harm.
        0 => std::fs::remove_file(&errors_path).ok().and(None),
        _ => Some(errors_path.display().to_string()),
    };
    let summary = format!("{accepted} accepted, {failed} failed of {read} rows read");
    match &stopped {
        Some(_) => progress.error(format!("Import stopped: {summary}")),
        None => progress.stop(summary),
    }
    let imported = Imported {
        source_id: job.source_id,
        rows: read,
        accepted,
        failed,
        errors_file,
    };
    match job.output {
        Some(Output::Json) => print_json(&imported)?,
        _ => println!("{}", imported_table(&imported)),
    }
    if accepted > 0 {
        eprintln!("Occtoo accepted the entries and processes them in the background.");
    }
    match (stopped, &imported.errors_file) {
        (Some(error), _) => Err(error.context(format!(
            "the import stopped after {accepted} accepted rows; importing the file again \
             overwrites them with the same values"
        ))),
        (None, Some(errors_file)) => {
            bail!("{failed} row(s) were not imported; they are listed in {errors_file}")
        }
        (None, None) => Ok(()),
    }
}

/// Sends one batch and gives the number of rows the API refused. A request is accepted as a
/// whole or not at all, so the refused rows are written to the report and the others sent again.
async fn send(
    client: &Client,
    source_id: &str,
    batch: &[(u64, SourceEntry)],
    report: &mut BufWriter<File>,
) -> Result<u64> {
    let entries: Vec<SourceEntry> = batch.iter().map(|(_, entry)| entry.clone()).collect();
    let error = match send_patiently(client, source_id, &entries).await {
        Ok(_) => return Ok(0),
        Err(error) => error,
    };
    let refused: BTreeMap<usize, Vec<String>> = error
        .field_errors()
        .into_iter()
        .filter_map(|(place, messages)| Some((import::entry_index(&place)?, messages)))
        .fold(BTreeMap::new(), |mut refused, (index, messages)| {
            refused.entry(index).or_default().extend(messages);
            refused
        });
    if refused.is_empty() {
        return Err(error.into());
    }
    for (index, messages) in &refused {
        if let Some((row, entry)) = batch.get(*index) {
            record(report, *row, &entry.id, messages).context("could not write the errors file")?;
        }
    }
    let rest: Vec<&(u64, SourceEntry)> = batch
        .iter()
        .enumerate()
        .filter(|(index, _)| !refused.contains_key(index))
        .map(|(_, row)| row)
        .collect();
    let entries: Vec<SourceEntry> = rest.iter().map(|(_, entry)| entry.clone()).collect();
    if !entries.is_empty() {
        send_patiently(client, source_id, &entries).await?;
    }
    Ok(refused.len() as u64)
}

/// Sends entries, waiting and trying again while the API is busy or cannot be reached.
async fn send_patiently(
    client: &Client,
    source_id: &str,
    entries: &[SourceEntry],
) -> Result<IngestReceipt, occtoo::Error> {
    let mut attempt = 1;
    loop {
        match client.ingest_source_entries(source_id, entries).await {
            Err(error) if error.is_retryable() && attempt < SEND_ATTEMPTS => {
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                attempt += 1;
            }
            result => return result,
        }
    }
}

fn record(report: &mut BufWriter<File>, row: u64, id: &str, errors: &[String]) -> Result<()> {
    serde_json::to_writer(&mut *report, &RowError { row, id, errors })?;
    writeln!(report)?;
    Ok(())
}

/// What the file holds, for the person to check before it is imported: every column with the
/// type its values are read as and the values of the first rows.
fn preview(
    header: &Row,
    columns: &[Column],
    sample: &[Row],
    properties: &BTreeMap<String, &SourceProperty>,
) -> Table {
    let shown = |row: &Row, index: usize| {
        let text = row.cells.get(index).map(import::text).unwrap_or_default();
        console::truncate_str(&text, SAMPLE_WIDTH, "…").into_owned()
    };
    let line = |index: usize, reads_as: String| {
        [shown(header, index), reads_as]
            .into_iter()
            .chain(sample.iter().map(|row| shown(row, index)))
            .collect::<Vec<String>>()
    };
    let titles: Vec<String> = ["Column".to_owned(), "Read as".to_owned()]
        .into_iter()
        .chain(sample.iter().map(|row| format!("Row {}", row.number)))
        .collect();
    let mut table = table(&titles.iter().map(String::as_str).collect::<Vec<_>>());
    table.add_row(line(0, "entry id".to_owned()));
    table.add_rows(columns.iter().map(|column| {
        let reads_as = match properties.get(&column.property.to_lowercase()) {
            Some(property) if property.kind.is_some() => type_name(property),
            Some(_) => "no type yet".to_owned(),
            None => "new property".to_owned(),
        };
        line(column.index, reads_as)
    }));
    table
}

fn imported_table(imported: &Imported) -> Table {
    let mut table = table(&["Source", "Rows", "Accepted", "Failed"]);
    table.add_row(vec![
        imported.source_id.to_owned(),
        imported.rows.to_string(),
        imported.accepted.to_string(),
        imported.failed.to_string(),
    ]);
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, description: Option<&str>) -> Source {
        Source {
            id: "products".to_owned(),
            name: name.to_owned(),
            description: description.map(str::to_owned),
            status: SourceStatus::Active,
            kind: SourceType::Generic,
            created_at: "2026-11-19T20:58:35.123Z".to_owned(),
            updated_at: "2026-11-19T20:58:35.123Z".to_owned(),
        }
    }

    #[test]
    fn changes_same_answers_changes_nothing() {
        let changes = changes(
            &source("Products", None),
            "Products".to_owned(),
            String::new(),
        );
        assert!(changes.name.is_none() && changes.description.is_none());
    }

    #[test]
    fn changes_emptied_description_is_sent_as_empty_to_clear_it() {
        let changes = changes(
            &source("Products", Some("old")),
            "Products".to_owned(),
            String::new(),
        );
        assert_eq!(changes.description.as_deref(), Some(""));
        assert!(changes.name.is_none());
    }

    #[test]
    fn property_items_pads_id_and_name_to_aligned_columns() {
        let property = |id: &str, name: &str, kind: Option<PropertyType>| SourceProperty {
            id: id.to_owned(),
            display_name: name.to_owned(),
            description: None,
            kind,
            delimiter: None,
            state: "Active".to_owned(),
        };
        let items = property_items(&[
            property("sku", "Sku", Some(PropertyType::Text)),
            property("price", "List price", None),
        ]);
        assert_eq!(items[0].1, "sku    Sku         Text");
        assert_eq!(items[1].1, "price  List price  untyped");
    }

    fn create_input(json: &str) -> Result<CreateInput> {
        validated(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn validated_duplicate_property_id_fails_naming_it() {
        let error = create_input(
            r#"{"id":"s","name":"S","properties":[{"id":"sku"},{"id":"tags"},{"id":"sku"}]}"#,
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("`sku`"));
    }

    #[test]
    fn validated_misspelled_property_type_fails_naming_the_property() {
        let error =
            create_input(r#"{"id":"s","name":"S","properties":[{"id":"sku","type":"Txt"}]}"#)
                .err()
                .unwrap();
        assert!(error.to_string().contains("`sku`"));
    }

    #[test]
    fn definition_without_display_name_uses_the_id() {
        let input = create_input(r#"{"id":"s","name":"S","properties":[{"id":"sku"}]}"#).unwrap();
        assert_eq!(input.properties[0].definition().display_name, "sku");
    }
}
