use anyhow::{Context, Result};
use comfy_table::Table;
use occtoo::{
    CardDefinition, Client, DestinationEndpoint, EndpointChanges, EndpointContent,
    EndpointProperty, NewEndpoint,
};

use super::{EndpointsCommand, details_table, version_number};
use crate::Endpoints;
use crate::commands::auth;
use crate::commands::cards::definitions::pick_card;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, table};

const PICK_ROWS: usize = 15;

pub(super) async fn run(command: EndpointsCommand, endpoints: &Endpoints) -> Result<()> {
    let client = auth::client(endpoints).await?;
    match command {
        EndpointsCommand::List {
            destination,
            version,
            limit,
            output,
        } => {
            let number = version_number(&client, &destination, version).await?;
            let found = client
                .list_destination_endpoints(&destination, number, limit as usize)
                .await?;
            match output {
                Some(Output::Json) => print_json(&found),
                _ => {
                    println!("{}", endpoints_table(&found));
                    Ok(())
                }
            }
        }
        EndpointsCommand::Show {
            destination,
            version,
            endpoint,
            output,
        } => {
            let number = version_number(&client, &destination, version).await?;
            let found = client
                .destination_endpoint(&destination, number, &endpoint)
                .await?;
            print_endpoint(&found, output)
        }
        EndpointsCommand::Create {
            destination,
            version,
            file,
            output,
        } => {
            let from_json: Option<NewEndpoint> = json_input(file.as_deref())?;
            let number = version_number(&client, &destination, version).await?;
            let endpoint = match from_json {
                Some(endpoint) => endpoint,
                None => prompt_endpoint(&client).await?,
            };
            let created = client
                .create_destination_endpoint(&destination, number, &endpoint)
                .await?;
            eprintln!(
                "Created endpoint {} in version {number} of {destination}. \
                 `occtoo destinations publish {destination} {number}` makes it live.",
                created.id
            );
            print_endpoint(&created, output)
        }
        EndpointsCommand::Edit {
            destination,
            version,
            endpoint,
            file,
            output,
        } => {
            let from_json: Option<EndpointChanges> = json_input(file.as_deref())?;
            let number = version_number(&client, &destination, version).await?;
            let current = client
                .destination_endpoint(&destination, number, &endpoint)
                .await?;
            let changes = match from_json {
                Some(changes) => changes,
                None => prompt_changes(&client, &current).await?,
            };
            let saved = client
                .update_destination_endpoint(
                    &destination,
                    number,
                    &endpoint,
                    current.etag,
                    &changes,
                )
                .await?;
            eprintln!("Saved endpoint {endpoint}");
            if saved.pending_content.is_some() {
                eprintln!(
                    "The new content waits for a publish: `occtoo destinations publish \
                     {destination} {number}` makes it live."
                );
            }
            print_endpoint(&saved, output)
        }
        EndpointsCommand::Discard {
            destination,
            version,
            endpoint,
            yes,
        } => {
            let number = version_number(&client, &destination, version).await?;
            let question = format!("Discard the pending content of endpoint `{endpoint}`?");
            if !confirmed(&question, yes)? {
                eprintln!("Nothing discarded");
                return Ok(());
            }
            client
                .discard_pending_endpoint_content(&destination, number, &endpoint)
                .await?;
            eprintln!("Discarded the pending content of {endpoint}");
            Ok(())
        }
        EndpointsCommand::Delete {
            destination,
            version,
            endpoint,
            yes,
        } => {
            let number = version_number(&client, &destination, version).await?;
            let question = format!(
                "Delete endpoint `{endpoint}` of version {number} of destination `{destination}`?"
            );
            if !confirmed(&question, yes)? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client
                .delete_destination_endpoint(&destination, number, &endpoint)
                .await?;
            eprintln!("Deleted endpoint {endpoint}");
            Ok(())
        }
    }
}

/// Asks for an endpoint that returns properties of one card.
async fn prompt_endpoint(client: &Client) -> Result<NewEndpoint> {
    cliclack::intro("Create an endpoint")?;
    let id: String = cliclack::input("Id (3 to 50 letters and digits, part of the API address)")
        .placeholder("products")
        .interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let card = pick_card(client, "Card whose entries it returns (type to filter)").await?;
    let empty = EndpointContent {
        card_id: card.id.clone(),
        properties: Vec::new(),
        segments: None,
        relations: None,
    };
    let picked = pick_properties(&card, &empty, true)?;
    Ok(NewEndpoint {
        id,
        name,
        content: with_properties(&empty, &picked),
        description: None,
    })
}

/// Asks which properties of its card an endpoint returns, starting from what it returns now.
async fn prompt_changes(client: &Client, current: &DestinationEndpoint) -> Result<EndpointChanges> {
    cliclack::intro(format!("Edit endpoint {}", current.id))?;
    let content = current.pending_content.as_ref().unwrap_or(&current.content);
    let card = client
        .card_definition(&content.card_id)
        .await
        .with_context(|| format!("could not read the card `{}`", content.card_id))?;
    let picked = pick_properties(&card, content, false)?;
    let changed = with_properties(content, &picked);
    Ok(EndpointChanges {
        name: None,
        description: None,
        content: Some(changed).filter(|changed| changed != content),
    })
}

/// Asks which properties of `card` to return. Those `content` returns are ticked, or all of
/// them when `all` is set.
fn pick_properties(
    card: &CardDefinition,
    content: &EndpointContent,
    all: bool,
) -> Result<Vec<String>> {
    let returned = |id: &str| content.properties.iter().any(|property| property.id == id);
    let ticked: Vec<String> = card
        .properties
        .iter()
        .map(|property| property.id.clone())
        .filter(|id| all || returned(id))
        .collect();
    Ok(card
        .properties
        .iter()
        .fold(
            cliclack::multiselect("Properties it returns (space to select, type to filter)"),
            |select, property| select.item(property.id.clone(), &property.id, property.kind),
        )
        .initial_values(ticked)
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?)
}

/// `content` returning the properties `ids`. A property it returned before keeps its alias and
/// facet; segments and relations stay as they are.
fn with_properties(content: &EndpointContent, ids: &[String]) -> EndpointContent {
    EndpointContent {
        properties: ids
            .iter()
            .map(|id| {
                content
                    .properties
                    .iter()
                    .find(|property| property.id == *id)
                    .cloned()
                    .unwrap_or_else(|| EndpointProperty {
                        id: id.clone(),
                        alias: None,
                        facet: None,
                    })
            })
            .collect(),
        ..content.clone()
    }
}

fn print_endpoint(endpoint: &DestinationEndpoint, output: Option<Output>) -> Result<()> {
    if let Some(Output::Json) = output {
        return print_json(endpoint);
    }
    println!("{}", endpoint_table(endpoint));
    println!("{}", properties_table("Returns", &endpoint.content));
    if let Some(pending) = &endpoint.pending_content {
        println!("{}", properties_table("Pending", pending));
    }
    Ok(())
}

pub(super) fn endpoints_table(endpoints: &[DestinationEndpoint]) -> Table {
    let mut table = table(&["Endpoint", "Name", "Card", "Properties", "Pending"]);
    table.add_rows(endpoints.iter().map(|endpoint| {
        vec![
            endpoint.id.clone(),
            endpoint.name.clone(),
            endpoint.content.card_id.clone(),
            endpoint.content.properties.len().to_string(),
            match endpoint.pending_content {
                Some(_) => "yes".to_owned(),
                None => String::new(),
            },
        ]
    }));
    table
}

fn endpoint_table(endpoint: &DestinationEndpoint) -> Table {
    let content = &endpoint.content;
    let listed = |values: Option<&serde_json::Value>| {
        values
            .and_then(serde_json::Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let segments = |key: &str| listed(content.segments.as_ref().and_then(|all| all.get(key)));
    let relations = content
        .relations
        .iter()
        .flatten()
        .filter_map(|relation| relation.get("alias").and_then(serde_json::Value::as_str))
        .collect::<Vec<_>>()
        .join(", ");
    details_table(
        ["Endpoint", &endpoint.id],
        &[
            ("Name", endpoint.name.clone()),
            (
                "Description",
                endpoint.description.clone().unwrap_or_default(),
            ),
            ("Card", content.card_id.clone()),
            ("Only in segments", segments("include")),
            ("Not in segments", segments("exclude")),
            ("Relations", relations),
        ],
    )
}

fn properties_table(title: &str, content: &EndpointContent) -> Table {
    let mut table = table(&[title, "As", "Facet"]);
    table.add_rows(content.properties.iter().map(|property| {
        vec![
            property.id.clone(),
            property.alias.clone().unwrap_or_default(),
            match property.facet {
                Some(_) => "yes".to_owned(),
                None => String::new(),
            },
        ]
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_properties_keeps_alias_segments_and_relations() {
        let content: EndpointContent = serde_json::from_value(serde_json::json!({
            "cardId": "product",
            "properties": [{ "id": "brand", "alias": "brandName" }, { "id": "old" }],
            "segments": { "include": ["summer"] },
            "relations": [{ "id": "productVariants", "alias": "variants" }]
        }))
        .unwrap();

        let changed = with_properties(&content, &["brand".to_owned(), "price".to_owned()]);

        assert_eq!(
            serde_json::to_value(&changed).unwrap(),
            serde_json::json!({
                "cardId": "product",
                "properties": [{ "id": "brand", "alias": "brandName" }, { "id": "price" }],
                "segments": { "include": ["summer"] },
                "relations": [{ "id": "productVariants", "alias": "variants" }]
            })
        );
    }
}
