use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{NewSegment, Segment, SegmentChanges, SegmentFilter, SegmentStatus, SegmentType};
use serde_json::Value;

use super::auth;
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const SEGMENT_HELP: &str = "JSON input of `create` (type, description, image, tags, startTime and \
    endTime are optional):\n  \
    {\"id\": \"summer\", \"name\": \"Summer\", \"language\": \"en\",\n   \
    \"where\": {\"and\": [{\"text\": {\"property\": \"brand\", \"in\": [\"acme\", \"globex\"]}},\n                     \
    {\"not\": {\"list\": {\"property\": \"tags\", \"contains\": \"outlet\"}}}]}}\n\n\
    JSON input of `edit`, every field optional; a field left out stays as it is:\n  \
    {\"name\": \"Summer sale\", \"where\": {\"boolean\": {\"property\": \"onSale\", \"eq\": true}}}\n\n\
    `where` is a search predicate, as in `occtoo cards entries search --where`, but a segment \
    takes only a part of it:\n  \
    text: eq, in, pattern        list: contains, pattern        boolean: eq, in\n  \
    integer, decimal, timestamp: eq, in, gte, lte               hasValue; relation by id\n  \
    and at the top, or anywhere, not on a single condition\n\
    The API names what it does not take. Patterns are case-sensitive.\n\n\
    Type is Query (the default: the segment follows the entries that match) or Fixed, which \
    holds the entries listed by id:\n  \
    {\"id\": \"picks\", \"name\": \"Picks\", \"language\": \"en\", \"type\": \"Fixed\",\n   \
    \"where\": {\"text\": {\"property\": \"id\", \"in\": [\"sku-1\", \"sku-2\"]}}}\n\n\
    To see the entries of a segment: occtoo cards entries search <CARD> --segment <ID>";

#[derive(Subcommand)]
pub enum SegmentsCommand {
    /// List the segments of a card
    List {
        /// Card definition id
        card: String,
        /// Only segments whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Only segments of this type
        #[arg(long = "type", value_enum)]
        kind: Option<TypeArg>,
        /// Only segments with this status
        #[arg(long, value_enum)]
        status: Option<StatusArg>,
        /// Maximum number of segments to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a segment and the entries it selects
    Show {
        /// Card definition id
        card: String,
        /// Segment id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a segment in a card: answer prompts in a terminal, or give JSON through --file
    /// or stdin
    ///
    /// The entries are tagged in the background: the segment is Initializing until that is done.
    #[command(after_help = SEGMENT_HELP)]
    Create {
        /// Card definition id
        card: String,
        /// Read the segment from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change a segment: prompts in a terminal, or JSON through --file or stdin
    #[command(after_help = SEGMENT_HELP)]
    Edit {
        /// Card definition id
        card: String,
        /// Segment id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a segment
    Delete {
        /// Card definition id
        card: String,
        /// Segment id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TypeArg {
    Query,
    Fixed,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StatusArg {
    Initializing,
    Active,
    Scheduled,
    Archived,
}

pub async fn run(command: SegmentsCommand, endpoints: &Endpoints) -> Result<()> {
    let client = auth::client(endpoints).await?;
    match command {
        SegmentsCommand::List {
            card,
            name,
            kind,
            status,
            limit,
            output,
        } => {
            let filter = SegmentFilter {
                name,
                kind: kind.map(|kind| match kind {
                    TypeArg::Query => SegmentType::Query,
                    TypeArg::Fixed => SegmentType::Fixed,
                }),
                status: status.map(|status| match status {
                    StatusArg::Initializing => SegmentStatus::Initializing,
                    StatusArg::Active => SegmentStatus::Active,
                    StatusArg::Scheduled => SegmentStatus::Scheduled,
                    StatusArg::Archived => SegmentStatus::Archived,
                }),
            };
            let segments = client.list_segments(&card, &filter, limit as usize).await?;
            match output {
                Some(Output::Json) => print_json(&segments),
                _ => {
                    println!("{}", segments_table(&segments));
                    Ok(())
                }
            }
        }
        SegmentsCommand::Show { card, id, output } => {
            print_segment(&client.segment(&card, &id).await?, output)
        }
        SegmentsCommand::Create { card, file, output } => {
            let segment = match json_input::<NewSegment>(file.as_deref())? {
                Some(segment) => segment,
                None => prompt_segment(&card)?,
            };
            let created = client.create_segment(&card, &segment).await?;
            eprintln!(
                "Created segment {}. Its entries are tagged in the background.",
                created.id
            );
            print_segment(&created, output)
        }
        SegmentsCommand::Edit {
            card,
            id,
            file,
            output,
        } => {
            let changes = match json_input::<SegmentChanges>(file.as_deref())? {
                Some(changes) => changes,
                None => prompt_changes(&client.segment(&card, &id).await?)?,
            };
            let saved = client.update_segment(&card, &id, &changes).await?;
            eprintln!("Saved segment {id}");
            print_segment(&saved, output)
        }
        SegmentsCommand::Delete { card, id, yes } => {
            if !confirmed(&format!("Delete segment `{id}` of card `{card}`?"), yes)? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client.delete_segment(&card, &id).await?;
            eprintln!("Deleted segment {id}");
            Ok(())
        }
    }
}

fn prompt_segment(card: &str) -> Result<NewSegment> {
    cliclack::intro(format!("Create a segment in {card}"))?;
    let id: String = cliclack::input("Id (a lowercase letter, then letters and digits)")
        .placeholder("summer")
        .interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let language: String = cliclack::input("Language of the filter")
        .default_input("en")
        .interact()?;
    Ok(NewSegment {
        id,
        name,
        language,
        filter: prompt_filter(None)?,
        kind: None,
        description: None,
        image: None,
        tags: None,
        start_time: None,
        end_time: None,
    })
}

/// Asks for the search predicate of a segment, as JSON on one line.
fn prompt_filter(current: Option<&Value>) -> Result<Value> {
    let shown = current.map(Value::to_string).unwrap_or_default();
    let text: String = cliclack::input("Entries to select, as a search predicate in JSON")
        .placeholder(r#"{"text": {"property": "brand", "in": ["acme"]}}"#)
        .default_input(&shown)
        .validate(|text: &String| filter(text).map(|_| ()).map_err(|error| error.to_string()))
        .interact()?;
    filter(&text)
}

fn filter(text: &str) -> Result<Value> {
    match serde_json::from_str(text).context("this is not JSON")? {
        Value::Object(predicate) => Ok(Value::Object(predicate)),
        _ => bail!("a search predicate is a JSON object"),
    }
}

fn prompt_changes(current: &Segment) -> Result<SegmentChanges> {
    cliclack::intro(format!("Edit segment {}", current.id))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let description: String = cliclack::input("Description (empty clears it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    let filter = prompt_filter(current.filter.as_ref())?;
    Ok(SegmentChanges {
        name: Some(name).filter(|name| *name != current.name),
        description: Some(description).filter(|description| {
            description != current.description.as_deref().unwrap_or_default()
        }),
        filter: Some(filter).filter(|filter| Some(filter) != current.filter.as_ref()),
        ..SegmentChanges::default()
    })
}

fn print_segment(segment: &Segment, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(segment),
        _ => {
            println!("{}", segment_table(segment)?);
            Ok(())
        }
    }
}

fn segments_table(segments: &[Segment]) -> Table {
    let mut table = table(&["Id", "Name", "Type", "Status", "Language", "Updated (UTC)"]);
    table.add_rows(segments.iter().map(|segment| {
        vec![
            segment.id.clone(),
            segment.name.clone(),
            format!("{:?}", segment.kind),
            format!("{:?}", segment.status),
            segment.language.clone(),
            short_time(&segment.updated_at),
        ]
    }));
    table
}

fn segment_table(segment: &Segment) -> Result<Table> {
    let filter = segment
        .filter
        .as_ref()
        .map(serde_json::to_string_pretty)
        .transpose()
        .context("could not show the filter")?
        .unwrap_or_default();
    let time = |time: &Option<String>| time.as_deref().map(short_time).unwrap_or_default();
    let rows = [
        ("Name", segment.name.clone()),
        (
            "Description",
            segment.description.clone().unwrap_or_default(),
        ),
        ("Card", segment.card_id.clone()),
        ("Type", format!("{:?}", segment.kind)),
        ("Status", format!("{:?}", segment.status)),
        ("Language", segment.language.clone()),
        ("Tags", segment.tags.join(", ")),
        ("Starts (UTC)", time(&segment.start_time)),
        ("Ends (UTC)", time(&segment.end_time)),
        ("Updated (UTC)", short_time(&segment.updated_at)),
        ("Selects", filter),
    ];
    let mut table = table(&["Segment", &segment.id]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_takes_a_json_object_only() {
        assert!(filter(r#"{"hasValue": {"property": "image"}}"#).is_ok());
        assert!(filter("brand eq acme").is_err());
        assert!(filter(r#"["a"]"#).is_err());
    }
}
