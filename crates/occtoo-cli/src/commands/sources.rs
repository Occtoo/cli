use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use comfy_table::presets::UTF8_FULL_CONDENSED;
use comfy_table::{ContentArrangement, Table};
use occtoo::{
    Client, NewSource, Source, SourceChanges, SourceFilter, SourceProperty, SourceStatus,
    SourceType,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::auth;
use crate::Endpoints;

const PICK_LIMIT: usize = 500;
const PICK_ROWS: usize = 15;
const PROPERTY_LIMIT: usize = 1000;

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
    /// Create a source: answer prompts in a terminal, or give JSON through --file or stdin
    #[command(after_help = "JSON input:\n  \
        {\"id\": \"products\", \"name\": \"Products\", \"description\": \"optional\", \"type\": \"Generic\"}\n\n\
        Examples:\n  \
        occtoo sources create --file source.json\n  \
        echo '{\"id\": \"products\", \"name\": \"Products\"}' | occtoo sources create")]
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
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Output {
    Table,
    Json,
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
    }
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
    let from_json: Option<NewSource> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let new_source = match from_json {
        Some(new_source) => new_source,
        None => prompt_new_source()?,
    };
    let source = client.create_source(&new_source).await?;
    eprintln!("Created source {}", source.id);
    print_source(&source, output)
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

/// Reads the JSON body of a create or edit: from `file`, else from piped stdin. `None` in a
/// terminal, where the caller asks instead.
fn json_input<T: DeserializeOwned>(file: Option<&Path>) -> Result<Option<T>> {
    let text = match file {
        Some(path) => std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?,
        None if std::io::stdin().is_terminal() => return Ok(None),
        None => std::io::read_to_string(std::io::stdin()).context("could not read stdin")?,
    };
    if text.trim().is_empty() {
        bail!("no input: pipe a JSON document to stdin or pass --file <PATH>");
    }
    serde_json::from_str(&text)
        .map(Some)
        .context("the JSON input does not fit this command; see --help for the expected fields")
}

fn prompt_new_source() -> Result<NewSource> {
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
    Ok(NewSource {
        id,
        name,
        description: Some(description).filter(|description| !description.is_empty()),
        kind: Some(kind),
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

fn can_prompt() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

async fn print_details(client: &Client, source: &Source, output: Option<Output>) -> Result<()> {
    let properties = client
        .list_source_properties(&source.id, PROPERTY_LIMIT)
        .await?;
    match output {
        Some(Output::Json) => print_json(&Details {
            source,
            properties: &properties,
        }),
        None if properties.len() > PICK_ROWS && can_prompt() && std::io::stdout().is_terminal() => {
            println!("{}", details_table(source));
            browse_properties(&properties)
        }
        _ => {
            println!("{}", details_table(source));
            if !properties.is_empty() {
                println!("{}", properties_table(&properties));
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
                    property.kind.as_deref().unwrap_or("untyped"),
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

fn print_json(value: &impl Serialize) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).context("could not encode the output")?
    );
    Ok(())
}

fn table(header: &[&str]) -> Table {
    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(header.to_vec());
    table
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
            property.kind.clone().unwrap_or_default(),
            property.delimiter.clone().unwrap_or_default(),
            property.state.clone(),
        ]
    }));
    table
}

fn property_table(property: &SourceProperty) -> Table {
    let mut table = table(&["Property", &property.id]);
    table.add_rows([
        vec!["Name".to_owned(), property.display_name.clone()],
        vec![
            "Description".to_owned(),
            property.description.clone().unwrap_or_default(),
        ],
        vec!["Type".to_owned(), property.kind.clone().unwrap_or_default()],
        vec![
            "Delimiter".to_owned(),
            property.delimiter.clone().unwrap_or_default(),
        ],
        vec!["State".to_owned(), property.state.clone()],
    ]);
    table
}

// ponytail: cuts an RFC 3339 timestamp to minutes and assumes it is UTC, which is what the API
// returns. Parse it with a date library if timestamps with other offsets ever appear.
fn short_time(timestamp: &str) -> String {
    timestamp
        .get(..16)
        .map_or_else(|| timestamp.to_owned(), |minutes| minutes.replace('T', " "))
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
        let property = |id: &str, name: &str, kind: Option<&str>| SourceProperty {
            id: id.to_owned(),
            display_name: name.to_owned(),
            description: None,
            kind: kind.map(str::to_owned),
            delimiter: None,
            state: "Active".to_owned(),
        };
        let items = property_items(&[
            property("sku", "Sku", Some("Text")),
            property("price", "List price", None),
        ]);
        assert_eq!(items[0].1, "sku    Sku         Text");
        assert_eq!(items[1].1, "price  List price  untyped");
    }

    #[test]
    fn short_time_rfc3339_is_cut_to_minutes() {
        assert_eq!(short_time("2026-11-19T20:58:35.123Z"), "2026-11-19 20:58");
        assert_eq!(short_time("soon"), "soon");
    }
}
