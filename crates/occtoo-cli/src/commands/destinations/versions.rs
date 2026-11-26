use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use comfy_table::Table;
use occtoo::{
    Client, DestinationEndpoint, DestinationVersion, FirstVersion, Publication, VersionAccess,
    VersionChanges, VersionLanguage, VersionState,
};
use serde::Serialize;

use super::{VERSION_LIMIT, VersionArg, VersionsCommand, details_table, endpoints, version_number};
use crate::Endpoints;
use crate::commands::auth;
use crate::input::{can_prompt, confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const ENDPOINT_LIMIT: usize = 1000;

/// A version with its endpoints and its latest publish, as `show` prints it in JSON.
#[derive(Serialize)]
struct Details<'a> {
    #[serde(flatten)]
    version: &'a DestinationVersion,
    endpoints: &'a [DestinationEndpoint],
    publication: &'a Publication,
}

pub(super) async fn run(command: VersionsCommand, endpoints: &Endpoints) -> Result<()> {
    let client = auth::client(endpoints).await?;
    match command {
        VersionsCommand::List {
            destination,
            limit,
            output,
        } => {
            let versions = client
                .list_destination_versions(&destination, limit as usize)
                .await?;
            match output {
                Some(Output::Json) => print_json(&versions),
                _ => {
                    println!("{}", versions_table(&versions));
                    Ok(())
                }
            }
        }
        VersionsCommand::Show {
            destination,
            version,
            output,
        } => {
            let number = version_number(&client, &destination, version).await?;
            let version = client.destination_version(&destination, number).await?;
            let endpoints = client
                .list_destination_endpoints(&destination, number, ENDPOINT_LIMIT)
                .await?;
            let publication = client.latest_publication(&destination, number).await?;
            if let Some(Output::Json) = output {
                return print_json(&Details {
                    version: &version,
                    endpoints: &endpoints,
                    publication: &publication,
                });
            }
            println!("{}", version_table(&destination, &version));
            if !endpoints.is_empty() {
                println!("{}", endpoints::endpoints_table(&endpoints));
            }
            if !publication.steps.is_empty() {
                println!("{}", publication_table(&publication));
            }
            Ok(())
        }
        VersionsCommand::Create {
            destination,
            file,
            output,
        } => create(&client, &destination, file.as_deref(), output).await,
        VersionsCommand::Edit {
            destination,
            version,
            file,
            output,
        } => {
            let from_json: Option<VersionChanges> = json_input(file.as_deref())?;
            let number = version_number(&client, &destination, version).await?;
            let current = client.destination_version(&destination, number).await?;
            let changes = match from_json {
                Some(changes) => changes,
                None => prompt_changes(&current)?,
            };
            let saved = client
                .update_destination_version(&destination, number, current.etag, &changes)
                .await?;
            eprintln!("Saved version {number} of {destination}");
            print_version(&destination, &saved, output)
        }
        VersionsCommand::Delete {
            destination,
            version,
            yes,
        } => {
            let current = client.destination_version(&destination, version).await?;
            let question = format!(
                "Delete version {version} of destination `{destination}` and what it published?"
            );
            if !confirmed(&question, yes)? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client
                .delete_destination_version(&destination, version, current.etag)
                .await?;
            eprintln!(
                "Deleting version {version} of {destination}. It is taken down in the background."
            );
            Ok(())
        }
    }
}

/// Creates the first version from settings, or a later one as a copy of the latest.
async fn create(
    client: &Client,
    destination: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let existing = client
        .list_destination_versions(destination, VERSION_LIMIT)
        .await?;
    let latest = existing.iter().map(|version| version.version).max();
    let created = match (latest, file) {
        (Some(latest), Some(_)) => bail!(
            "`{destination}` has version {latest} already: a new version copies it and takes no \
             settings. Leave out --file, and change the copy with `occtoo destinations versions edit`"
        ),
        (Some(_), None) => client.create_destination_version(destination, None).await?,
        (None, file) => {
            let settings = match json_input::<FirstVersion>(file)? {
                Some(settings) => settings,
                None if can_prompt() => prompt_first_version(destination)?,
                None => bail!(
                    "the first version of `{destination}` needs its settings as JSON through \
                     --file or stdin; see --help"
                ),
            };
            client
                .create_destination_version(destination, Some(&settings))
                .await?
        }
    };
    match latest {
        Some(latest) => eprintln!(
            "Created version {} of {destination} as a copy of version {latest}.",
            created.version
        ),
        None => eprintln!(
            "Created version {} of {destination}. Add an endpoint with `occtoo destinations \
             endpoints create {destination} latest`, then `occtoo destinations publish {destination}`.",
            created.version
        ),
    }
    print_version(destination, &created, output)
}

pub(super) async fn publish(
    endpoints: &Endpoints,
    destination: &str,
    version: VersionArg,
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let number = version_number(&client, destination, version).await?;
    client
        .publish_destination_version(destination, number)
        .await?;
    eprintln!("Publishing version {number} of {destination}");
    let published = published(&client, destination, number)
        .await
        .with_context(|| {
            format!(
                "the publish of version {number} was started, but waiting for it failed; check \
                 it with `occtoo destinations versions show {destination} {number}`"
            )
        })?;
    if published.state != VersionState::Published {
        bail!(
            "version {number} of {destination} stopped publishing in state {:?}; \
             `occtoo destinations versions show {destination} {number}` shows the steps",
            published.state
        );
    }
    eprintln!("Version {number} of {destination} is published");
    print_version(destination, &published, output)
}

/// Waits until a publish has settled, printing each step of it as it changes.
async fn published(client: &Client, destination: &str, number: u32) -> Result<DestinationVersion> {
    let mut shown: Vec<String> = Vec::new();
    loop {
        let publication = client.latest_publication(destination, number).await?;
        for line in step_lines(&publication) {
            if !shown.contains(&line) {
                eprintln!("{line}");
                shown.push(line);
            }
        }
        let version = client.destination_version(destination, number).await?;
        if !version.state.is_in_progress() {
            return Ok(version);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// One line per step of a publish: what it does and how far it is.
fn step_lines(publication: &Publication) -> Vec<String> {
    publication
        .steps
        .iter()
        .map(|step| format!("  {}: {}", step.title, step.status.to_lowercase()))
        .collect()
}

fn prompt_first_version(destination: &str) -> Result<FirstVersion> {
    cliclack::intro(format!("Create the first version of {destination}"))?;
    let authentication = cliclack::select("Who may call the published API (cannot change later)")
        .item(
            VersionAccess::Protected,
            "Protected",
            "callers send an access token or an API key",
        )
        .item(
            VersionAccess::AllowAnonymous,
            "Anyone",
            "callers need no credentials",
        )
        .interact()?;
    let codes: String = cliclack::input("Languages the API serves, separated by commas")
        .default_input("en")
        .validate(|text: &String| match languages(text).is_empty() {
            true => Err("name at least one language"),
            false => Ok(()),
        })
        .interact()?;
    let languages = languages(&codes);
    let default_language = match languages.as_slice() {
        [only] => only.language.clone(),
        several => several
            .iter()
            .fold(cliclack::select("Default language"), |select, language| {
                select.item(language.language.clone(), &language.language, "")
            })
            .interact()?,
    };
    Ok(FirstVersion {
        authentication,
        languages,
        default_language,
        allowed_origins: None,
        description: None,
    })
}

/// The languages in `en, sv`: each is served from the card data of the same language.
fn languages(codes: &str) -> Vec<VersionLanguage> {
    codes
        .split(',')
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(|code| VersionLanguage {
            language: code.to_owned(),
            source_language: code.to_owned(),
        })
        .collect()
}

fn prompt_changes(current: &DestinationVersion) -> Result<VersionChanges> {
    cliclack::intro(format!("Edit version {}", current.version))?;
    let description: String = cliclack::input("Description (empty clears it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    let origins: String =
        cliclack::input("Origins browsers may call from, separated by commas (* is any)")
            .default_input(&current.allowed_origins.join(", "))
            .interact()?;
    let allowed_origins: Vec<String> = origins
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(VersionChanges {
        languages: None,
        default_language: None,
        allowed_origins: Some(allowed_origins)
            .filter(|origins| *origins != current.allowed_origins),
        description: Some(description).filter(|description| {
            description != current.description.as_deref().unwrap_or_default()
        }),
    })
}

fn print_version(
    destination: &str,
    version: &DestinationVersion,
    output: Option<Output>,
) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(version),
        _ => {
            println!("{}", version_table(destination, version));
            Ok(())
        }
    }
}

/// The languages of a version: `en, sv`, or `en (from en-GB)` when served from another one.
fn languages_text(version: &DestinationVersion) -> String {
    version
        .languages
        .iter()
        .map(
            |language| match language.language == language.source_language {
                true => language.language.clone(),
                false => format!("{} (from {})", language.language, language.source_language),
            },
        )
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn versions_table(versions: &[DestinationVersion]) -> Table {
    let mut table = table(&["Version", "State", "Access", "Languages", "Updated (UTC)"]);
    table.add_rows(versions.iter().map(|version| {
        vec![
            version.version.to_string(),
            format!("{:?}", version.state),
            format!("{:?}", version.authentication),
            languages_text(version),
            short_time(&version.updated_at),
        ]
    }));
    table
}

fn version_table(destination: &str, version: &DestinationVersion) -> Table {
    let heading = format!("{destination} version {}", version.version);
    details_table(
        ["Version", &heading],
        &[
            ("State", format!("{:?}", version.state)),
            ("Stopped because", version.stop_reason.join("; ")),
            ("Access", format!("{:?}", version.authentication)),
            ("Languages", languages_text(version)),
            ("Default language", version.default_language.clone()),
            ("Allowed origins", version.allowed_origins.join(", ")),
            (
                "Description",
                version.description.clone().unwrap_or_default(),
            ),
            ("Revision", version.revision.to_string()),
            ("Token audience", version.id.clone()),
            ("Updated (UTC)", short_time(&version.updated_at)),
        ],
    )
}

fn publication_table(publication: &Publication) -> Table {
    let heading = format!("Latest publish: {}", publication.status);
    let mut table = table(&[&heading, "Status", "Attempt", "At (UTC)"]);
    table.add_rows(publication.steps.iter().map(|step| {
        vec![
            step.title.clone(),
            step.status.clone(),
            step.attempt.to_string(),
            short_time(&step.timestamp),
        ]
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_split_and_served_from_themselves() {
        assert_eq!(
            languages(" en, sv ,"),
            [
                VersionLanguage {
                    language: "en".to_owned(),
                    source_language: "en".to_owned()
                },
                VersionLanguage {
                    language: "sv".to_owned(),
                    source_language: "sv".to_owned()
                }
            ]
        );
    }
}
