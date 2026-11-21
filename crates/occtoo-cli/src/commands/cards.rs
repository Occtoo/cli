use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    CardEntries, CardEntry, CardEntrySearch, CardEntrySort, EntryReadiness, Facet, ReadinessState,
    SortDirection,
};
use serde_json::{Value, json};

use super::auth;
use crate::Endpoints;
use crate::input::json_input;
use crate::output::{Output, print_json, short_time, table, value_text};

/// The most entries the API returns in one page.
const PAGE: u32 = 100;

#[derive(Subcommand)]
pub enum CardsCommand {
    /// Search the entries of a card
    #[command(subcommand)]
    Entries(CardEntriesCommand),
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
                "filter", "properties", "language", "sort", "lifecycle", "state", "facet", "count",
                "limit",
            ]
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
    /// Properties to show, separated by commas
    #[arg(long, value_delimiter = ',', value_name = "IDS")]
    properties: Vec<String>,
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
        CardsCommand::Entries(CardEntriesCommand::Search {
            card,
            query,
            file,
            output,
        }) => search_entries(endpoints, &card, &query, file.as_deref(), output).await,
    }
}

async fn search_entries(
    endpoints: &Endpoints,
    card_id: &str,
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
        None => (search(query)?, Some(query.limit as usize)),
    };
    let client = auth::client(endpoints).await?;
    let mut found = client.search_card_entries(card_id, &search).await?;
    while let (Some(after), Some(wanted)) = (found.after.clone(), wanted) {
        if found.items.len() >= wanted {
            break;
        }
        let next = CardEntrySearch {
            after: Some(after),
            limit: Some(page_size(wanted - found.items.len())),
            include_total_count: false,
            facets: Vec::new(),
            ..search.clone()
        };
        let page = client.search_card_entries(card_id, &next).await?;
        found.items.extend(page.items);
        found.after = page.after;
    }
    if let Some(Output::Json) = output {
        return print_json(&found);
    }
    if search.include_entries != Some(false) {
        println!(
            "{}",
            entries_table(&found.items, &search.properties, &search.lifecycle_ids)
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

/// The search request the flags stand for.
fn search(query: &QueryArgs) -> Result<CardEntrySearch> {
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
    let filter = match (given, in_state) {
        (Some(given), Some(in_state)) => Some(json!({ "and": [given, in_state] })),
        (given, in_state) => given.or(in_state),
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
        facets: query
            .facet
            .iter()
            .map(|property| json!({ "property": property }))
            .collect(),
    })
}

/// `price` and `price:asc` order smallest first, `price:desc` largest first.
fn sorted_by(sort: &str) -> Result<CardEntrySort> {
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
fn entries_table(entries: &[CardEntry], properties: &[String], lifecycles: &[String]) -> Table {
    let readiness_titles = lifecycles.iter().map(|id| match lifecycles.len() {
        1 => "Readiness".to_owned(),
        _ => format!("Readiness {}", id.get(..8).unwrap_or(id)),
    });
    let titles: Vec<String> = ["Id".to_owned(), "Updated".to_owned()]
        .into_iter()
        .chain(properties.iter().cloned())
        .chain(readiness_titles)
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
            language: None,
            sort: Vec::new(),
            lifecycle: Vec::new(),
            state: None,
            facet: Vec::new(),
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

        let search = serde_json::to_value(search(&query).unwrap()).unwrap();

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
    fn search_state_with_two_lifecycles_is_rejected() {
        let query = QueryArgs {
            lifecycle: vec!["l1".to_owned(), "l2".to_owned()],
            state: Some(StateArg::Complete),
            ..query()
        };
        assert!(search(&query).is_err());
    }

    #[test]
    fn search_where_that_is_not_json_names_the_flag() {
        let query = QueryArgs {
            filter: Some("price gt 100".to_owned()),
            ..query()
        };
        let error = format!("{:#}", search(&query).unwrap_err());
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
