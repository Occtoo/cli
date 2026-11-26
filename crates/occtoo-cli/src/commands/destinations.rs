use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use comfy_table::Table;
use occtoo::{
    Client, Destination, DestinationChanges, DestinationEntries, DestinationEntrySearch,
    DestinationFilter, DestinationVersion, NewDestination,
};
use serde::Serialize;
use serde_json::Value;

use super::auth;
use super::cards::sorted_by;
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

mod endpoints;
mod versions;

/// The most versions of a destination that are read to find the latest one.
const VERSION_LIMIT: usize = 1000;

const ENDPOINT_HELP: &str = "JSON input of `create` (description, alias, facet, segments and \
    relations are optional):\n  \
    {\"id\": \"products\", \"name\": \"Products\", \"content\": {\"cardId\": \"product\",\n     \
    \"properties\": [{\"id\": \"title\"}, {\"id\": \"brand\", \"alias\": \"brandName\", \"facet\": {\"size\": 20}}],\n     \
    \"segments\": {\"include\": [\"summer\"], \"exclude\": [\"outlet\"]},\n     \
    \"relations\": [{\"id\": \"productVariants\", \"alias\": \"variants\", \"cardinality\": \"Plural\",\n                    \
    \"content\": {\"cardId\": \"variant\", \"properties\": [{\"id\": \"sku\"}]}}]}}\n\n\
    JSON input of `edit`, every field optional; a field left out stays as it is:\n  \
    {\"content\": {\"cardId\": \"product\", \"properties\": [{\"id\": \"title\"}, {\"id\": \"price\"}]}}\n\
    `content` replaces everything the endpoint returns, so send all of it. To start from what \
    is there:\n  \
    occtoo destinations endpoints show <DESTINATION> <VERSION> <ENDPOINT> --output json | jq '{content}'\n\n\
    Before its version is published an endpoint changes at once. On a published version new \
    content waits as pending until `occtoo destinations publish`; it can add properties, \
    relations and facets but not remove them or change an alias, and name and description are \
    fixed.";

/// The most entries the API returns in one page.
const PAGE: u32 = 500;
const CONTENT_WIDTH: usize = 100;

#[derive(Subcommand)]
pub enum DestinationsCommand {
    /// List destinations
    List {
        /// Only destinations whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Maximum number of destinations to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a destination and its versions
    Show {
        /// Destination id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a destination: answer prompts in a terminal, or give JSON through --file or stdin
    ///
    /// A new destination has no versions: `occtoo destinations versions create` adds the first.
    #[command(
        after_help = "JSON input (description and tags are optional). The id is 3 to 50 letters and \
        digits, becomes part of the address of the published API and cannot change:\n  \
        {\"id\": \"webshop\", \"name\": \"Webshop\", \"description\": \"...\", \"tags\": [\"commerce\"]}\n\n\
        From nothing to a published API:\n  \
        occtoo destinations create\n  \
        occtoo destinations versions create webshop\n  \
        occtoo destinations endpoints create webshop latest\n  \
        occtoo destinations publish webshop"
    )]
    Create {
        /// Read the destination from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change the name, description or tags of a destination: prompts in a terminal, or JSON
    /// through --file or stdin
    #[command(
        after_help = "JSON input, every field optional; a field left out stays as it is:\n  \
        {\"name\": \"Webshop\", \"description\": \"...\", \"tags\": [\"commerce\"]}"
    )]
    Edit {
        /// Destination id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a destination for good
    ///
    /// Refused while the destination has a version: delete its versions first.
    Delete {
        /// Destination id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Publish a version of a destination, or the pending content of a published one, and
    /// wait until it is live
    ///
    /// Progress goes to stderr. Ctrl-C stops the waiting, not the publish:
    /// `occtoo destinations versions show` tells how far it is.
    Publish {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        #[arg(default_value = "latest")]
        version: VersionArg,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Manage the versions of a destination
    #[command(subcommand)]
    Versions(VersionsCommand),
    /// Manage the endpoints of a version of a destination
    #[command(subcommand)]
    Endpoints(EndpointsCommand),
    /// Search the entries a destination publishes
    #[command(subcommand)]
    Entries(DestinationEntriesCommand),
}

#[derive(Subcommand)]
pub enum VersionsCommand {
    /// List the versions of a destination
    List {
        /// Destination id
        destination: String,
        /// Maximum number of versions to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a version with its endpoints and how far its latest publish is
    Show {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        #[arg(default_value = "latest")]
        version: VersionArg,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a version of a destination
    ///
    /// The first version takes its settings from prompts in a terminal, or from JSON through
    /// --file or stdin. A later version is a copy of the latest one with its endpoints and
    /// takes no input; the latest version has to be published.
    #[command(
        after_help = "JSON input of the first version (allowedOrigins and description are optional). \
        authentication is Protected (callers send an access token) or AllowAnonymous, and cannot \
        change later:\n  \
        {\"authentication\": \"Protected\", \"defaultLanguage\": \"en\",\n   \
        \"languages\": [{\"language\": \"en\", \"sourceLanguage\": \"en\"}, {\"language\": \"sv\", \"sourceLanguage\": \"sv\"}],\n   \
        \"allowedOrigins\": [\"https://shop.example.com\"]}\n\n\
        `language` is the code callers send; `sourceLanguage` is the language of the card data \
        served for it."
    )]
    Create {
        /// Destination id
        destination: String,
        /// Read the settings of the first version from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change the languages, allowed origins or description of a version: prompts in a
    /// terminal, or JSON through --file or stdin
    #[command(
        after_help = "JSON input, every field optional; a field left out stays as it is:\n  \
        {\"languages\": [{\"language\": \"en\", \"sourceLanguage\": \"en\"}], \"defaultLanguage\": \"en\",\n   \
        \"allowedOrigins\": [\"*\"], \"description\": \"...\"}"
    )]
    Edit {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a version and what it published
    ///
    /// The version is taken down in the background and has the state DeleteStarted until it
    /// is gone.
    Delete {
        /// Destination id
        destination: String,
        /// Version number
        version: u32,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum EndpointsCommand {
    /// List the endpoints of a version
    List {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        #[arg(default_value = "latest")]
        version: VersionArg,
        /// Maximum number of endpoints to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show an endpoint: what it returns, and the content that waits for the next publish
    Show {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Endpoint id
        endpoint: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Add an endpoint to a version: answer prompts in a terminal to build it from a card, or
    /// give JSON through --file or stdin
    #[command(after_help = ENDPOINT_HELP)]
    Create {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Read the endpoint from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change what an endpoint returns: pick the properties in a terminal, or give JSON
    /// through --file or stdin
    #[command(after_help = ENDPOINT_HELP)]
    Edit {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Endpoint id
        endpoint: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Throw away the content of an endpoint that waits for the next publish
    Discard {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Endpoint id
        endpoint: String,
        /// Discard without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Delete an endpoint
    ///
    /// Refused for the last endpoint of a published version.
    Delete {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Endpoint id
        endpoint: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

/// A version of a destination as it is typed: its number, or `latest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionArg {
    Number(u32),
    Latest,
}

impl FromStr for VersionArg {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match (text, text.parse()) {
            ("latest", _) => Ok(VersionArg::Latest),
            (_, Ok(number)) if number > 0 => Ok(VersionArg::Number(number)),
            _ => Err("a version is a number from 1, or `latest`".to_owned()),
        }
    }
}

/// The number of the version that was asked for: as typed, or the highest the destination has.
async fn version_number(client: &Client, destination: &str, version: VersionArg) -> Result<u32> {
    match version {
        VersionArg::Number(number) => Ok(number),
        VersionArg::Latest => client
            .list_destination_versions(destination, VERSION_LIMIT)
            .await?
            .iter()
            .map(|version| version.version)
            .max()
            .with_context(|| {
                format!(
                    "destination `{destination}` has no version yet: create one with \
                     `occtoo destinations versions create {destination}`"
                )
            }),
    }
}

/// A destination together with its versions, as `show` prints it in JSON.
#[derive(Serialize)]
struct Details<'a> {
    #[serde(flatten)]
    destination: &'a Destination,
    versions: &'a [DestinationVersion],
}

#[derive(Subcommand)]
pub enum DestinationEntriesCommand {
    /// Find the entries one endpoint of a destination publishes, each as the endpoint shows it
    #[command(
        after_help = "A destination has versions, and a version has endpoints: name all three. \
        `occtoo destinations show` lists the versions, `occtoo destinations endpoints list` the \
        endpoints.\n\n\
        --where takes a search predicate as JSON over the properties of the endpoint, as in \
        `occtoo cards entries search`:\n  \
        {\"text\": {\"property\": \"name\", \"eq\": \"Chair\"}}\n\n\
        --file takes the whole request as the API takes it, for paging by cursor, and reads one \
        page:\n  \
        {\"where\": {...}, \"language\": \"en\", \"sort\": [{\"property\": \"name\", \"direction\": \"Ascending\"}],\n   \
        \"limit\": 500, \"after\": \"...\", \"includeTotalCount\": true}\n\n\
        Examples:\n  \
        occtoo destinations entries search webshop latest products --limit 5\n  \
        occtoo destinations entries search webshop 1 products --sort name --count\n  \
        occtoo destinations entries search webshop 1 products --output json | jq '.items[].content'"
    )]
    Search {
        /// Destination id
        destination: String,
        /// Version number, or `latest`
        version: VersionArg,
        /// Endpoint of that version
        endpoint: String,
        #[command(flatten)]
        query: QueryArgs,
        /// Read the whole search request from this JSON file instead of the flags
        #[arg(
            long,
            short,
            conflicts_with_all = ["filter", "language", "sort", "count", "limit"]
        )]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

#[derive(Args)]
pub struct QueryArgs {
    /// Only entries that match this search predicate
    #[arg(long = "where", value_name = "JSON")]
    filter: Option<String>,
    /// The language the search works in, for localized values
    #[arg(long)]
    language: Option<String>,
    /// Order by this property; add `:desc` for largest first. Repeat for several
    #[arg(long, value_name = "PROPERTY[:asc|desc]")]
    sort: Vec<String>,
    /// Count every matching entry
    #[arg(long)]
    count: bool,
    /// Maximum number of entries to return
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..))]
    limit: u32,
}

/// The endpoint to search.
struct Endpoint<'a> {
    destination: &'a str,
    version: VersionArg,
    name: &'a str,
}

pub async fn run(command: DestinationsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        DestinationsCommand::List {
            name,
            limit,
            output,
        } => list(endpoints, name, limit as usize, output).await,
        DestinationsCommand::Show { id, output } => show(endpoints, &id, output).await,
        DestinationsCommand::Create { file, output } => {
            create(endpoints, file.as_deref(), output).await
        }
        DestinationsCommand::Edit { id, file, output } => {
            edit(endpoints, &id, file.as_deref(), output).await
        }
        DestinationsCommand::Delete { id, yes } => delete(endpoints, &id, yes).await,
        DestinationsCommand::Publish {
            destination,
            version,
            output,
        } => versions::publish(endpoints, &destination, version, output).await,
        DestinationsCommand::Versions(command) => versions::run(command, endpoints).await,
        DestinationsCommand::Endpoints(command) => endpoints::run(command, endpoints).await,
        DestinationsCommand::Entries(DestinationEntriesCommand::Search {
            destination,
            version,
            endpoint,
            query,
            file,
            output,
        }) => {
            let endpoint = Endpoint {
                destination: &destination,
                version,
                name: &endpoint,
            };
            search_entries(endpoints, &endpoint, &query, file.as_deref(), output).await
        }
    }
}

async fn list(
    endpoints: &Endpoints,
    name: Option<String>,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let destinations = auth::client(endpoints)
        .await?
        .list_destinations(&DestinationFilter { name }, limit)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&destinations);
    }
    let mut table = table(&["Id", "Name", "Tags", "Updated (UTC)"]);
    table.add_rows(destinations.iter().map(|destination| {
        vec![
            destination.id.clone(),
            destination.name.clone(),
            destination.tags.join(", "),
            short_time(&destination.updated_at),
        ]
    }));
    println!("{table}");
    Ok(())
}

async fn show(endpoints: &Endpoints, id: &str, output: Option<Output>) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let destination = client.destination(id).await?;
    let versions = client.list_destination_versions(id, VERSION_LIMIT).await?;
    if let Some(Output::Json) = output {
        return print_json(&Details {
            destination: &destination,
            versions: &versions,
        });
    }
    println!("{}", destination_table(&destination));
    match versions.is_empty() {
        true => {
            eprintln!("No versions yet: `occtoo destinations versions create {id}` adds the first.")
        }
        false => println!("{}", versions::versions_table(&versions)),
    }
    Ok(())
}

async fn create(endpoints: &Endpoints, file: Option<&Path>, output: Option<Output>) -> Result<()> {
    let from_json: Option<NewDestination> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let destination = match from_json {
        Some(destination) => destination,
        None => prompt_destination()?,
    };
    let created = client.create_destination(&destination).await?;
    eprintln!(
        "Created destination {}. `occtoo destinations versions create {}` adds its first version.",
        created.id, created.id
    );
    print_destination(&created, output)
}

async fn edit(
    endpoints: &Endpoints,
    id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<DestinationChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.destination(id).await?;
    let changes = match from_json {
        Some(changes) => changes,
        None => prompt_changes(&current)?,
    };
    let saved = client
        .update_destination(id, current.etag, &changes)
        .await?;
    eprintln!("Saved destination {id}");
    print_destination(&saved, output)
}

async fn delete(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    if !confirmed(
        &format!("Delete destination `{id}`? This cannot be undone."),
        yes,
    )? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_destination(id).await?;
    eprintln!("Deleted destination {id}");
    Ok(())
}

fn prompt_destination() -> Result<NewDestination> {
    cliclack::intro("Create a destination")?;
    let id: String = cliclack::input("Id (3 to 50 letters and digits, part of the API address)")
        .placeholder("webshop")
        .interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let description: String = cliclack::input("Description (optional)")
        .required(false)
        .interact()?;
    Ok(NewDestination {
        id,
        name,
        description: Some(description).filter(|description| !description.is_empty()),
        tags: None,
    })
}

fn prompt_changes(current: &Destination) -> Result<DestinationChanges> {
    cliclack::intro(format!("Edit destination {}", current.id))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let description: String = cliclack::input("Description (empty clears it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    Ok(DestinationChanges {
        name: Some(name).filter(|name| *name != current.name),
        description: Some(description).filter(|description| {
            description != current.description.as_deref().unwrap_or_default()
        }),
        tags: None,
    })
}

fn print_destination(destination: &Destination, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(destination),
        _ => {
            println!("{}", destination_table(destination));
            Ok(())
        }
    }
}

fn destination_table(destination: &Destination) -> Table {
    details_table(
        ["Destination", &destination.id],
        &[
            ("Name", destination.name.clone()),
            (
                "Description",
                destination.description.clone().unwrap_or_default(),
            ),
            ("Tags", destination.tags.join(", ")),
            ("Created (UTC)", short_time(&destination.created_at)),
            ("Updated (UTC)", short_time(&destination.updated_at)),
        ],
    )
}

/// A table of labels and values, without the rows that have no value.
fn details_table(heading: [&str; 2], rows: &[(&str, String)]) -> Table {
    let mut table = table(&heading);
    table.add_rows(
        rows.iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![(*label).to_owned(), value.clone()]),
    );
    table
}

async fn search_entries(
    endpoints: &Endpoints,
    endpoint: &Endpoint<'_>,
    query: &QueryArgs,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    // With a file the request is sent as it is and one page comes back. With flags, pages
    // are read until there are `limit` entries.
    let (search, wanted) = match file {
        Some(path) => {
            let search: DestinationEntrySearch =
                json_input(Some(path))?.context("the file holds no search request")?;
            (search, None)
        }
        None => (search(query)?, Some(query.limit as usize)),
    };
    let client = auth::client(endpoints).await?;
    let version = version_number(&client, endpoint.destination, endpoint.version).await?;
    let read = |search: DestinationEntrySearch| {
        let client = &client;
        async move {
            client
                .search_destination_entries(endpoint.destination, version, endpoint.name, &search)
                .await
        }
    };
    let mut found = read(search.clone()).await?;
    while let (Some(after), Some(wanted)) = (found.after.clone(), wanted) {
        if found.items.len() >= wanted {
            break;
        }
        let page = read(DestinationEntrySearch {
            after: Some(after),
            limit: Some(page_size(wanted - found.items.len())),
            include_total_count: false,
            ..search.clone()
        })
        .await?;
        found.items.extend(page.items);
        found.after = page.after;
    }
    if let Some(Output::Json) = output {
        return print_json(&found);
    }
    println!("{}", entries_table(&found));
    eprintln!("{}", summary(&found, wanted.is_some()));
    Ok(())
}

fn page_size(left: usize) -> u32 {
    u32::try_from(left).map_or(PAGE, |left| left.min(PAGE))
}

/// The search request the flags stand for.
fn search(query: &QueryArgs) -> Result<DestinationEntrySearch> {
    let filter: Option<Value> = query
        .filter
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .context(
            "--where takes a search predicate as JSON, for example \
             '{\"text\": {\"property\": \"name\", \"eq\": \"Chair\"}}'",
        )?;
    Ok(DestinationEntrySearch {
        filter,
        language: query.language.clone(),
        sort: query
            .sort
            .iter()
            .map(|sort| sorted_by(sort))
            .collect::<Result<_>>()?,
        limit: Some(page_size(query.limit as usize)),
        after: None,
        include_total_count: query.count,
    })
}

/// One row per entry, with the start of what the endpoint publishes for it.
fn entries_table(found: &DestinationEntries) -> Table {
    let mut table = table(&["Id", "Content"]);
    table.add_rows(found.items.iter().map(|entry| {
        let content = entry.content.to_string();
        vec![
            entry.id.clone(),
            console::truncate_str(&content, CONTENT_WIDTH, "…").into_owned(),
        ]
    }));
    table
}

/// What was found, and how to get the rest.
fn summary(found: &DestinationEntries, by_flags: bool) -> String {
    let shown = match found.total_count {
        Some(total) => format!("{} of {total} entries", found.items.len()),
        None => format!("{} entries", found.items.len()),
    };
    let whole = "--output json has the whole content";
    match (&found.after, by_flags) {
        (None, _) => format!("{shown}; {whole}"),
        (Some(_), true) => format!("{shown}; {whole}. More match: raise --limit"),
        (Some(after), false) => format!("{shown}. For the next page: \"after\": \"{after}\""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_arg_is_a_number_from_one_or_latest() {
        assert_eq!("latest".parse(), Ok(VersionArg::Latest));
        assert_eq!("3".parse(), Ok(VersionArg::Number(3)));
        assert!("0".parse::<VersionArg>().is_err());
        assert!("newest".parse::<VersionArg>().is_err());
    }
}
