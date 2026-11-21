use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    Client, Lifecycle, LifecycleFilter, LifecycleInitialization, LifecyclePreview,
    LifecycleRevision, LifecycleState, SavedAssessment,
};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Map, Value};

use super::auth;
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const POLL_INTERVAL: Duration = Duration::from_secs(2);

const DEFINITION_HELP: &str = "The definition is JSON only: it is too large for prompts. \
    briefing, applicability and precondition are optional; assertion, precondition and \
    applicability are search predicates:\n  \
    {\"name\": \"Ready to publish\", \"steps\": [{\"slug\": \"basics\", \"name\": \"Basics\", \"rules\": [\n    \
    {\"slug\": \"has-title\", \"severity\": \"Error\", \"message\": \"A title is required\",\n     \
    \"assertion\": {\"hasValue\": {\"property\": \"title\"}}}]}]}\n\n\
    Severities: Error, Warning, Advisory. The API checks the definition and names the field \
    that is wrong.\n\n\
    To start from a saved definition:\n  \
    occtoo lifecycles show <ID> --output json | jq .pendingDefinition > definition.json";

#[derive(Subcommand)]
pub enum LifecyclesCommand {
    /// List the lifecycles of a card
    List {
        /// Card definition id
        card: String,
        /// Only lifecycles in this state
        #[arg(long, value_enum)]
        state: Option<StateArg>,
        /// Maximum number of lifecycles to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a lifecycle and the steps of its pending definition
    Show {
        /// Lifecycle id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Save a definition as a new lifecycle draft: JSON through --file or stdin
    #[command(after_help = DEFINITION_HELP)]
    Create {
        /// Card definition id
        card: String,
        /// Read the definition from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Replace the pending definition of a lifecycle: JSON through --file or stdin
    ///
    /// Nothing changes for entries until `occtoo lifecycles activate`.
    #[command(after_help = DEFINITION_HELP)]
    Edit {
        /// Lifecycle id
        id: String,
        /// Read the definition from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Try a definition on a sample of entries without saving it: JSON through --file or stdin
    #[command(after_help = DEFINITION_HELP)]
    Preview {
        /// Card definition id
        card: String,
        /// Read the definition from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Number of entries to try it on
        #[arg(long, default_value_t = 25, value_parser = clap::value_parser!(u32).range(1..))]
        sample_size: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Activate the pending definition and wait until the existing entries are assessed
    ///
    /// Progress goes to stderr. Ctrl-C stops the waiting, not the assessment: `show` tells
    /// whether the lifecycle is still Initializing or Ready.
    Activate {
        /// Lifecycle id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Throw away the pending definition and keep the active revision
    Discard {
        /// Lifecycle id
        id: String,
        /// Discard without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Delete a lifecycle and what it assessed
    Delete {
        /// Lifecycle id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Show what a lifecycle says about one entry, rule by rule
    ///
    /// Reads the saved result; nothing is assessed. To find entries by how far they have come,
    /// see `occtoo cards entries search --lifecycle`.
    Assessment {
        /// Lifecycle id
        id: String,
        /// Entry id
        entry: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a definition that was activated
    Revision {
        /// Lifecycle id
        id: String,
        /// Revision number, the `Active revision` of `show`
        revision: i64,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StateArg {
    Draft,
    Initializing,
    Ready,
}

/// What the tables show of a definition. The definition itself is passed on untouched.
#[derive(Deserialize)]
struct Outline {
    name: String,
    steps: Vec<StepOutline>,
}

#[derive(Deserialize)]
struct StepOutline {
    slug: String,
    name: String,
    rules: Vec<IgnoredAny>,
}

/// What the tables show of one entry of a preview.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryOutline {
    entry_id: String,
    assessment: AssessmentOutline,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssessmentOutline {
    state: Option<String>,
    first_incomplete_step_id: Option<String>,
    steps: Vec<AssessedStep>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssessedStep {
    step_id: String,
    slug: String,
}

pub async fn run(command: LifecyclesCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        LifecyclesCommand::List {
            card,
            state,
            limit,
            output,
        } => {
            let filter = LifecycleFilter {
                state: state.map(|state| match state {
                    StateArg::Draft => LifecycleState::Draft,
                    StateArg::Initializing => LifecycleState::Initializing,
                    StateArg::Ready => LifecycleState::Ready,
                }),
            };
            list(endpoints, &card, &filter, limit as usize, output).await
        }
        LifecyclesCommand::Show { id, output } => show(endpoints, &id, output).await,
        LifecyclesCommand::Create { card, file, output } => {
            create(endpoints, &card, file.as_deref(), output).await
        }
        LifecyclesCommand::Edit { id, file, output } => {
            edit(endpoints, &id, file.as_deref(), output).await
        }
        LifecyclesCommand::Preview {
            card,
            file,
            sample_size,
            output,
        } => preview(endpoints, &card, file.as_deref(), sample_size, output).await,
        LifecyclesCommand::Activate { id, output } => activate(endpoints, &id, output).await,
        LifecyclesCommand::Discard { id, yes } => discard(endpoints, &id, yes).await,
        LifecyclesCommand::Delete { id, yes } => delete(endpoints, &id, yes).await,
        LifecyclesCommand::Assessment { id, entry, output } => {
            assessment(endpoints, &id, &entry, output).await
        }
        LifecyclesCommand::Revision {
            id,
            revision,
            output,
        } => show_revision(endpoints, &id, revision, output).await,
    }
}

async fn list(
    endpoints: &Endpoints,
    card: &str,
    filter: &LifecycleFilter,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let lifecycles = auth::client(endpoints)
        .await?
        .list_lifecycles(card, filter, limit)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&lifecycles);
    }
    let rows = lifecycles
        .iter()
        .map(|lifecycle| {
            Ok(vec![
                lifecycle.id.clone(),
                format!("{:?}", lifecycle.state),
                revision_text(lifecycle.active_revision),
                pending_outline(lifecycle)?
                    .map(|pending| pending.name)
                    .unwrap_or_default(),
                short_time(&lifecycle.updated_at),
            ])
        })
        .collect::<Result<Vec<_>>>()?;
    let mut table = table(&[
        "Id",
        "State",
        "Active revision",
        "Pending definition",
        "Updated (UTC)",
    ]);
    table.add_rows(rows);
    println!("{table}");
    Ok(())
}

async fn show(endpoints: &Endpoints, id: &str, output: Option<Output>) -> Result<()> {
    let lifecycle = auth::client(endpoints).await?.lifecycle(id).await?;
    print_lifecycle(&lifecycle, output)
}

async fn create(
    endpoints: &Endpoints,
    card: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let definition = definition_input(file)?;
    let lifecycle = auth::client(endpoints)
        .await?
        .create_lifecycle(card, &definition)
        .await?;
    eprintln!(
        "Created lifecycle draft {id}. Activate it with `occtoo lifecycles activate {id}`",
        id = lifecycle.id
    );
    print_lifecycle(&lifecycle, output)
}

async fn edit(
    endpoints: &Endpoints,
    id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let definition = definition_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.lifecycle(id).await?;
    let lifecycle = client
        .save_pending_lifecycle(id, current.etag, Some(&definition))
        .await?;
    eprintln!(
        "Saved the pending definition of lifecycle {id}. Activate it with `occtoo lifecycles activate {id}`"
    );
    print_lifecycle(&lifecycle, output)
}

async fn preview(
    endpoints: &Endpoints,
    card: &str,
    file: Option<&Path>,
    sample_size: u32,
    output: Option<Output>,
) -> Result<()> {
    let definition = definition_input(file)?;
    let preview = auth::client(endpoints)
        .await?
        .preview_lifecycle(card, &definition, sample_size)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&preview);
    }
    println!("{}", distribution_table(&preview));
    println!("{}", entries_table(&preview.entries)?);
    Ok(())
}

async fn activate(endpoints: &Endpoints, id: &str, output: Option<Output>) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let current = client.lifecycle(id).await?;
    client
        .activate_lifecycle(id, current.etag, &uuid_v4(fastrand::u128(..)))
        .await?;
    eprintln!("Activated lifecycle {id}. Assessing the existing entries");
    let initialization = initialized(&client, id).await.with_context(|| {
        format!("lifecycle {id} is activated, but waiting for it failed; check it with `occtoo lifecycles show {id}`")
    })?;
    if initialization.state != LifecycleState::Ready {
        bail!(
            "lifecycle {id} stopped initializing in state {:?}",
            initialization.state
        );
    }
    match initialization.failed_batches {
        Some(failed) if failed > 0 => {
            eprintln!("Lifecycle {id} is ready, but {failed} batches of entries failed")
        }
        _ => eprintln!("Lifecycle {id} is ready"),
    }
    print_lifecycle(&client.lifecycle(id).await?, output)
}

/// Waits until the entries of an activated lifecycle are assessed, with progress on stderr.
async fn initialized(client: &Client, id: &str) -> Result<LifecycleInitialization> {
    let mut shown = String::new();
    loop {
        let initialization = client.lifecycle_initialization(id).await?;
        if initialization.state != LifecycleState::Initializing {
            return Ok(initialization);
        }
        let line = progress_line(&initialization);
        if line != shown {
            eprintln!("{line}");
            shown = line;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

async fn discard(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let lifecycle = client.lifecycle(id).await?;
    let question = format!("Discard the pending definition of lifecycle {id}?");
    if !confirmed(&question, yes)? {
        eprintln!("Nothing discarded");
        return Ok(());
    }
    client
        .save_pending_lifecycle(id, lifecycle.etag, None)
        .await?;
    eprintln!("Discarded the pending definition of lifecycle {id}");
    Ok(())
}

async fn delete(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let lifecycle = client.lifecycle(id).await?;
    let question = format!(
        "Delete lifecycle {id} of card `{}` and what it assessed?",
        lifecycle.card_definition_id
    );
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_lifecycle(id, lifecycle.etag).await?;
    eprintln!("Deleted lifecycle {id}");
    Ok(())
}

async fn show_revision(
    endpoints: &Endpoints,
    id: &str,
    revision: i64,
    output: Option<Output>,
) -> Result<()> {
    let revision = auth::client(endpoints)
        .await?
        .lifecycle_revision(id, revision)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&revision);
    }
    let definition = outline(&revision.definition)?;
    println!("{}", revision_table(&revision, &definition));
    println!("{}", steps_table(&definition.steps));
    Ok(())
}

async fn assessment(
    endpoints: &Endpoints,
    id: &str,
    entry_id: &str,
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    // The API asks for the card as well, which the lifecycle knows.
    let card_id = client.lifecycle(id).await?.card_definition_id;
    let read = client.lifecycle_assessment(&card_id, entry_id, id).await?;
    if let Some(Output::Json) = output {
        return print_json(&read);
    }
    let Some(assessment) = &read.assessment else {
        eprintln!("The lifecycle has no saved assessment of `{entry_id}` yet.");
        return Ok(());
    };
    let rows = [
        ("State", format!("{:?}", assessment.state)),
        ("Revision", assessment.revision.to_string()),
        ("Assessed", short_time(&assessment.evaluated_at)),
    ];
    println!("{}", details_table(["Entry", entry_id], &rows));
    println!("{}", rules_table(assessment));
    Ok(())
}

/// One row per rule. A step is named on its first row, with where the entry stands in it.
fn rules_table(assessment: &SavedAssessment) -> Table {
    let mut table = table(&["Step", "Rule", "Severity", "Outcome", "Message"]);
    table.add_rows(assessment.steps.iter().flat_map(|step| {
        let standing = match (step.complete, step.locked) {
            (true, _) => "complete",
            (false, true) => "locked",
            (false, false) => "incomplete",
        };
        let rules = step.rules.iter().map(|rule| {
            let outcome = match &rule.skipped_reason {
                Some(reason) => format!("{} ({reason})", rule.outcome),
                None => rule.outcome.clone(),
            };
            vec![
                rule.slug.clone(),
                rule.severity.clone(),
                outcome,
                rule.message.clone(),
            ]
        });
        // A step without rules still gets its row.
        let rows: Vec<Vec<String>> = match step.rules.is_empty() {
            true => vec![vec![String::new(); 4]],
            false => rules.collect(),
        };
        rows.into_iter().enumerate().map(move |(index, row)| {
            let name = match index {
                0 => format!("{} ({standing})", step.slug),
                _ => String::new(),
            };
            [vec![name], row].concat()
        })
    }));
    table
}

/// Reads the definition a command was given. There are no prompts for it: without `--file` or
/// piped stdin this fails and says so.
fn definition_input(file: Option<&Path>) -> Result<Value> {
    json_input::<Map<String, Value>>(file)?
        .map(Value::Object)
        .context("a lifecycle definition is given as JSON: pass --file <PATH> or pipe it to stdin; see --help for an example")
}

fn outline(definition: &Value) -> Result<Outline> {
    Outline::deserialize(definition).context(
        "could not read the name and steps of the definition; --output json prints it as it is",
    )
}

fn pending_outline(lifecycle: &Lifecycle) -> Result<Option<Outline>> {
    lifecycle
        .pending_definition
        .as_ref()
        .map(outline)
        .transpose()
}

fn revision_text(revision: Option<i64>) -> String {
    revision.map_or_else(String::new, |revision| revision.to_string())
}

/// One line of progress while a lifecycle is initializing. The number of entries is only final
/// once the scan is complete.
fn progress_line(initialization: &LifecycleInitialization) -> String {
    match (
        initialization.assessed_entries,
        initialization.identified_entries,
    ) {
        (Some(assessed), Some(identified)) if initialization.scan_complete => {
            format!("Assessed {assessed} of {identified} entries")
        }
        (Some(assessed), Some(identified)) => {
            format!("Assessed {assessed} of at least {identified} entries")
        }
        _ => "Waiting for the scan to start".to_owned(),
    }
}

/// Formats 128 random bits as a version 4 UUID, the `requestId` of an activation.
fn uuid_v4(random: u128) -> String {
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        random >> 96,
        (random >> 80) & 0xffff,
        (random >> 64) & 0x0fff,
        ((random >> 48) & 0x3fff) | 0x8000,
        random & 0xffff_ffff_ffff
    )
}

fn print_lifecycle(lifecycle: &Lifecycle, output: Option<Output>) -> Result<()> {
    if let Some(Output::Json) = output {
        return print_json(lifecycle);
    }
    let pending = pending_outline(lifecycle)?;
    println!("{}", lifecycle_table(lifecycle, pending.as_ref()));
    if let Some(pending) = pending {
        println!("{}", steps_table(&pending.steps));
    }
    Ok(())
}

fn lifecycle_table(lifecycle: &Lifecycle, pending: Option<&Outline>) -> Table {
    let rows = [
        ("Card", lifecycle.card_definition_id.clone()),
        ("State", format!("{:?}", lifecycle.state)),
        ("Active revision", revision_text(lifecycle.active_revision)),
        (
            "Pending definition",
            pending.map_or_else(String::new, |pending| pending.name.clone()),
        ),
        ("Created (UTC)", short_time(&lifecycle.created_at)),
        ("Updated (UTC)", short_time(&lifecycle.updated_at)),
    ];
    details_table(["Id", &lifecycle.id], &rows)
}

fn revision_table(revision: &LifecycleRevision, definition: &Outline) -> Table {
    let rows = [
        ("Name", definition.name.clone()),
        ("Activated (UTC)", short_time(&revision.activated_at)),
        (
            "Ready (UTC)",
            revision
                .ready_at
                .as_deref()
                .map_or_else(String::new, short_time),
        ),
    ];
    details_table(["Revision", &revision.revision.to_string()], &rows)
}

/// A table of labelled values under a heading row. Rows without a value are left out.
fn details_table(heading: [&str; 2], rows: &[(&str, String)]) -> Table {
    let mut table = table(&heading);
    table.add_rows(
        rows.iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![(*label).to_owned(), value.clone()]),
    );
    table
}

fn steps_table(steps: &[StepOutline]) -> Table {
    let mut table = table(&["Step", "Name", "Rules"]);
    table.add_rows(steps.iter().map(|step| {
        vec![
            step.slug.clone(),
            step.name.clone(),
            step.rules.len().to_string(),
        ]
    }));
    table
}

fn distribution_table(preview: &LifecyclePreview) -> Table {
    let distribution = preview.sample_distribution;
    let mut table = table(&["Entries tried", "Complete", "Incomplete", "Not applicable"]);
    table.add_row(vec![
        preview.actual_sample_size.to_string(),
        distribution.complete.to_string(),
        distribution.incomplete.to_string(),
        distribution.not_applicable.to_string(),
    ]);
    table
}

fn entries_table(entries: &[Value]) -> Result<Table> {
    let rows = entries
        .iter()
        .map(|entry| {
            EntryOutline::deserialize(entry)
                .map(entry_row)
                .context("could not read an entry of the preview; --output json prints it as it is")
        })
        .collect::<Result<Vec<_>>>()?;
    let mut table = table(&["Entry", "State", "First incomplete step"]);
    table.add_rows(rows);
    Ok(table)
}

fn entry_row(entry: EntryOutline) -> Vec<String> {
    let assessment = entry.assessment;
    let stuck_at = assessment
        .first_incomplete_step_id
        .and_then(|id| assessment.steps.into_iter().find(|step| step.step_id == id))
        .map(|step| step.slug)
        .unwrap_or_default();
    vec![
        entry.entry_id,
        assessment.state.unwrap_or_default(),
        stuck_at,
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn initialization(assessed: Option<i64>, scan_complete: bool) -> LifecycleInitialization {
        serde_json::from_value(json!({
            "lifecycleId": "8a6f0c1e-58d1-4b7e-9f0e-0c7b1f6f2a11",
            "activeRevision": 1,
            "state": "Initializing",
            "activationId": null,
            "startedAt": null,
            "identifiedEntries": assessed.map(|_| 200),
            "assessedEntries": assessed,
            "projectedEntries": assessed,
            "failedBatches": 0,
            "reported": false,
            "scanComplete": scan_complete
        }))
        .unwrap()
    }

    #[test]
    fn progress_line_scan_still_running_says_the_total_can_grow() {
        assert_eq!(
            progress_line(&initialization(Some(50), false)),
            "Assessed 50 of at least 200 entries"
        );
    }

    #[test]
    fn progress_line_counters_missing_says_the_scan_has_not_started() {
        assert_eq!(
            progress_line(&initialization(None, false)),
            "Waiting for the scan to start"
        );
    }

    #[test]
    fn uuid_v4_all_bits_set_keeps_version_and_variant() {
        assert_eq!(uuid_v4(u128::MAX), "ffffffff-ffff-4fff-bfff-ffffffffffff");
    }

    #[test]
    fn entry_row_incomplete_entry_names_the_step_it_is_stuck_at() {
        let entry = EntryOutline::deserialize(json!({
            "entryId": "sku-1",
            "assessment": {
                "applicable": true,
                "state": "Incomplete",
                "firstIncompleteStepId": "s2",
                "steps": [
                    { "stepId": "s1", "slug": "basics", "complete": true },
                    { "stepId": "s2", "slug": "media", "complete": false }
                ]
            }
        }))
        .unwrap();
        assert_eq!(entry_row(entry), ["sku-1", "Incomplete", "media"]);
    }
}
