use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Subcommand;
use comfy_table::Table;
use occtoo::{
    AccessOption, Application, ApplicationFilter, ApplicationSettings, GrantType, NewApplication,
};
use serde::Deserialize;

use super::auth;
use crate::Endpoints;
use crate::input::{confirmed, explicit, json_input};
use crate::output::{Output, print_json, short_time, table};

const PICK_ROWS: usize = 15;

#[derive(Subcommand)]
pub enum ApplicationsCommand {
    /// List applications
    List {
        /// Only applications whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Only applications with this tag. Repeat it to require several tags
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// Maximum number of applications to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show an application and what it has access to
    Show {
        /// Application id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create an application: answer prompts in a terminal, or give JSON through --file or
    /// stdin. Prints the client secret, which cannot be read again
    #[command(after_help = "JSON input (everything but name is optional):\n  \
        {\n    \
          \"name\": \"Storefront\", \"description\": \"...\", \"tags\": [\"web\"],\n    \
          \"scopeKeys\": [\"...\"], \"resourceSelectors\": [\"...\"], \"apiSelectors\": [\"...\"]\n  \
        }\n\n\
        The keys for scopeKeys, resourceSelectors and apiSelectors are listed by\n\
        `occtoo applications access`: a key goes into the list that matches its type.\n\n\
        Examples:\n  \
        occtoo applications create --file application.json\n  \
        echo '{\"name\": \"Storefront\"}' | occtoo applications create --output json")]
    Create {
        /// Read the application from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change an application: prompts in a terminal, or JSON through --file or stdin
    #[command(
        after_help = "JSON input, every field optional. A field left out stays as it is, a list given \
        replaces the current list, and a null description removes it:\n  \
        {\"name\": \"Storefront\", \"description\": null, \"tags\": [\"web\"], \"scopeKeys\": [\"...\"]}\n\n\
        Examples:\n  \
        occtoo applications edit <ID> --file changes.json\n  \
        echo '{\"tags\": [\"web\", \"eu\"]}' | occtoo applications edit <ID>"
    )]
    Edit {
        /// Application id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete an application. Its client id and secret stop working
    Delete {
        /// Application id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// List what an application can be given access to
    Access {
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplicationChanges {
    name: Option<String>,
    #[serde(default, deserialize_with = "explicit")]
    description: Option<Option<String>>,
    tags: Option<Vec<String>>,
    scope_keys: Option<Vec<String>>,
    resource_selectors: Option<Vec<String>>,
    api_selectors: Option<Vec<String>>,
}

/// The keys of the access options someone picked, each in the list of its type.
#[derive(Default)]
struct Access {
    scope_keys: Vec<String>,
    resource_selectors: Vec<String>,
    api_selectors: Vec<String>,
}

pub async fn run(command: ApplicationsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        ApplicationsCommand::List {
            name,
            tags,
            limit,
            output,
        } => {
            let filter = ApplicationFilter { name, tags };
            list(endpoints, &filter, limit as usize, output).await
        }
        ApplicationsCommand::Show { id, output } => show(endpoints, &id, output).await,
        ApplicationsCommand::Create { file, output } => {
            create(endpoints, file.as_deref(), output).await
        }
        ApplicationsCommand::Edit { id, file, output } => {
            edit(endpoints, &id, file.as_deref(), output).await
        }
        ApplicationsCommand::Delete { id, yes } => delete(endpoints, &id, yes).await,
        ApplicationsCommand::Access { output } => access(endpoints, output).await,
    }
}

async fn list(
    endpoints: &Endpoints,
    filter: &ApplicationFilter,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let applications = auth::client(endpoints)
        .await?
        .list_applications(filter, limit)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&applications);
    }
    let mut table = table(&["Id", "Name", "Client id", "Tags", "Updated (UTC)"]);
    table.add_rows(applications.iter().map(|application| {
        vec![
            application.id.clone(),
            application.name.clone(),
            application.client_id.clone(),
            application.tags.join(", "),
            short_time(&application.last_modified_at),
        ]
    }));
    println!("{table}");
    Ok(())
}

async fn show(endpoints: &Endpoints, id: &str, output: Option<Output>) -> Result<()> {
    let application = auth::client(endpoints).await?.application(id).await?;
    print_application(&application, output)
}

async fn create(endpoints: &Endpoints, file: Option<&Path>, output: Option<Output>) -> Result<()> {
    let from_json: Option<NewApplication> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let application = match from_json {
        Some(application) => application,
        None => prompt_create(&client.application_access_options().await?)?,
    };
    let created = client.create_application(&application).await?;
    eprintln!(
        "Created application {}. The client secret is shown this once: store it now.",
        created.application.id
    );
    match output {
        Some(Output::Json) => print_json(&created),
        _ => {
            let mut table = details_table(&created.application);
            table.add_row(vec!["Client secret", created.client_secret.as_str()]);
            println!("{table}");
            Ok(())
        }
    }
}

async fn edit(
    endpoints: &Endpoints,
    id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<ApplicationChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.application(id).await?;
    let changes = match from_json {
        Some(changes) => changes,
        None => prompt_changes(&current, &client.application_access_options().await?)?,
    };
    let application = client
        .replace_application(id, &merged(current, changes))
        .await?;
    eprintln!("Updated application {}", application.id);
    print_application(&application, output)
}

async fn delete(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let application = client.application(id).await?;
    let question = format!(
        "Delete application `{}`? Its client id and secret stop working.",
        application.name
    );
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_application(id).await?;
    eprintln!("Deleted application {id}");
    Ok(())
}

async fn access(endpoints: &Endpoints, output: Option<Output>) -> Result<()> {
    let options = auth::client(endpoints)
        .await?
        .application_access_options()
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&options);
    }
    let mut table = table(&["Key", "Type", "Name", "Goes into"]);
    table.add_rows(flat(&options, "").into_iter().map(|(path, option)| {
        vec![
            option.key.clone(),
            format!("{:?}", option.grant_type),
            path,
            field(option.grant_type).to_owned(),
        ]
    }));
    println!("{table}");
    Ok(())
}

/// The JSON field of an application that takes the key of an access option of this type.
fn field(grant_type: GrantType) -> &'static str {
    match grant_type {
        GrantType::Scope => "scopeKeys",
        GrantType::Resource => "resourceSelectors",
        GrantType::Api => "apiSelectors",
        GrantType::Group | GrantType::Unknown => "",
    }
}

/// Every option of the tree with the names of the groups above it, parents before children.
fn flat<'a>(options: &'a [AccessOption], above: &str) -> Vec<(String, &'a AccessOption)> {
    options
        .iter()
        .flat_map(|option| {
            let path = match above {
                "" => option.label.clone(),
                above => format!("{above} / {}", option.label),
            };
            let below = flat(&option.children, &path);
            std::iter::once((path, option)).chain(below)
        })
        .collect()
}

/// Sorts the keys someone picked into the lists of an application, by the type of their option.
fn sorted(options: &[AccessOption], picked: &[String]) -> Access {
    let keys = |grant_type: GrantType| -> Vec<String> {
        flat(options, "")
            .into_iter()
            .filter(|(_, option)| option.grant_type == grant_type && picked.contains(&option.key))
            .map(|(_, option)| option.key.clone())
            .collect()
    };
    Access {
        scope_keys: keys(GrantType::Scope),
        resource_selectors: keys(GrantType::Resource),
        api_selectors: keys(GrantType::Api),
    }
}

/// The settings to send: what the application has now, with the given changes on top.
fn merged(current: Application, changes: ApplicationChanges) -> ApplicationSettings {
    ApplicationSettings {
        name: changes.name.unwrap_or(current.name),
        etag: current.etag,
        description: changes.description.unwrap_or(current.description),
        tags: changes.tags.unwrap_or(current.tags),
        scope_keys: changes.scope_keys.unwrap_or(current.scope_keys),
        resource_selectors: changes
            .resource_selectors
            .unwrap_or(current.resource_selectors),
        api_selectors: changes.api_selectors.unwrap_or(current.api_selectors),
    }
}

/// The tags in a comma-separated line.
fn tags(line: &str) -> Vec<String> {
    line.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

fn prompt_create(options: &[AccessOption]) -> Result<NewApplication> {
    cliclack::intro("Create an application")?;
    let name: String = cliclack::input("Name").interact()?;
    let description: String = cliclack::input("Description (optional)")
        .required(false)
        .interact()?;
    let tag_line: String = cliclack::input("Tags, comma-separated (optional)")
        .required(false)
        .interact()?;
    let access = prompt_access(options, Vec::new())?;
    Ok(NewApplication {
        name,
        description: Some(description).filter(|description| !description.is_empty()),
        tags: tags(&tag_line),
        scope_keys: access.scope_keys,
        resource_selectors: access.resource_selectors,
        api_selectors: access.api_selectors,
    })
}

fn prompt_changes(current: &Application, options: &[AccessOption]) -> Result<ApplicationChanges> {
    cliclack::intro(format!("Edit application {}", current.name))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let description: String = cliclack::input("Description (empty removes it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    let tag_line: String = cliclack::input("Tags, comma-separated")
        .default_input(&current.tags.join(", "))
        .required(false)
        .interact()?;
    let granted = [
        current.scope_keys.clone(),
        current.resource_selectors.clone(),
        current.api_selectors.clone(),
    ]
    .concat();
    let access = prompt_access(options, granted)?;
    Ok(ApplicationChanges {
        name: Some(name),
        description: Some(Some(description).filter(|description| !description.is_empty())),
        tags: Some(tags(&tag_line)),
        scope_keys: Some(access.scope_keys),
        resource_selectors: Some(access.resource_selectors),
        api_selectors: Some(access.api_selectors),
    })
}

fn prompt_access(options: &[AccessOption], granted: Vec<String>) -> Result<Access> {
    let grantable: Vec<(String, &AccessOption)> = flat(options, "")
        .into_iter()
        .filter(|(_, option)| !field(option.grant_type).is_empty())
        .collect();
    if grantable.is_empty() {
        return Ok(Access::default());
    }
    let picked = grantable
        .iter()
        .fold(
            cliclack::multiselect("Access (space to select, type to filter)"),
            |select, (path, option)| select.item(option.key.clone(), path, &option.key),
        )
        .initial_values(granted)
        .required(false)
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    Ok(sorted(options, &picked))
}

fn print_application(application: &Application, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(application),
        _ => {
            println!("{}", details_table(application));
            Ok(())
        }
    }
}

fn details_table(application: &Application) -> Table {
    let rows = [
        ("Name", application.name.clone()),
        (
            "Description",
            application.description.clone().unwrap_or_default(),
        ),
        ("Client id", application.client_id.clone()),
        ("Tags", application.tags.join(", ")),
        ("Scopes", application.scope_keys.join("\n")),
        ("Resources", application.resource_selectors.join("\n")),
        ("APIs", application.api_selectors.join("\n")),
        ("Audiences", application.audiences.join("\n")),
        ("Created (UTC)", short_time(&application.created_at)),
        ("Updated (UTC)", short_time(&application.last_modified_at)),
    ];
    let mut table = table(&["Id", &application.id]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn application() -> Application {
        serde_json::from_value(serde_json::json!({
            "id": "a1",
            "name": "Storefront",
            "description": "Web shop",
            "clientId": "client",
            "tags": ["web"],
            "scopeKeys": ["read:sources"],
            "resourceSelectors": ["source:products"],
            "apiSelectors": [],
            "audiences": [],
            "etag": 7,
            "createdAt": "2026-11-19T20:58:35Z",
            "lastModifiedAt": "2026-11-19T21:10:00Z"
        }))
        .unwrap()
    }

    fn option(key: &str, grant_type: GrantType, children: Vec<AccessOption>) -> AccessOption {
        AccessOption {
            key: key.to_owned(),
            grant_type,
            label: key.to_uppercase(),
            description: None,
            resource_id: None,
            audience: None,
            children,
        }
    }

    #[test]
    fn merged_field_left_out_keeps_what_the_application_has() {
        let changes: ApplicationChanges = serde_json::from_str(r#"{"tags": ["eu"]}"#).unwrap();
        let settings = merged(application(), changes);
        assert_eq!(settings.tags, ["eu"]);
        assert_eq!(settings.scope_keys, ["read:sources"]);
        assert_eq!(settings.description.as_deref(), Some("Web shop"));
        assert_eq!(settings.etag, 7);
    }

    #[test]
    fn merged_null_description_removes_it() {
        let changes: ApplicationChanges = serde_json::from_str(r#"{"description": null}"#).unwrap();
        assert_eq!(merged(application(), changes).description, None);
    }

    #[test]
    fn sorted_puts_each_key_into_the_list_of_its_type() {
        let options = [option(
            "sources",
            GrantType::Group,
            vec![
                option("read:sources", GrantType::Scope, vec![]),
                option("source:products", GrantType::Resource, vec![]),
                option("source:prices", GrantType::Resource, vec![]),
            ],
        )];
        let picked = ["source:products".to_owned(), "read:sources".to_owned()];
        let access = sorted(&options, &picked);
        assert_eq!(access.scope_keys, ["read:sources"]);
        assert_eq!(access.resource_selectors, ["source:products"]);
        assert!(access.api_selectors.is_empty());
    }

    #[test]
    fn flat_names_an_option_with_the_groups_above_it() {
        let options = [option(
            "sources",
            GrantType::Group,
            vec![option("read:sources", GrantType::Scope, vec![])],
        )];
        let paths: Vec<String> = flat(&options, "")
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        assert_eq!(paths, ["SOURCES", "SOURCES / READ:SOURCES"]);
    }
}
