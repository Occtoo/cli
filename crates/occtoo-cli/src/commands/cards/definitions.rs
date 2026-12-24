use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use comfy_table::Table;
use occtoo::{
    CardDefinition, CardDefinitionChanges, CardFilter, CardProperty, CardPropertyChanges,
    CardStatus, CardSummary, Client, NewCardDefinition, PropertyType, SourceFilter, SourceProperty,
};

use crate::Endpoints;
use crate::commands::auth;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const PICK_LIMIT: usize = 500;
const PICK_ROWS: usize = 15;
const PROPERTY_LIMIT: usize = 1000;

pub(super) async fn list(
    endpoints: &Endpoints,
    filter: &CardFilter,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let cards = auth::client(endpoints)
        .await?
        .list_card_definitions(filter, limit)
        .await?;
    match output {
        Some(Output::Json) => print_json(&cards),
        _ => {
            println!("{}", cards_table(&cards));
            Ok(())
        }
    }
}

pub(super) async fn show(endpoints: &Endpoints, id: &str, output: Option<Output>) -> Result<()> {
    let card = auth::client(endpoints).await?.card_definition(id).await?;
    print_card(&card, output)
}

pub(super) async fn create(
    endpoints: &Endpoints,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<NewCardDefinition> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let card = match from_json {
        Some(card) => card,
        None => prompt_card(&client).await?,
    };
    let created = client.create_card_definition(&card).await?;
    eprintln!(
        "Created card definition {} as a draft. `occtoo cards activate {}` puts its properties \
         to use.",
        created.id, created.id
    );
    print_card(&created, output)
}

pub(super) async fn edit(
    endpoints: &Endpoints,
    id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<CardDefinitionChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.card_definition(id).await?;
    let changes = match from_json {
        Some(changes) => changes,
        None => prompt_changes(&current)?,
    };
    let saved = client
        .update_card_definition(id, current.etag, &changes)
        .await?;
    eprintln!("Saved card definition {id}");
    if saved.pending_changes.is_some() {
        eprintln!("Property changes are pending: `occtoo cards activate {id}` puts them to use.");
    }
    print_card(&saved, output)
}

pub(super) async fn activate(
    endpoints: &Endpoints,
    id: &str,
    output: Option<Output>,
) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let current = client.card_definition(id).await?;
    client.activate_card_definition(id, current.etag).await?;
    let spinner = cliclack::spinner();
    spinner.start(format!("Rebuilding the entries of {id}"));
    let rebuilt = rebuilt(&client, id).await;
    match &rebuilt {
        Ok(card) if card.status == CardStatus::Active => {
            spinner.stop(format!("Card definition {id} is active"))
        }
        Ok(card) => spinner.error(format!("Stopped in status {:?}", card.status)),
        Err(_) => spinner.error("Stopped waiting"),
    }
    let card = rebuilt.with_context(|| {
        format!(
            "card definition {id} is activated, but waiting for it failed; check it with \
             `occtoo cards show {id}`"
        )
    })?;
    if card.status != CardStatus::Active {
        bail!(
            "card definition {id} stopped rebuilding in status {:?}",
            card.status
        );
    }
    print_card(&card, output)
}

/// Waits until the entries of an activated card definition are rebuilt.
async fn rebuilt(client: &Client, id: &str) -> Result<CardDefinition> {
    loop {
        let card = client.card_definition(id).await?;
        if card.status != CardStatus::Updating {
            return Ok(card);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

pub(super) async fn discard(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let current = client.card_definition(id).await?;
    if current.pending_changes.is_none() {
        eprintln!("Card definition {id} has no pending property changes.");
        return Ok(());
    }
    if !confirmed(
        &format!("Discard the pending property changes of card definition `{id}`?"),
        yes,
    )? {
        eprintln!("Nothing discarded");
        return Ok(());
    }
    let changes = CardDefinitionChanges {
        pending_changes: Some(CardPropertyChanges::default()),
        ..CardDefinitionChanges::default()
    };
    client
        .update_card_definition(id, current.etag, &changes)
        .await?;
    eprintln!("Discarded the pending property changes of {id}");
    Ok(())
}

pub(super) async fn delete(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let current = client.card_definition(id).await?;
    let question = format!("Delete card definition `{id}`? This cannot be undone.");
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_card_definition(id, current.etag).await?;
    eprintln!("Deleted card definition {id}");
    Ok(())
}

/// Asks which of the active card definitions, and reads the picked one with its properties.
pub(in crate::commands) async fn pick_card(
    client: &Client,
    question: &str,
) -> Result<CardDefinition> {
    let filter = CardFilter {
        name: None,
        status: Some(CardStatus::Active),
    };
    let cards = client.list_card_definitions(&filter, PICK_LIMIT).await?;
    if cards.is_empty() {
        bail!(
            "there is no active card definition: create one with `occtoo cards create` and \
             activate it"
        );
    }
    let id = cards
        .iter()
        .fold(cliclack::select(question), |select, card| {
            select.item(card.id.clone(), &card.name, &card.id)
        })
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    Ok(client.card_definition(&id).await?)
}

/// Asks which properties of `card` to return, with those of `ticked` that it has ticked. At least
/// one has to be picked when `required` is set.
pub(in crate::commands) fn pick_properties(
    card: &CardDefinition,
    ticked: Vec<String>,
    required: bool,
) -> Result<Vec<String>> {
    let has = |id: &String| card.properties.iter().any(|property| property.id == *id);
    Ok(card
        .properties
        .iter()
        .fold(
            cliclack::multiselect("Properties it returns (space to select, type to filter)"),
            |select, property| select.item(property.id.clone(), &property.id, property.kind),
        )
        .initial_values(ticked.into_iter().filter(has).collect())
        .required(required)
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?)
}

/// Asks for a card definition that takes its properties from one source.
async fn prompt_card(client: &Client) -> Result<NewCardDefinition> {
    cliclack::intro("Create a card definition")?;
    let id: String = cliclack::input("Id (a lowercase letter, then letters and digits)")
        .placeholder("product")
        .interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let description: String = cliclack::input("Description (optional)")
        .required(false)
        .interact()?;
    let sources = client
        .list_sources(&SourceFilter::default(), PICK_LIMIT)
        .await?;
    if sources.is_empty() {
        bail!(
            "there are no sources to take properties from: create one with `occtoo sources create`"
        );
    }
    let source_id = sources
        .iter()
        .fold(
            cliclack::select("Source to take the properties from (type to filter)"),
            |select, source| select.item(source.id.clone(), &source.name, &source.id),
        )
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    let available: Vec<CardProperty> = client
        .list_source_properties(&source_id, PROPERTY_LIMIT)
        .await?
        .iter()
        .filter_map(|property| card_property(&source_id, property))
        .collect();
    if available.is_empty() {
        bail!(
            "source `{source_id}` has no property with a type to put on a card; set the types \
             with `occtoo sources properties set`"
        );
    }
    let picked: Vec<usize> = available
        .iter()
        .enumerate()
        .fold(
            cliclack::multiselect("Properties (space to select, type to filter)"),
            |select, (index, property)| {
                select.item(index, &property.source_property_id, property.kind)
            },
        )
        .initial_values((0..available.len()).collect())
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?;
    Ok(NewCardDefinition {
        id,
        name,
        description: Some(description).filter(|description| !description.is_empty()),
        tags: Vec::new(),
        display_options: None,
        property_groups: None,
        properties: picked
            .into_iter()
            .filter_map(|index| available.get(index).cloned())
            .collect(),
    })
}

/// The card property that takes its value from `property` as it is. `None` when the source
/// property has no type, or its id has no letter to start a card property id with.
fn card_property(source_id: &str, property: &SourceProperty) -> Option<CardProperty> {
    let kind = property
        .kind
        .filter(|kind| !matches!(kind, PropertyType::Unknown | PropertyType::Wildcard))?;
    let letters: String = property
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .skip_while(|character| !character.is_ascii_alphabetic())
        .collect();
    let first = letters.chars().next()?;
    Some(CardProperty {
        id: format!(
            "{}{}",
            first.to_ascii_lowercase(),
            letters.get(1..).unwrap_or_default()
        ),
        source_id: source_id.to_owned(),
        source_property_id: property.id.clone(),
        kind,
        name: None,
        description: None,
        settings: None,
        delimiter: property.delimiter.clone(),
        order: 0.0,
        is_hidden: false,
        is_editable: false,
        managed_tag_list: None,
    })
}

fn prompt_changes(current: &CardDefinition) -> Result<CardDefinitionChanges> {
    cliclack::intro(format!("Edit card definition {}", current.id))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let description: String = cliclack::input("Description (empty clears it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    Ok(changes(current, name, description))
}

/// Keeps only the answers that differ from the current card definition.
fn changes(current: &CardDefinition, name: String, description: String) -> CardDefinitionChanges {
    CardDefinitionChanges {
        name: Some(name).filter(|name| *name != current.name),
        description: Some(description).filter(|description| {
            description != current.description.as_deref().unwrap_or_default()
        }),
        ..CardDefinitionChanges::default()
    }
}

fn print_card(card: &CardDefinition, output: Option<Output>) -> Result<()> {
    if let Some(Output::Json) = output {
        return print_json(card);
    }
    println!("{}", details_table(card));
    if !card.properties.is_empty() {
        println!("{}", properties_table("Property", &card.properties));
    }
    if let Some(pending) = &card.pending_changes {
        if !pending.set.is_empty() {
            println!("{}", properties_table("Pending: set", &pending.set));
        }
        if !pending.remove.is_empty() {
            println!("Pending: remove {}", pending.remove.join(", "));
        }
    }
    Ok(())
}

fn cards_table(cards: &[CardSummary]) -> Table {
    let mut table = table(&["Id", "Name", "Status", "Tags", "Updated (UTC)"]);
    table.add_rows(cards.iter().map(|card| {
        vec![
            card.id.clone(),
            card.name.clone(),
            format!("{:?}", card.status),
            card.tags.join(", "),
            short_time(&card.updated_at),
        ]
    }));
    table
}

fn details_table(card: &CardDefinition) -> Table {
    let shown = |options: &std::collections::BTreeMap<String, String>| {
        options
            .iter()
            .map(|(what, property)| format!("{what}: {property}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let rows = [
        ("Name", card.name.clone()),
        ("Description", card.description.clone().unwrap_or_default()),
        ("Status", format!("{:?}", card.status)),
        ("Tags", card.tags.join(", ")),
        ("Shown as", shown(&card.display_options)),
        ("Created (UTC)", short_time(&card.created_at)),
        ("Updated (UTC)", short_time(&card.updated_at)),
    ];
    let mut table = table(&["Card definition", &card.id]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    table
}

fn properties_table(title: &str, properties: &[CardProperty]) -> Table {
    let mut table = table(&[title, "Type", "Source", "Source property", "Name"]);
    table.add_rows(properties.iter().map(|property| {
        let names = property
            .name
            .iter()
            .flatten()
            .map(|(language, name)| format!("{language}: {name}"))
            .collect::<Vec<_>>()
            .join(", ");
        vec![
            property.id.clone(),
            property.kind.to_string(),
            property.source_id.clone(),
            property.source_property_id.clone(),
            names,
        ]
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_property(id: &str, kind: Option<PropertyType>) -> SourceProperty {
        SourceProperty {
            id: id.to_owned(),
            display_name: id.to_owned(),
            description: None,
            kind,
            delimiter: None,
            state: "Active".to_owned(),
        }
    }

    #[test]
    fn card_property_id_starts_with_a_lowercase_letter_and_has_no_other_characters() {
        let property = source_property("1-Product_Name", Some(PropertyType::Text));
        let card = card_property("products", &property).unwrap();
        assert_eq!(card.id, "productName");
        assert_eq!(card.source_property_id, "1-Product_Name");
    }

    #[test]
    fn card_property_without_a_type_or_a_letter_is_left_out() {
        assert!(card_property("products", &source_property("name", None)).is_none());
        let digits = source_property("123", Some(PropertyType::Integer));
        assert!(card_property("products", &digits).is_none());
    }
}
