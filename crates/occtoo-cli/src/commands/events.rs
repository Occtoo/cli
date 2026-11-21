use std::io::{IsTerminal, Write};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use console::style;
use occtoo::{Event, EventPosition, EventType, EventsMetadata};
use serde_json::Value;

use super::auth;
use crate::Endpoints;
use crate::output::{Output, print_json, table};

const TYPE_WIDTH: usize = 28;
/// The most events the API returns in one page.
const PAGE: usize = 1000;
const FILTER_HELP: &str = "Filter: eq, and, or, parentheses and double-quoted strings.\n  \
    type eq \"source.updated\"\n  \
    (type eq \"source.updated\" and sourceId eq \"products\") or type eq \"segment.updated\"\n\
    `occtoo events types` lists the types and what a filter can compare for each.";

#[derive(Subcommand)]
pub enum EventsCommand {
    /// Watch events as they happen, until you press Ctrl-C
    #[command(after_help = format!(
        "{FILTER_HELP}\n\n\
        Examples:\n  \
        occtoo events subscribe\n  \
        occtoo events subscribe --filter 'type eq \"source.updated\"'\n  \
        occtoo events subscribe --output json | jq .data"
    ))]
    Subscribe {
        /// Only events that match this filter
        #[arg(long)]
        filter: Option<String>,
        /// Start after this position instead of now: a cursor, or the sequence of an event
        #[arg(long)]
        after: Option<String>,
        /// Output format: one readable line per event, or one JSON document per line
        #[arg(long, short, value_enum, default_value = "text")]
        output: Format,
    },
    /// Read the events Occtoo has kept, oldest first
    #[command(after_help = format!(
        "{FILTER_HELP}\n\n\
        To continue where a run stopped, pass the `sequence` of its last event to --after. \
        `occtoo events subscribe --after` continues the same way and then keeps listening.\n\n\
        Examples:\n  \
        occtoo events list --limit 20\n  \
        occtoo events list --filter 'type eq \"source.updated\"' --output json | jq -r .subject\n  \
        occtoo events list --after 00000000000000001234"
    ))]
    List {
        /// Only events that match this filter
        #[arg(long)]
        filter: Option<String>,
        /// Start after this position instead of at the oldest event: a cursor, or the sequence
        /// of an event
        #[arg(long)]
        after: Option<String>,
        /// Maximum number of events to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format: one readable line per event, or one JSON document per line
        #[arg(long, short, value_enum, default_value = "text")]
        output: Format,
    },
    /// Show how many events Occtoo has kept and where they start and end
    #[command(after_help = FILTER_HELP)]
    Metadata {
        /// Only events that match this filter
        #[arg(long)]
        filter: Option<String>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// List the types of event and what a filter can compare for each
    Types {
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Print the JSON Schema of the payload of an event type
    Schema {
        /// Event type, see `occtoo events types`
        #[arg(value_name = "TYPE")]
        kind: String,
        /// An earlier version of the schema, as `major.minor`, instead of the current one
        #[arg(long)]
        version: Option<String>,
    },
    /// Take the events of a durable destination, one batch at a time, and acknowledge them
    #[command(subcommand)]
    Destinations(DestinationsCommand),
}

#[derive(Subcommand)]
pub enum DestinationsCommand {
    /// Take the next batch of events of a durable destination
    ///
    /// The batch is yours for --visibility seconds. Acknowledge it in that time with
    /// `occtoo events destinations ack`, or pass --ack, or the events are handed out again.
    /// Prints nothing when there are no new events.
    #[command(
        after_help = "With --output json the batch is one document: {\"leaseId\", \"generation\", \
        \"attempt\", \"events\"}.\n\n\
        Examples:\n  \
        occtoo events destinations pull <ID> --ack\n  \
        batch=$(occtoo events destinations pull <ID> --output json)\n  \
        occtoo events destinations ack <ID> $(jq -r '.leaseId, .generation' <<< \"$batch\")"
    )]
    Pull {
        /// Destination id
        id: String,
        /// Maximum number of events to take
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Seconds the batch stays yours before it is handed out again
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..))]
        visibility: u32,
        /// Name of this worker, when several take events from the destination at once
        #[arg(long)]
        worker: Option<String>,
        /// Acknowledge the batch as handled once it is printed
        #[arg(long)]
        ack: bool,
        /// Output format: one readable line per event, or the batch as one JSON document
        #[arg(long, short, value_enum, default_value = "text")]
        output: Format,
    },
    /// Tell a durable destination that a batch is handled
    Ack {
        /// Destination id
        id: String,
        /// The `leaseId` of the batch
        lease: String,
        /// The `generation` of the batch
        generation: i32,
        /// The batch could not be handled: hand it out again
        #[arg(long)]
        failed: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Format {
    Text,
    Json,
}

pub async fn run(command: EventsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        EventsCommand::Subscribe {
            filter,
            after,
            output,
        } => subscribe(endpoints, filter.as_deref(), after.as_deref(), output).await,
        EventsCommand::List {
            filter,
            after,
            limit,
            output,
        } => {
            let limit = limit as usize;
            list(endpoints, filter.as_deref(), after, limit, output).await
        }
        EventsCommand::Metadata { filter, output } => {
            metadata(endpoints, filter.as_deref(), output).await
        }
        EventsCommand::Types { output } => types(endpoints, output).await,
        EventsCommand::Schema { kind, version } => {
            schema(endpoints, &kind, version.as_deref()).await
        }
        EventsCommand::Destinations(DestinationsCommand::Pull {
            id,
            limit,
            visibility,
            worker,
            ack,
            output,
        }) => {
            let lease = Lease {
                limit,
                visibility,
                worker: worker.as_deref(),
                ack,
            };
            pull(endpoints, &id, &lease, output).await
        }
        EventsCommand::Destinations(DestinationsCommand::Ack {
            id,
            lease,
            generation,
            failed,
        }) => acknowledge(endpoints, &id, &lease, generation, !failed).await,
    }
}

/// How `destinations pull` takes a batch.
struct Lease<'a> {
    limit: u32,
    visibility: u32,
    worker: Option<&'a str>,
    ack: bool,
}

async fn subscribe(
    endpoints: &Endpoints,
    filter: Option<&str>,
    after: Option<&str>,
    output: Format,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let width = terminal_width();
    let mut events = client.events(filter, after);
    eprintln!("Listening for events (times are UTC). Press Ctrl-C to stop.");
    loop {
        match events.next().await {
            Ok(event) => {
                let line = match output {
                    Format::Text => text_line(&event, clock(event.time.as_deref()), width),
                    Format::Json => {
                        serde_json::to_string(&event).context("could not encode the event")?
                    }
                };
                if !emit(&line)? {
                    return Ok(());
                }
            }
            Err(error) if error.is_retryable() => {
                eprintln!("{}", style(format!("{error}. Reconnecting...")).dim());
            }
            Err(error) => return Err(error.into()),
        }
    }
}

async fn list(
    endpoints: &Endpoints,
    filter: Option<&str>,
    after: Option<String>,
    limit: usize,
    output: Format,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let width = terminal_width();
    let mut after = after;
    let mut left = limit;
    loop {
        let page = client
            .list_events(filter, after.as_deref(), left.min(PAGE), false)
            .await?;
        for event in &page.items {
            let line = match output {
                Format::Text => text_line(event, &moment(event.time.as_deref()), width),
                Format::Json => {
                    serde_json::to_string(event).context("could not encode the event")?
                }
            };
            if !emit(&line)? {
                return Ok(());
            }
        }
        left = left.saturating_sub(page.items.len());
        match page.items.last() {
            None if left == limit => eprintln!("No events."),
            Some(last) if page.has_more && left == 0 => {
                eprintln!(
                    "More events follow. Continue with --after {}",
                    last.sequence
                );
            }
            _ => {}
        }
        if !page.has_more || page.items.is_empty() || left == 0 {
            return Ok(());
        }
        after = Some(page.after);
    }
}

async fn metadata(
    endpoints: &Endpoints,
    filter: Option<&str>,
    output: Option<Output>,
) -> Result<()> {
    let metadata = auth::client(endpoints)
        .await?
        .events_metadata(filter)
        .await?;
    match output {
        Some(Output::Json) => print_json(&metadata),
        _ => {
            println!("{}", metadata_table(&metadata));
            Ok(())
        }
    }
}

fn metadata_table(metadata: &EventsMetadata) -> Table {
    let position = |position: &Option<EventPosition>| {
        position.as_ref().map_or_else(String::new, |position| {
            format!(
                "{}  (sequence {})",
                moment(position.time.as_deref()),
                position.sequence
            )
        })
    };
    let mut table = table(&["Events", &metadata.total.to_string()]);
    table.add_rows([
        vec!["First".to_owned(), position(&metadata.first)],
        vec!["Latest".to_owned(), position(&metadata.latest)],
    ]);
    table
}

async fn types(endpoints: &Endpoints, output: Option<Output>) -> Result<()> {
    let types = auth::client(endpoints).await?.event_types().await?;
    match output {
        Some(Output::Json) => print_json(&types),
        _ => {
            println!("{}", types_table(&types));
            Ok(())
        }
    }
}

fn types_table(types: &[EventType]) -> Table {
    let mut table = table(&["Type", "Version", "Filter by", "Description"]);
    table.add_rows(types.iter().map(|kind| {
        vec![
            kind.kind.clone(),
            kind.version.clone(),
            kind.filterable_properties.join(", "),
            kind.description.clone(),
        ]
    }));
    table
}

async fn schema(endpoints: &Endpoints, kind: &str, version: Option<&str>) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let schema = match version {
        Some(version) => client.event_schema(kind, version).await?,
        // The list of types carries the current schema of each.
        None => client
            .event_types()
            .await?
            .into_iter()
            .find(|known| known.kind == kind)
            .map(|known| known.schema)
            .with_context(|| {
                format!("`{kind}` is not an event type; `occtoo events types` lists them")
            })?,
    };
    print_json(&schema)
}

async fn pull(endpoints: &Endpoints, id: &str, lease: &Lease<'_>, output: Format) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let batch = client
        .pull_destination_events(id, lease.limit, lease.visibility, lease.worker)
        .await?;
    let Some(batch) = batch else {
        eprintln!("No new events.");
        return Ok(());
    };
    match output {
        Format::Json => print_json(&batch)?,
        Format::Text => {
            let width = terminal_width();
            for event in &batch.events {
                if !emit(&batch_line(event, width))? {
                    // Nobody read the events, so they are not acknowledged.
                    return Ok(());
                }
            }
        }
    }
    if lease.ack {
        return acknowledge(endpoints, id, &batch.lease_id, batch.generation, true).await;
    }
    eprintln!(
        "{} event(s), handed out {} time(s). Acknowledge within {} seconds:\n  \
         occtoo events destinations ack {id} {} {}",
        batch.events.len(),
        batch.attempt,
        lease.visibility,
        batch.lease_id,
        batch.generation
    );
    Ok(())
}

/// An event of a batch on one line. One that is not a CloudEvent is printed as it came.
fn batch_line(event: &Value, width: Option<usize>) -> String {
    match serde_json::from_value::<Event>(event.clone()) {
        Ok(event) => text_line(&event, &moment(event.time.as_deref()), width),
        Err(_) => event.to_string(),
    }
}

async fn acknowledge(
    endpoints: &Endpoints,
    id: &str,
    lease_id: &str,
    generation: i32,
    handled: bool,
) -> Result<()> {
    let acknowledged = auth::client(endpoints)
        .await?
        .acknowledge_events(id, lease_id, generation, handled)
        .await?;
    match (acknowledged.status.as_str(), handled) {
        ("stale", _) => bail!(
            "the batch was no longer yours: it took longer than its visibility and was handed \
             out again. Nothing was acknowledged"
        ),
        (_, true) => eprintln!("Acknowledged."),
        (_, false) => eprintln!("Marked as failed. The batch will be handed out again."),
    }
    Ok(())
}

fn terminal_width() -> Option<usize> {
    std::io::stdout()
        .is_terminal()
        .then(|| console::Term::stdout().size().1 as usize)
}

/// Writes one line to stdout. `false` when nobody reads it any more, as in `| head -1`.
fn emit(line: &str) -> Result<bool> {
    let mut stdout = std::io::stdout().lock();
    match writeln!(stdout, "{line}").and_then(|()| stdout.flush()) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => Err(error).context("could not write to stdout"),
    }
}

/// One event on one line: `time`, type, subject and the payload, cut to `width` columns.
fn text_line(event: &Event, time: &str, width: Option<usize>) -> String {
    let line = format!(
        "{}  {}  {}  {}",
        style(time).dim(),
        style(format!("{:<TYPE_WIDTH$}", event.kind)).cyan(),
        event.subject,
        style(&event.data).dim(),
    );
    match width {
        Some(width) => console::truncate_str(&line, width, "…").into_owned(),
        None => line,
    }
}

/// The time of day (UTC) of an RFC 3339 timestamp.
fn clock(time: Option<&str>) -> &str {
    time.and_then(|time| time.get(11..19)).unwrap_or("--:--:--")
}

/// The date and time of day (UTC) of an RFC 3339 timestamp.
fn moment(time: Option<&str>) -> String {
    time.and_then(|time| time.get(..19)).map_or_else(
        || "----------  --:--:--".to_owned(),
        |time| time.replace('T', " "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> Event {
        serde_json::from_value(serde_json::json!({
            "specversion": "1.0",
            "id": "1",
            "type": "source.updated",
            "source": "occtoo",
            "subject": "products",
            "time": "2026-11-20T10:15:30.123Z",
            "datacontenttype": "application/json",
            "dataschema": "https://example.test/schema",
            "sequence": "0001",
            "tenantid": "tenant",
            "data": { "sourceId": "products" }
        }))
        .unwrap()
    }

    #[test]
    fn text_line_shows_time_type_subject_and_payload() {
        assert_eq!(
            console::strip_ansi_codes(&text_line(&event(), "10:15:30", None)),
            "10:15:30  source.updated                products  {\"sourceId\":\"products\"}"
        );
    }

    #[test]
    fn text_line_narrow_terminal_is_cut_with_an_ellipsis() {
        let line = text_line(&event(), "10:15:30", Some(20));
        assert_eq!(console::strip_ansi_codes(&line), "10:15:30  source.up…");
    }

    #[test]
    fn moment_has_the_date_and_the_time_of_day() {
        assert_eq!(
            moment(Some("2026-11-20T10:15:30.123Z")),
            "2026-11-20 10:15:30"
        );
        assert_eq!(moment(None), "----------  --:--:--");
    }

    #[test]
    fn batch_line_event_that_is_not_a_cloud_event_is_printed_as_it_came() {
        assert_eq!(
            batch_line(&serde_json::json!({ "a": 1 }), None),
            r#"{"a":1}"#
        );
    }

    #[test]
    fn clock_missing_time_is_dashes() {
        assert_eq!(clock(None), "--:--:--");
    }
}
