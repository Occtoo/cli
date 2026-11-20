use std::io::{IsTerminal, Write};

use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use console::style;
use occtoo::Event;

use super::auth;
use crate::Endpoints;

const TYPE_WIDTH: usize = 28;

#[derive(Subcommand)]
pub enum EventsCommand {
    /// Watch events as they happen, until you press Ctrl-C
    #[command(
        after_help = "Filter: eq, and, or, parentheses and double-quoted strings.\n  \
        type eq \"source.updated\"\n  \
        (type eq \"source.updated\" and sourceId eq \"products\") or type eq \"segment.updated\"\n\n\
        Examples:\n  \
        occtoo events subscribe\n  \
        occtoo events subscribe --filter 'type eq \"source.updated\"'\n  \
        occtoo events subscribe --output json | jq .data"
    )]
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
    }
}

async fn subscribe(
    endpoints: &Endpoints,
    filter: Option<&str>,
    after: Option<&str>,
    output: Format,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let width = std::io::stdout()
        .is_terminal()
        .then(|| console::Term::stdout().size().1 as usize);
    let mut events = client.events(filter, after);
    eprintln!("Listening for events (times are UTC). Press Ctrl-C to stop.");
    loop {
        match events.next().await {
            Ok(event) => {
                let line = match output {
                    Format::Text => text_line(&event, width),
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

/// Writes one line to stdout. `false` when nobody reads it any more, as in `| head -1`.
fn emit(line: &str) -> Result<bool> {
    let mut stdout = std::io::stdout().lock();
    match writeln!(stdout, "{line}").and_then(|()| stdout.flush()) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => Err(error).context("could not write to stdout"),
    }
}

/// One event on one line: time, type, subject and the payload, cut to `width` columns.
fn text_line(event: &Event, width: Option<usize>) -> String {
    let line = format!(
        "{}  {}  {}  {}",
        style(clock(event.time.as_deref())).dim(),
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
            console::strip_ansi_codes(&text_line(&event(), None)),
            "10:15:30  source.updated                products  {\"sourceId\":\"products\"}"
        );
    }

    #[test]
    fn text_line_narrow_terminal_is_cut_with_an_ellipsis() {
        let line = text_line(&event(), Some(20));
        assert_eq!(console::strip_ansi_codes(&line), "10:15:30  source.up…");
    }

    #[test]
    fn clock_missing_time_is_dashes() {
        assert_eq!(clock(None), "--:--:--");
    }
}
