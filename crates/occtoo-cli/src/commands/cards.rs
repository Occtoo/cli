use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    CardEntries, CardEntry, CardEntrySearch, CardEntrySort, CardFilter, CardStatus, Client,
    EntryReadiness, Facet, ReadinessState, SortDirection,
};
use serde_json::{Value, json};

use super::auth;
use crate::Endpoints;
use crate::input::json_input;
use crate::output::{Output, print_json, short_time, table, value_text};

pub(super) mod definitions;
mod export;

/// The most entries the API returns in one page.
const PAGE: u32 = 100;

const CARD_HELP: &str = "A card definition says which properties of which sources make up the \
    entries of a card. Property changes are saved first and put to use later: `create` and `edit` \
    save them as pending, `occtoo cards activate` rebuilds the entries with them.\n\n\
    JSON input of `create` (description, tags, displayOptions and properties are optional):\n  \
    {\"id\": \"product\", \"name\": \"Product\", \"displayOptions\": {\"name\": \"title\"},\n   \
    \"properties\": [\n     \
    {\"id\": \"title\", \"sourceId\": \"products\", \"sourcePropertyId\": \"title\", \"type\": \"Text\", \"name\": {\"en\": \"Title\"}},\n     \
    {\"id\": \"tags\", \"sourceId\": \"products\", \"sourcePropertyId\": \"tags\", \"type\": \"List\", \"delimiter\": \",\"}]}\n\n\
    JSON input of `edit`, every field optional; a field left out stays as it is:\n  \
    {\"name\": \"Product\", \"description\": \"...\", \"tags\": [\"commerce\"],\n   \
    \"pendingChanges\": {\"set\": [{\"id\": \"color\", \"sourceId\": \"products\", \"sourcePropertyId\": \"color\", \"type\": \"Text\"}],\n                      \
    \"remove\": [\"legacyCode\"]}}\n\
    pendingChanges replaces everything that is pending, so send the whole set: `set` adds a \
    property or changes one in use, `remove` drops properties in use. To start from what is \
    pending:\n  \
    occtoo cards show <ID> --output json | jq '{pendingChanges}' > changes.json\n\n\
    A property id is a lowercase letter followed by letters and digits. Its type is that of the \
    source property and cannot change once the property is in use.";

#[derive(Subcommand)]
pub enum CardsCommand {
    /// List card definitions
    List {
        /// Only card definitions whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Only card definitions with this status
        #[arg(long, value_enum)]
        status: Option<StatusArg>,
        /// Maximum number of card definitions to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a card definition: its properties in use and the changes that are pending
    Show {
        /// Card definition id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a card definition as a draft: answer prompts in a terminal to build it from a
    /// source, or give JSON through --file or stdin
    #[command(after_help = CARD_HELP)]
    Create {
        /// Read the card definition from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change a card definition: prompts for name and description in a terminal, or JSON
    /// through --file or stdin
    ///
    /// Property changes are saved as pending. Nothing changes for entries until
    /// `occtoo cards activate`.
    #[command(after_help = CARD_HELP)]
    Edit {
        /// Card definition id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Put the pending property changes to use and wait until the entries are rebuilt
    ///
    /// Ctrl-C stops the waiting, not the rebuilding: `show` tells whether the card definition
    /// is still Updating or Active.
    Activate {
        /// Card definition id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Throw away the pending property changes and keep the properties in use
    Discard {
        /// Card definition id
        id: String,
        /// Discard without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Delete a card definition for good
    ///
    /// Refused while destination endpoints, relations or segments use the card.
    Delete {
        /// Card definition id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Export entries of a card to a CSV or Excel file and download it
    ///
    /// The file is written in the background; the command shows the progress, waits and saves
    /// the file. Ctrl-C stops the waiting, not the export: --id picks it up again.
    #[command(
        after_help = "The format follows the name given to --out (.csv or .xlsx), or --format; CSV \
        when neither says. Without --out the file is saved in the current folder under the name \
        the API gives it.\n\n\
        --where takes a search predicate as JSON, of the kind a segment takes; see \
        `occtoo segments create --help`. At most 500,000 entries can be exported at once.\n\n\
        Examples:\n  \
        occtoo cards export products\n  \
        occtoo cards export products --out products.xlsx --languages en,sv\n  \
        occtoo cards export products --properties title,price --where '{\"boolean\": {\"property\": \"active\", \"eq\": true}}'\n  \
        occtoo cards export products --id <EXPORT> --out products.csv"
    )]
    Export {
        /// Card definition id
        card: String,
        /// Where to save the file: a file name, or a folder
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// Format of the file
        #[arg(long, value_enum)]
        format: Option<FormatArg>,
        /// Only entries that match this search predicate
        #[arg(long = "where", value_name = "JSON")]
        filter: Option<String>,
        /// Properties to export, separated by commas. Left out: every property that is not hidden
        #[arg(long, value_delimiter = ',', value_name = "IDS")]
        properties: Vec<String>,
        /// Languages to export, separated by commas. Left out: the default language
        #[arg(long, value_delimiter = ',', value_name = "CODES")]
        languages: Vec<String>,
        /// The language --where compares localized values in
        #[arg(long)]
        language: Option<String>,
        /// Add the time each entry last changed
        #[arg(long)]
        timestamps: bool,
        /// What joins the items of a list value. Left out: the delimiter of each property
        #[arg(long)]
        delimiter: Option<String>,
        /// Wait for and download an export that was started before, instead of starting one
        #[arg(
            long,
            value_name = "EXPORT",
            conflicts_with_all = [
                "format", "filter", "properties", "languages", "language", "timestamps",
                "delimiter",
            ]
        )]
        id: Option<String>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Search the entries of a card
    #[command(subcommand)]
    Entries(CardEntriesCommand),
}

#[derive(Clone, Copy, ValueEnum)]
pub enum FormatArg {
    Csv,
    Excel,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StatusArg {
    Draft,
    Active,
    Updating,
    Archived,
}

#[derive(Subcommand)]
pub enum CardEntriesCommand {
    /// Find entries of a card, with their values and how far they have come in a lifecycle
    #[command(
        after_help = "Without --properties an entry comes without values: name the ones to show.\n\n\
        --where takes a search predicate as JSON. A predicate names the type of the property it \
        compares:\n  \
        {\"text\": {\"property\": \"name\", \"contains\": \"chair\", \"ignoreCase\": true}}\n  \
        {\"decimal\": {\"property\": \"price\", \"gt\": 100}}\n  \
        {\"hasValue\": {\"property\": \"image\"}}\n  \
        {\"and\": [{\"boolean\": {\"property\": \"active\", \"eq\": true}}, {\"not\": {\"list\": {\"property\": \"tags\", \"contains\": \"old\"}}}]}\n\
        Kinds: text, integer, decimal, timestamp, boolean, list, hasValue, segment, relation, \
        lifecycle; combined with and, or, not. Comparisons: eq, neq, in, contains, pattern, regex, \
        lt, lte, gt, gte, depending on the kind.\n\n\
        --file takes the whole request as the API takes it, for what the flags do not cover \
        (paging by cursor, facet options), and reads one page:\n  \
        {\"where\": {...}, \"properties\": [\"name\"], \"sort\": [{\"property\": \"price\", \"direction\": \"Descending\"}],\n   \
        \"lifecycleIds\": [\"...\"], \"limit\": 100, \"after\": \"...\", \"includeTotalCount\": true,\n   \
        \"facets\": [{\"property\": \"brand\", \"first\": 20}]}\n\n\
        Examples:\n  \
        occtoo cards entries search products --properties name,price --sort price:desc\n  \
        occtoo cards entries search products --lifecycle <ID> --state incomplete --count\n  \
        occtoo cards entries search products --segment summer --properties name\n  \
        occtoo cards entries search products --facet brand --limit 1\n  \
        occtoo cards entries search products --where '{\"hasValue\": {\"property\": \"image\"}}' --output json"
    )]
    Search {
        /// Card definition id
        card: String,
        #[command(flatten)]
        query: QueryArgs,
        /// Read the whole search request from this JSON file instead of the flags
        #[arg(
            long,
            short,
            conflicts_with_all = [
                "filter", "properties", "segment", "language", "sort", "lifecycle", "state",
                "facet", "show_segments", "count", "limit",
            ]
        )]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Find the entries that a relation links to one entry
    #[command(
        after_help = "The entries come from the card on the other side of the relation, and \
        --properties, --where and --sort name properties of that card. `--sort @position` \
        follows the order of the relation itself. `occtoo relations list --source-card <CARD>` \
        lists the relations of a card.\n\n\
        --file takes the whole request as the API takes it and reads one page; see \
        `occtoo cards entries search --help`. Lifecycles and facets cannot be asked for here.\n\n\
        Examples:\n  \
        occtoo cards entries related products sku-1 productVariants --properties sku,size\n  \
        occtoo cards entries related products sku-1 productVariants --sort @position --count"
    )]
    Related {
        /// Card definition id
        card: String,
        /// Entry id
        entry: String,
        /// Relation definition id
        relation: String,
        #[command(flatten)]
        query: RelatedArgs,
        /// Read the whole search request from this JSON file instead of the flags
        #[arg(
            long,
            short,
            conflicts_with_all = [
                "filter", "properties", "language", "sort", "show_segments", "count", "limit",
            ]
        )]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

#[derive(Args)]
pub struct RelatedArgs {
    /// Only related entries that match this search predicate
    #[arg(long = "where", value_name = "JSON")]
    filter: Option<String>,
    /// Properties to show, separated by commas
    #[arg(long, value_delimiter = ',', value_name = "IDS")]
    properties: Vec<String>,
    /// The language the search works in, for localized values
    #[arg(long)]
    language: Option<String>,
    /// Order by this property; add `:desc` for largest first. Repeat for several
    #[arg(long, value_name = "PROPERTY[:asc|desc]")]
    sort: Vec<String>,
    /// Show the segments each entry is in
    #[arg(long)]
    show_segments: bool,
    /// Count every related entry
    #[arg(long)]
    count: bool,
    /// Maximum number of entries to return
    #[arg(long, default_value_t = 25, value_parser = clap::value_parser!(u32).range(1..))]
    limit: u32,
}

#[derive(Args)]
pub struct QueryArgs {
    /// Only entries that match this search predicate
    #[arg(long = "where", value_name = "JSON")]
    filter: Option<String>,
    /// Properties to show, separated by commas
    #[arg(long, value_delimiter = ',', value_name = "IDS")]
    properties: Vec<String>,
    /// Only entries in this segment of the card
    #[arg(long, value_name = "ID")]
    segment: Option<String>,
    /// The language the search works in, for localized values
    #[arg(long)]
    language: Option<String>,
    /// Order by this property; add `:desc` for largest first. Repeat for several
    #[arg(long, value_name = "PROPERTY[:asc|desc]")]
    sort: Vec<String>,
    /// Show how far each entry has come in this lifecycle. Repeat for several
    #[arg(long, value_name = "ID")]
    lifecycle: Vec<String>,
    /// Only entries in this state of the lifecycle
    #[arg(long, value_enum, requires = "lifecycle")]
    state: Option<StateArg>,
    /// Count the values of this property among the matching entries. Repeat for several
    #[arg(long, value_name = "PROPERTY")]
    facet: Vec<String>,
    /// Show the segments each entry is in
    #[arg(long)]
    show_segments: bool,
    /// Count every matching entry
    #[arg(long)]
    count: bool,
    /// Maximum number of entries to return
    #[arg(long, default_value_t = 25, value_parser = clap::value_parser!(u32).range(1..))]
    limit: u32,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StateArg {
    Complete,
    Incomplete,
    NotApplicable,
}

pub async fn run(command: CardsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        CardsCommand::List {
            name,
            status,
            limit,
            output,
        } => {
            let filter = CardFilter {
                name,
                status: status.map(|status| match status {
                    StatusArg::Draft => CardStatus::Draft,
                    StatusArg::Active => CardStatus::Active,
                    StatusArg::Updating => CardStatus::Updating,
                    StatusArg::Archived => CardStatus::Archived,
                }),
            };
            definitions::list(endpoints, &filter, limit as usize, output).await
        }
        CardsCommand::Show { id, output } => definitions::show(endpoints, &id, output).await,
        CardsCommand::Create { file, output } => {
            definitions::create(endpoints, file.as_deref(), output).await
        }
        CardsCommand::Edit { id, file, output } => {
            definitions::edit(endpoints, &id, file.as_deref(), output).await
        }
        CardsCommand::Activate { id, output } => {
            definitions::activate(endpoints, &id, output).await
        }
        CardsCommand::Discard { id, yes } => definitions::discard(endpoints, &id, yes).await,
        CardsCommand::Delete { id, yes } => definitions::delete(endpoints, &id, yes).await,
        CardsCommand::Entries(CardEntriesCommand::Search {
            card,
            query,
            file,
            output,
        }) => search_entries(endpoints, &card, None, &query, file.as_deref(), output).await,
        CardsCommand::Entries(CardEntriesCommand::Related {
            card,
            entry,
            relation,
            query,
            file,
            output,
        }) => {
            let query = QueryArgs {
                filter: query.filter,
                properties: query.properties,
                segment: None,
                language: query.language,
                sort: query.sort,
                lifecycle: Vec::new(),
                state: None,
                facet: Vec::new(),
                show_segments: query.show_segments,
                count: query.count,
                limit: query.limit,
            };
            let related = Some((entry.as_str(), relation.as_str()));
            search_entries(endpoints, &card, related, &query, file.as_deref(), output).await
        }
        CardsCommand::Export {
            card,
            out,
            format,
            filter,
            properties,
            languages,
            language,
            timestamps,
            delimiter,
            id,
            output,
        } => {
            let request = export::Request {
                out: out.as_deref(),
                format,
                filter: filter.as_deref(),
                properties,
                languages,
                language,
                timestamps,
                delimiter,
                id: id.as_deref(),
            };
            export::run(endpoints, &card, request, output).await
        }
    }
}

/// Reads one page of the entries of a card, or of the entries a relation links to one entry
/// of it, named as `(entry, relation)`.
async fn page(
    client: &Client,
    card_id: &str,
    related: Option<(&str, &str)>,
    search: &CardEntrySearch,
) -> Result<CardEntries, occtoo::Error> {
    match related {
        Some((entry, relation)) => {
            client
                .search_related_entries(card_id, entry, relation, search)
                .await
        }
        None => client.search_card_entries(card_id, search).await,
    }
}

async fn search_entries(
    endpoints: &Endpoints,
    card_id: &str,
    related: Option<(&str, &str)>,
    query: &QueryArgs,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    // With a file the request is sent as it is and one page comes back. With flags, pages
    // are read until there are `limit` entries.
    let (search, wanted) = match file {
        Some(path) => {
            let search: CardEntrySearch =
                json_input(Some(path))?.context("the file holds no search request")?;
            (search, None)
        }
        None => (search(query, None)?, Some(query.limit as usize)),
    };
    let client = auth::client(endpoints).await?;
    // A segment is named in a predicate by its group as well, which only the segment tells.
    let search = match (&query.segment, file) {
        (Some(segment), None) => {
            let group = client
                .segment(card_id, segment)
                .await?
                .segment_definition_id;
            self::search(query, Some(&group))?
        }
        _ => search,
    };
    let mut found = page(&client, card_id, related, &search).await?;
    while let (Some(after), Some(wanted)) = (found.after.clone(), wanted) {
        if found.items.len() >= wanted {
            break;
        }
        let request = CardEntrySearch {
            after: Some(after),
            limit: Some(page_size(wanted - found.items.len())),
            include_total_count: false,
            facets: Vec::new(),
            ..search.clone()
        };
        let next = page(&client, card_id, related, &request).await?;
        found.items.extend(next.items);
        found.after = next.after;
    }
    if let Some(Output::Json) = output {
        return print_json(&found);
    }
    if search.include_entries != Some(false) {
        println!(
            "{}",
            entries_table(
                &found.items,
                &search.properties,
                &search.lifecycle_ids,
                search.include_segments
            )
        );
    }
    for facet in &found.facets {
        println!("{}", facet_table(facet));
    }
    eprintln!("{}", summary(&found, wanted.is_some()));
    Ok(())
}

fn page_size(left: usize) -> u32 {
    u32::try_from(left).map_or(PAGE, |left| left.min(PAGE))
}

/// The search request the flags stand for. `segment_group` is the group the segment of
/// `--segment` is in; without it the segment is left out of the request.
fn search(query: &QueryArgs, segment_group: Option<&str>) -> Result<CardEntrySearch> {
    let given: Option<Value> = query
        .filter
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .context(
            "--where takes a search predicate as JSON, for example \
             '{\"hasValue\": {\"property\": \"image\"}}'",
        )?;
    let in_state = match (query.state, query.lifecycle.as_slice()) {
        (None, _) => None,
        (Some(state), [lifecycle]) => {
            let state = match state {
                StateArg::Complete => "Complete",
                StateArg::Incomplete => "Incomplete",
                StateArg::NotApplicable => "NotApplicable",
            };
            Some(json!({ "lifecycle": { "id": lifecycle, "state": state } }))
        }
        (Some(_), _) => bail!("--state tells the state in one lifecycle: pass --lifecycle once"),
    };
    let in_segment = query
        .segment
        .as_ref()
        .zip(segment_group)
        .map(|(id, group)| json!({ "segment": { "definitionId": group, "id": id } }));
    let predicates: Vec<Value> = [given, in_state, in_segment]
        .into_iter()
        .flatten()
        .collect();
    let filter = match predicates.len() {
        0 | 1 => predicates.into_iter().next(),
        _ => Some(json!({ "and": predicates })),
    };
    Ok(CardEntrySearch {
        filter,
        language: query.language.clone(),
        sort: query
            .sort
            .iter()
            .map(|sort| sorted_by(sort))
            .collect::<Result<_>>()?,
        properties: query.properties.clone(),
        lifecycle_ids: query.lifecycle.clone(),
        limit: Some(page_size(query.limit as usize)),
        after: None,
        include_entries: None,
        include_total_count: query.count,
        include_segments: query.show_segments,
        facets: query
            .facet
            .iter()
            .map(|property| json!({ "property": property }))
            .collect(),
    })
}

/// `price` and `price:asc` order smallest first, `price:desc` largest first.
pub(super) fn sorted_by(sort: &str) -> Result<CardEntrySort> {
    let (property, direction) = match sort.rsplit_once(':') {
        None => (sort, SortDirection::Ascending),
        Some((property, "asc")) => (property, SortDirection::Ascending),
        Some((property, "desc")) => (property, SortDirection::Descending),
        Some(_) => {
            bail!("--sort takes <PROPERTY>, <PROPERTY>:asc or <PROPERTY>:desc, not `{sort}`")
        }
    };
    Ok(CardEntrySort {
        property: property.to_owned(),
        direction,
        mode: None,
    })
}

/// One row per entry, with a column for every property and lifecycle that was asked for.
fn entries_table(
    entries: &[CardEntry],
    properties: &[String],
    lifecycles: &[String],
    segments: bool,
) -> Table {
    let readiness_titles = lifecycles.iter().map(|id| match lifecycles.len() {
        1 => "Readiness".to_owned(),
        _ => format!("Readiness {}", id.get(..8).unwrap_or(id)),
    });
    let titles: Vec<String> = ["Id".to_owned(), "Updated".to_owned()]
        .into_iter()
        .chain(properties.iter().cloned())
        .chain(readiness_titles)
        .chain(segments.then(|| "Segments".to_owned()))
        .collect();
    let mut table = table(&titles.iter().map(String::as_str).collect::<Vec<_>>());
    table.add_rows(entries.iter().map(|entry| {
        let values = properties.iter().map(|property| {
            entry
                .properties
                .iter()
                .filter(|value| value.id.eq_ignore_ascii_case(property))
                .map(|value| match &value.language {
                    Some(language) => format!("{language}: {}", value_text(&value.value)),
                    None => value_text(&value.value),
                })
                .collect::<Vec<_>>()
                .join("\n")
        });
        let readiness = lifecycles.iter().map(|id| {
            entry
                .lifecycles
                .iter()
                .find(|readiness| readiness.lifecycle_id.eq_ignore_ascii_case(id))
                .map(readiness_text)
                .unwrap_or_default()
        });
        [entry.id.clone(), short_time(&entry.updated_at)]
            .into_iter()
            .chain(values)
            .chain(readiness)
            .chain(segments.then(|| {
                entry
                    .segments
                    .iter()
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            }))
            .collect::<Vec<String>>()
    }));
    table
}

/// How far an entry has come, in a few words: `Incomplete (1/3 steps)`.
fn readiness_text(readiness: &EntryReadiness) -> String {
    let Some(assessment) = &readiness.assessment else {
        return "not assessed".to_owned();
    };
    let complete = assessment.steps.iter().filter(|step| step.complete).count();
    match assessment.state {
        ReadinessState::Incomplete => {
            format!("Incomplete ({complete}/{} steps)", assessment.steps.len())
        }
        state => format!("{state:?}"),
    }
}

fn facet_table(facet: &Facet) -> Table {
    let mut table = table(&[facet.property.as_str(), "Entries"]);
    table.add_rows(
        facet
            .items
            .iter()
            .map(|item| vec![value_text(&item.value), item.count.to_string()]),
    );
    table
}

/// What was found, and how to get the rest.
fn summary(found: &CardEntries, by_flags: bool) -> String {
    let shown = match found.total_count {
        Some(total) => format!("{} of {total} entries", found.items.len()),
        None => format!("{} entries", found.items.len()),
    };
    match (&found.after, by_flags) {
        (None, _) => shown,
        (Some(_), true) => format!("{shown}. More match: raise --limit"),
        (Some(after), false) => format!("{shown}. For the next page: \"after\": \"{after}\""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query() -> QueryArgs {
        QueryArgs {
            filter: None,
            properties: Vec::new(),
            segment: None,
            language: None,
            sort: Vec::new(),
            lifecycle: Vec::new(),
            state: None,
            facet: Vec::new(),
            show_segments: false,
            count: false,
            limit: 25,
        }
    }

    #[test]
    fn search_state_is_added_to_the_given_predicate() {
        let query = QueryArgs {
            filter: Some(r#"{"hasValue": {"property": "image"}}"#.to_owned()),
            lifecycle: vec!["l1".to_owned()],
            state: Some(StateArg::Incomplete),
            sort: vec!["price:desc".to_owned()],
            ..query()
        };

        let search = serde_json::to_value(search(&query, None).unwrap()).unwrap();

        assert_eq!(
            search,
            json!({
                "where": { "and": [
                    { "hasValue": { "property": "image" } },
                    { "lifecycle": { "id": "l1", "state": "Incomplete" } }
                ]},
                "sort": [{ "property": "price", "direction": "Descending" }],
                "lifecycleIds": ["l1"],
                "limit": 25
            })
        );
    }

    #[test]
    fn search_segment_is_named_with_its_group() {
        let query = QueryArgs {
            segment: Some("summer".to_owned()),
            ..query()
        };

        let search = serde_json::to_value(search(&query, Some("products")).unwrap()).unwrap();

        assert_eq!(
            search["where"],
            json!({ "segment": { "definitionId": "products", "id": "summer" } })
        );
    }

    #[test]
    fn search_state_with_two_lifecycles_is_rejected() {
        let query = QueryArgs {
            lifecycle: vec!["l1".to_owned(), "l2".to_owned()],
            state: Some(StateArg::Complete),
            ..query()
        };
        assert!(search(&query, None).is_err());
    }

    #[test]
    fn search_where_that_is_not_json_names_the_flag() {
        let query = QueryArgs {
            filter: Some("price gt 100".to_owned()),
            ..query()
        };
        let error = format!("{:#}", search(&query, None).unwrap_err());
        assert!(error.contains("--where"), "{error}");
    }

    #[test]
    fn sorted_by_unknown_direction_is_rejected() {
        assert!(sorted_by("price:down").is_err());
        assert_eq!(
            sorted_by("price").unwrap().direction,
            SortDirection::Ascending
        );
    }

    #[test]
    fn readiness_text_incomplete_counts_the_steps_done() {
        let readiness: EntryReadiness = serde_json::from_value(json!({
            "lifecycleId": "l1",
            "activeRevision": 2,
            "assessment": {
                "revision": 2,
                "evaluatedAt": "2026-11-20T13:58:35Z",
                "state": "Incomplete",
                "firstIncompleteStepId": "s2",
                "steps": [
                    { "stepId": "s1", "requirementsSatisfied": true, "complete": true,
                      "locked": false, "completionReason": "RequirementsSatisfied" },
                    { "stepId": "s2", "requirementsSatisfied": false, "complete": false,
                      "locked": false, "completionReason": null }
                ]
            }
        }))
        .unwrap();
        assert_eq!(readiness_text(&readiness), "Incomplete (1/2 steps)");
    }
}
