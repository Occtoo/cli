use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use occtoo::{
    Client, NewSource, PropertyDefinition, Source, SourceChanges, SourceEntry, SourceStatus,
};
use serde::{Deserialize, Serialize};

use super::auth;
use super::sources::purged;
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, table};
use crate::profiles::{self, Counts, PROFILES, Profile, SourceSpec};

// ponytail: fixed batch size, one request at a time, no retry. The ceiling on entries per request
// is set per organization; read it from the API error and retry on 429 if seeding gets slow or
// organizations with a lower ceiling show up.
const BATCH: usize = 500;
const MAX_ENTRIES: usize = 100_000;

#[derive(Subcommand)]
pub enum DemoCommand {
    /// List the demo profiles and the sources each one creates
    List {
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create the sources of a profile and fill them with generated entries: answer prompts in a
    /// terminal, or give JSON through --file or stdin
    #[command(
        after_help = "Every source id starts with `demo`, and the entries are the same on every run, so \
        seeding again overwrites instead of duplicating.\n\n\
        JSON input (entries per source, all optional; a source left out gets its default):\n  \
        {\"entries\": {\"demoProducts\": 50, \"demoVariants\": 200}}\n\n\
        Examples:\n  \
        occtoo demo seed\n  \
        echo '{}' | occtoo demo seed ecommerce\n  \
        echo '{\"entries\": {\"demoProducts\": 50}}' | occtoo demo seed ecommerce"
    )]
    Seed {
        /// Profile id, see `occtoo demo list`. Left out in a terminal, you pick from a list
        profile: Option<String>,
        /// Read the entry counts from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Remove the demo data: delete the sources `seed` created, with their entries
    ///
    /// Only sources that `occtoo demo seed` created are touched: a source with one of the demo
    /// ids that holds something else is left alone. Refused for a source that a card definition
    /// uses.
    #[command(after_help = "Examples:\n  \
        occtoo demo cleanup                 (every profile)\n  \
        occtoo demo cleanup ecommerce --yes")]
    Cleanup {
        /// Profile id, see `occtoo demo list`. Left out, the sources of every profile
        profile: Option<String>,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedInput {
    #[serde(default)]
    entries: BTreeMap<String, usize>,
}

/// What `cleanup` did with one source.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Cleaned {
    source_id: &'static str,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Seeded {
    source_id: &'static str,
    entries: usize,
}

pub async fn run(command: DemoCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        DemoCommand::List { output } => list(output),
        DemoCommand::Seed {
            profile,
            file,
            output,
        } => seed(endpoints, profile, file.as_deref(), output).await,
        DemoCommand::Cleanup {
            profile,
            yes,
            output,
        } => cleanup(endpoints, profile.as_deref(), yes, output).await,
    }
}

fn list(output: Option<Output>) -> Result<()> {
    if let Some(Output::Json) = output {
        return print_json(&PROFILES);
    }
    let mut table = table(&["Profile", "Source", "Entries", "Properties"]);
    table.add_rows(PROFILES.iter().flat_map(|profile| {
        profile.sources.iter().map(|spec| {
            vec![
                profile.id.to_owned(),
                spec.id.to_owned(),
                spec.default_entries.to_string(),
                spec.properties
                    .iter()
                    .map(|property| property.id)
                    .collect::<Vec<_>>()
                    .join(", "),
            ]
        })
    }));
    println!("{table}");
    Ok(())
}

async fn seed(
    endpoints: &Endpoints,
    profile_id: Option<String>,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<SeedInput> = json_input(file)?;
    let (profile, counts) = match (profile_id, from_json) {
        (Some(id), Some(input)) => {
            let profile = known(&id)?;
            (profile, counts(profile, &input.entries)?)
        }
        (None, Some(_)) => bail!("pass the profile to seed: occtoo demo seed <PROFILE>"),
        (id, None) => {
            cliclack::intro("Seed demo data")?;
            let profile = match id {
                Some(id) => known(&id)?,
                None => pick_profile()?,
            };
            (profile, counts(profile, &prompt_counts(profile)?)?)
        }
    };
    let client = auth::client(endpoints).await?;
    for spec in profile.sources {
        seed_source(&client, profile, spec, &counts)
            .await
            .with_context(|| {
                format!(
                    "seeding stopped at `{}`; run the command again to continue, \
                     entries already written are overwritten",
                    spec.id
                )
            })?;
    }
    let seeded: Vec<Seeded> = profile
        .sources
        .iter()
        .map(|spec| Seeded {
            source_id: spec.id,
            entries: planned(spec, &counts),
        })
        .collect();
    match output {
        Some(Output::Json) => print_json(&seeded),
        _ => {
            let mut table = table(&["Source", "Entries"]);
            table.add_rows(
                seeded
                    .iter()
                    .map(|source| vec![source.source_id.to_owned(), source.entries.to_string()]),
            );
            println!("{table}");
            eprintln!("Entries are processed in the background and may take a moment to show up.");
            Ok(())
        }
    }
}

async fn cleanup(
    endpoints: &Endpoints,
    profile_id: Option<&str>,
    yes: bool,
    output: Option<Output>,
) -> Result<()> {
    let specs: Vec<&'static SourceSpec> = match profile_id {
        Some(id) => known(id)?.sources.iter().collect(),
        None => PROFILES
            .iter()
            .flat_map(|profile| profile.sources)
            .collect(),
    };
    let client = auth::client(endpoints).await?;
    let mut found: Vec<(&SourceSpec, Source)> = Vec::new();
    for spec in specs {
        if let Some(source) = existing(&client, spec.id).await? {
            found.push((spec, source));
        }
    }
    let (demo, other): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|(_, source)| seeded_entries(source).is_some());
    for (spec, _) in &other {
        eprintln!(
            "Source `{}` was not created by `occtoo demo seed` and is left alone.",
            spec.id
        );
    }
    let ids: Vec<&str> = demo.iter().map(|(spec, _)| spec.id).collect();
    let question = format!(
        "Delete the demo sources {} with their entries?",
        ids.join(", ")
    );
    match ids.is_empty() {
        true => eprintln!("There is no demo data to remove."),
        false if !confirmed(&question, yes)? => {
            eprintln!("Nothing deleted");
            return Ok(());
        }
        false => {}
    }
    let mut cleaned: Vec<Cleaned> = Vec::with_capacity(demo.len() + other.len());
    for (spec, source) in &demo {
        let spinner = cliclack::spinner();
        spinner.start(format!("{}: removing entries", spec.id));
        let removed = remove(&client, source).await;
        match &removed {
            Ok(()) => spinner.stop(format!("{}: deleted", spec.id)),
            Err(_) => spinner.error(format!("{}: failed", spec.id)),
        }
        cleaned.push(Cleaned {
            source_id: spec.id,
            status: match removed {
                Ok(()) => "deleted",
                Err(_) => "failed",
            },
            error: removed.err().map(|error| format!("{error:#}")),
        });
    }
    cleaned.extend(other.iter().map(|(spec, _)| Cleaned {
        source_id: spec.id,
        status: "left alone",
        error: None,
    }));
    match output {
        Some(Output::Json) => print_json(&cleaned)?,
        _ if cleaned.is_empty() => {}
        _ => {
            let mut table = table(&["Source", "Status"]);
            table.add_rows(cleaned.iter().map(|source| {
                let status = match &source.error {
                    Some(error) => format!("{}: {error}", source.status),
                    None => source.status.to_owned(),
                };
                vec![source.source_id.to_owned(), status]
            }));
            println!("{table}");
        }
    }
    let failed = cleaned
        .iter()
        .filter(|source| source.error.is_some())
        .count();
    if failed > 0 {
        bail!("{failed} demo source(s) could not be deleted; run the command again to retry");
    }
    Ok(())
}

/// Removes every entry of a source, waits until they are gone, and deletes the source. Deleting
/// alone would leave the entries behind.
async fn remove(client: &Client, source: &Source) -> Result<()> {
    if source.status != SourceStatus::Purging {
        client.purge_source(&source.id).await?;
    }
    purged(client, &source.id).await?;
    client.delete_source(&source.id).await?;
    Ok(())
}

/// The entry count of every source of `profile`: the default unless `overrides` names it.
fn counts(profile: &Profile, overrides: &BTreeMap<String, usize>) -> Result<Counts> {
    let source_ids = || profile.sources.iter().map(|spec| spec.id);
    if let Some(unknown) = overrides
        .keys()
        .find(|id| !source_ids().any(|known| known == id.as_str()))
    {
        bail!(
            "profile `{}` has no source `{unknown}`; its sources are {}",
            profile.id,
            source_ids().collect::<Vec<_>>().join(", ")
        );
    }
    if let Some((id, entries)) = overrides
        .iter()
        .find(|(_, entries)| **entries > MAX_ENTRIES)
    {
        bail!("{entries} entries for `{id}` is more than the limit of {MAX_ENTRIES}");
    }
    Ok(profile
        .sources
        .iter()
        .map(|spec| {
            let entries = overrides.get(spec.id).copied();
            (spec.id, entries.unwrap_or(spec.default_entries))
        })
        .collect())
}

fn planned(spec: &SourceSpec, counts: &Counts) -> usize {
    counts.get(spec.id).copied().unwrap_or(spec.default_entries)
}

fn known(id: &str) -> Result<&'static Profile> {
    profiles::profile(id).with_context(|| {
        format!(
            "there is no profile `{id}`; the profiles are {}",
            PROFILES
                .iter()
                .map(|profile| profile.id)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

fn pick_profile() -> Result<&'static Profile> {
    let picked = PROFILES
        .iter()
        .fold(cliclack::select("Profile"), |select, profile| {
            select.item(profile.id, profile.name, profile.description)
        })
        .interact()?;
    known(picked)
}

fn prompt_counts(profile: &Profile) -> Result<BTreeMap<String, usize>> {
    profile
        .sources
        .iter()
        .map(|spec| {
            let entries: usize = cliclack::input(format!("{}: how many entries", spec.name))
                .default_input(&spec.default_entries.to_string())
                .interact()?;
            Ok((spec.id.to_owned(), entries))
        })
        .collect()
}

/// Creates one source with its properties and writes its entries. A source left by an earlier
/// seed is reused, and entries beyond the new count are deleted.
async fn seed_source(
    client: &Client,
    profile: &Profile,
    spec: &SourceSpec,
    counts: &Counts,
) -> Result<()> {
    let entries = planned(spec, counts);
    let description = Some(profiles::description(profile, entries));
    let previous = match existing(client, spec.id).await? {
        Some(source) => {
            let Some(previous) = seeded_entries(&source) else {
                bail!(
                    "source `{}` already exists and was not created by `occtoo demo seed`; \
                     it was left untouched",
                    spec.id
                );
            };
            let changes = SourceChanges {
                name: None,
                description,
            };
            client.update_source(spec.id, &changes).await?;
            previous
        }
        None => {
            let source = NewSource {
                id: spec.id.to_owned(),
                name: spec.name.to_owned(),
                description,
                kind: None,
            };
            client.create_source(&source).await?;
            0
        }
    };
    for property in spec.properties {
        let definition = PropertyDefinition {
            display_name: property.name.to_owned(),
            kind: Some(property.kind),
            delimiter: None,
            description: None,
        };
        client
            .upsert_source_property(spec.id, property.id, &definition)
            .await?;
    }
    let progress = cliclack::progress_bar(entries as u64);
    progress.start(format!("{}: writing entries", spec.id));
    let numbers: Vec<usize> = (1..=entries).collect();
    for batch in numbers.chunks(BATCH) {
        let batch: Vec<SourceEntry> = batch
            .iter()
            .map(|number| profiles::entry(spec, *number, counts))
            .collect();
        if let Err(error) = client.ingest_source_entries(spec.id, &batch).await {
            progress.error(format!("{}: stopped", spec.id));
            return Err(error.into());
        }
        progress.inc(batch.len() as u64);
    }
    progress.stop(format!("{}: {entries} entries", spec.id));
    delete_entries(client, spec, entries + 1..=previous).await
}

/// Deletes the entries with these numbers, by the ids `seed` gave them.
async fn delete_entries(
    client: &Client,
    spec: &SourceSpec,
    numbers: RangeInclusive<usize>,
) -> Result<()> {
    let ids: Vec<String> = numbers
        .map(|number| profiles::entry_id(spec, number))
        .collect();
    for batch in ids.chunks(BATCH) {
        client.delete_source_entries(spec.id, batch).await?;
    }
    Ok(())
}

/// The source with this id, or `None` when there is none.
async fn existing(client: &Client, id: &str) -> Result<Option<Source>> {
    match client.source(id).await {
        Ok(source) => Ok(Some(source)),
        Err(occtoo::Error::Api { status, .. }) if status.as_u16() == 404 => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn seeded_entries(source: &Source) -> Option<usize> {
    source
        .description
        .as_deref()
        .and_then(profiles::seeded_entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ecommerce() -> &'static Profile {
        profiles::profile("ecommerce").unwrap()
    }

    #[test]
    fn counts_override_replaces_only_the_named_source() {
        let overrides = BTreeMap::from([("demoProducts".to_owned(), 5)]);
        let counts = counts(ecommerce(), &overrides).unwrap();
        assert_eq!(counts["demoProducts"], 5);
        assert_eq!(counts["demoVariants"], 800);
    }

    #[test]
    fn counts_source_of_another_profile_is_rejected() {
        let overrides = BTreeMap::from([("demoOrders".to_owned(), 5)]);
        let error = counts(ecommerce(), &overrides).unwrap_err().to_string();
        assert!(error.contains("no source `demoOrders`"), "{error}");
    }
}
