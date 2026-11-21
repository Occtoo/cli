use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    Client, NewSource, PropertyDefinition, PropertyType, Source, SourceChanges, SourceFilter,
    SourceProperty, SourceStatus, SourceType,
};
use serde::{Deserialize, Serialize};

use super::auth;
use crate::Endpoints;
use crate::input::{can_prompt, confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

mod entries;
mod import;
mod ingest;

const PICK_LIMIT: usize = 500;
const PICK_ROWS: usize = 15;
const PROPERTY_LIMIT: usize = 1000;
// ponytail: the ceiling on entries per request is set per organization and 500 is what Occtoo
// Studio sends. Read the ceiling from the API if organizations with a lower one show up.
const BATCH: usize = 500;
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
        The first row names the columns. The column named `id`, or else the first column, holds \
        the entry id; every other column \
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
    /// Look at and delete single entries of a source
    #[command(subcommand)]
    Entries(EntriesCommand),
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
pub enum EntriesCommand {
    /// Show entries as they are stored, by id
    #[command(
        after_help = "The API reads entries by id only: it cannot list a source. What was written a \
        moment ago may not be there yet, as entries are processed in the background.\n\n\
        Examples:\n  \
        occtoo sources entries show products sku-1 sku-2\n  \
        occtoo sources entries show products sku-1 --output json | jq '.[0].properties'\n  \
        xargs occtoo sources entries show products < ids.txt"
    )]
    Show {
        /// Source id
        source: String,
        /// Entry ids
        #[arg(required = true)]
        ids: Vec<String>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete entries by id
    Delete {
        /// Source id
        source: String,
        /// Entry ids
        #[arg(required = true)]
        ids: Vec<String>,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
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
        } => ingest::run(endpoints, &source, file.as_deref(), output).await,
        SourcesCommand::Import {
            source,
            file,
            delimiter,
            yes,
            output,
        } => import::run(endpoints, &source, &file, delimiter, yes, output).await,
        SourcesCommand::Entries(EntriesCommand::Show {
            source,
            ids,
            output,
        }) => entries::show(endpoints, &source, &ids, output).await,
        SourcesCommand::Entries(EntriesCommand::Delete { source, ids, yes }) => {
            entries::delete(endpoints, &source, &ids, yes).await
        }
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
