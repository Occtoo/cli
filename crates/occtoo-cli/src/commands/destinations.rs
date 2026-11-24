use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use comfy_table::Table;
use occtoo::{DestinationEntries, DestinationEntrySearch};
use serde_json::Value;

use super::auth;
use super::cards::sorted_by;
use crate::Endpoints;
use crate::input::json_input;
use crate::output::{Output, print_json, table};

/// The most entries the API returns in one page.
const PAGE: u32 = 500;
const CONTENT_WIDTH: usize = 100;

#[derive(Subcommand)]
pub enum DestinationsCommand {
    /// Search the entries a destination publishes
    #[command(subcommand)]
    Entries(DestinationEntriesCommand),
}

#[derive(Subcommand)]
pub enum DestinationEntriesCommand {
    /// Find the entries one endpoint of a destination publishes, each as the endpoint shows it
    #[command(
        after_help = "A destination has versions, and a version has endpoints: name all three. The API \
        has no call that lists them; Occtoo Studio shows them.\n\n\
        --where takes a search predicate as JSON over the properties of the endpoint, as in \
        `occtoo cards entries search`:\n  \
        {\"text\": {\"property\": \"name\", \"eq\": \"Chair\"}}\n\n\
        --file takes the whole request as the API takes it, for paging by cursor, and reads one \
        page:\n  \
        {\"where\": {...}, \"language\": \"en\", \"sort\": [{\"property\": \"name\", \"direction\": \"Ascending\"}],\n   \
        \"limit\": 500, \"after\": \"...\", \"includeTotalCount\": true}\n\n\
        Examples:\n  \
        occtoo destinations entries search webshop 1 products --limit 5\n  \
        occtoo destinations entries search webshop 1 products --sort name --count\n  \
        occtoo destinations entries search webshop 1 products --output json | jq '.items[].content'"
    )]
    Search {
        /// Destination id
        destination: String,
        /// Version of the destination
        version: u32,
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
    version: u32,
    name: &'a str,
}

pub async fn run(command: DestinationsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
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
    let read = |search: DestinationEntrySearch| {
        let client = &client;
        async move {
            client
                .search_destination_entries(
                    endpoint.destination,
                    endpoint.version,
                    endpoint.name,
                    &search,
                )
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
