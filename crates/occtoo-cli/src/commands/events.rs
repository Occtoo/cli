use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use console::style;
use occtoo::{Event, EventPosition, EventType, EventsMetadata};

use super::auth;
use crate::Endpoints;
use crate::output::{Output, print_json, table};

mod destinations;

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
    /// Manage event destinations: webhooks and queues events are sent to, and durable
    /// consumers to take them from
    #[command(subcommand)]
    Destinations(DestinationsCommand),
}

#[derive(Subcommand)]
pub enum DestinationsCommand {
    /// List event destinations
    List {
        /// Maximum number of destinations to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show an event destination
    Show {
        /// Destination id or name
        destination: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create an event destination: answer prompts in a terminal, or give JSON through --file
    /// or stdin
    ///
    /// Only events that happen after it is active are delivered. A webhook delivers nothing
    /// until `occtoo events destinations verify`, and its signing secret is printed this once.
    #[command(after_help = format!(
        "JSON input. type is Webhook, AzureStorageQueue, AzureServiceBus or DurableConsumer and \
        cannot change; configuration holds the settings of the type, and a durable consumer \
        takes none:\n  \
        {{\"name\": \"Orders hook\", \"type\": \"Webhook\", \"filter\": \"type eq \\\"source.updated\\\"\",\n   \
        \"configuration\": {{\"endpoint\": \"https://example.com/hooks/occtoo\"}}}}\n  \
        {{\"name\": \"Queue\", \"type\": \"AzureStorageQueue\", \"filter\": \"...\",\n   \
        \"configuration\": {{\"connectionString\": \"...\", \"queueName\": \"occtoo-events\"}}}}\n  \
        {{\"name\": \"Bus\", \"type\": \"AzureServiceBus\", \"filter\": \"...\",\n   \
        \"configuration\": {{\"connectionString\": \"...\", \"entityName\": \"occtoo-events\"}}}}\n  \
        {{\"name\": \"Worker\", \"type\": \"DurableConsumer\", \"filter\": \"...\"}}\n\n\
        A connection string is a secret: pipe the JSON in rather than keeping it in a file. \
        Every branch of the filter has to name a type.\n\n\
        {FILTER_HELP}"
    ))]
    Create {
        /// Read the destination from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change the name, filter or settings of an event destination: prompts for name and
    /// filter in a terminal, or JSON through --file or stdin
    #[command(
        after_help = "JSON input, every field optional; a field left out stays as it is:\n  \
        {\"name\": \"Orders hook\", \"filter\": \"type eq \\\"source.updated\\\"\",\n   \
        \"configuration\": {\"endpoint\": \"https://example.com/hooks/v2\"}}\n\n\
        A new webhook address has to be verified again."
    )]
    Edit {
        /// Destination id or name
        destination: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete an event destination and cancel its pending deliveries
    Delete {
        /// Destination id or name
        destination: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Ask the address of a webhook whether it accepts events from Occtoo, and activate it
    Verify {
        /// Destination id or name
        destination: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Stop delivery to an event destination. Its pending deliveries are cancelled
    Pause {
        /// Destination id or name
        destination: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Start delivery to a paused event destination again
    ///
    /// A webhook or queue skips what happened while it was paused; a durable consumer
    /// continues where it stopped.
    Resume {
        /// Destination id or name
        destination: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// List the recent deliveries of a webhook or queue, newest first
    ///
    /// Delivered events are kept for an hour, failed ones for seven days. A durable consumer
    /// has no deliveries.
    Deliveries {
        /// Destination id or name
        destination: String,
        /// Only deliveries that failed, with the error of their last attempt
        #[arg(long)]
        failed: bool,
        /// Maximum number of deliveries to return
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Take the next batch of events of a durable destination
    ///
    /// The batch is yours for --visibility seconds. Acknowledge it in that time with
    /// `occtoo events destinations ack`, or pass --ack, or the events are handed out again.
    /// Prints nothing when there are no new events.
    #[command(
        after_help = "With --output json the batch is one document: {\"leaseId\", \"generation\", \
        \"attempt\", \"events\"}.\n\n\
        Examples:\n  \
        occtoo events destinations pull <DESTINATION> --ack\n  \
        batch=$(occtoo events destinations pull <DESTINATION> --output json)\n  \
        occtoo events destinations ack <DESTINATION> $(jq -r '.leaseId, .generation' <<< \"$batch\")"
    )]
    Pull {
        /// Destination id or name
        destination: String,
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
        /// Destination id or name
        destination: String,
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
        EventsCommand::Destinations(command) => destinations::run(command, endpoints).await,
    }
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
    fn clock_missing_time_is_dashes() {
        assert_eq!(clock(None), "--:--:--");
    }
}
