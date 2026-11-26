use std::path::PathBuf;

use anyhow::Result;
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    CardDefinition, Client, NewRelationDefinition, PropertyType, RelationChanges,
    RelationDefinition, RelationFilter, RelationMatch, RelationStatus,
};

use super::auth;
use super::cards::definitions::pick_card;
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const PICK_ROWS: usize = 15;

const RELATION_HELP: &str = "A relation links the cards of two card definitions: a source card is \
    related to the target cards whose value of one property matches its own.\n\n\
    JSON input of `create` (description, tags, the display names and order are optional):\n  \
    {\"id\": \"productVariants\", \"name\": \"Product variants\",\n   \
    \"sourceCardId\": \"products\", \"targetCardId\": \"variants\",\n   \
    \"match\": {\"sourceProperty\": \"sku\", \"targetProperty\": \"parentSku\"},\n   \
    \"sourceDisplayName\": \"Variants\", \"targetDisplayName\": \"Variant of\",\n   \
    \"order\": {\"type\": \"BasedOnTargetProperty\", \"property\": \"position\"}}\n\n\
    JSON input of `edit`, every field optional; a field left out stays as it is:\n  \
    {\"name\": \"Variants\", \"match\": {\"sourceProperty\": \"sku\", \"targetProperty\": \"parent\"}}\n\n\
    Both card definitions have to be Active. A match property is a Text or List card property \
    (not List on both sides), or `id` for the id of the card. The links between cards are built \
    in the background: the relation is Initializing, or Updating after a new match, until it \
    is Active.";

#[derive(Subcommand)]
pub enum RelationsCommand {
    /// List relation definitions
    List {
        /// Only relations whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Only relations from this card definition
        #[arg(long, value_name = "CARD")]
        source_card: Option<String>,
        /// Only relations to this card definition
        #[arg(long, value_name = "CARD")]
        target_card: Option<String>,
        /// Only relations with this status
        #[arg(long, value_enum)]
        status: Option<StatusArg>,
        /// Maximum number of relations to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a relation definition
    Show {
        /// Relation definition id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a relation between two card definitions: answer prompts in a terminal, or give
    /// JSON through --file or stdin
    #[command(after_help = RELATION_HELP)]
    Create {
        /// Read the relation definition from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change a relation definition: prompts for name and description in a terminal, or JSON
    /// through --file or stdin
    #[command(after_help = RELATION_HELP)]
    Edit {
        /// Relation definition id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a relation definition for good
    ///
    /// Refused while a destination endpoint or a segment uses it.
    Delete {
        /// Relation definition id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StatusArg {
    Initializing,
    Updating,
    Active,
}

pub async fn run(command: RelationsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        RelationsCommand::List {
            name,
            source_card,
            target_card,
            status,
            limit,
            output,
        } => {
            let filter = RelationFilter {
                name,
                source_card_id: source_card,
                target_card_id: target_card,
                status: status.map(|status| match status {
                    StatusArg::Initializing => RelationStatus::Initializing,
                    StatusArg::Updating => RelationStatus::Updating,
                    StatusArg::Active => RelationStatus::Active,
                }),
            };
            let relations = auth::client(endpoints)
                .await?
                .list_relation_definitions(&filter, limit as usize)
                .await?;
            match output {
                Some(Output::Json) => print_json(&relations),
                _ => {
                    println!("{}", relations_table(&relations));
                    Ok(())
                }
            }
        }
        RelationsCommand::Show { id, output } => {
            let relation = auth::client(endpoints)
                .await?
                .relation_definition(&id)
                .await?;
            print_relation(&relation, output)
        }
        RelationsCommand::Create { file, output } => {
            let from_json: Option<NewRelationDefinition> = json_input(file.as_deref())?;
            let client = auth::client(endpoints).await?;
            let relation = match from_json {
                Some(relation) => relation,
                None => prompt_relation(&client).await?,
            };
            let created = client.create_relation_definition(&relation).await?;
            eprintln!(
                "Created relation {}. The links between cards are built in the background: \
                 `occtoo relations show {}` has the status Active when they are.",
                created.id, created.id
            );
            print_relation(&created, output)
        }
        RelationsCommand::Edit { id, file, output } => {
            let from_json: Option<RelationChanges> = json_input(file.as_deref())?;
            let client = auth::client(endpoints).await?;
            let changes = match from_json {
                Some(changes) => changes,
                None => prompt_changes(&client.relation_definition(&id).await?)?,
            };
            let saved = client.update_relation_definition(&id, &changes).await?;
            eprintln!("Saved relation {id}");
            print_relation(&saved, output)
        }
        RelationsCommand::Delete { id, yes } => {
            let client = auth::client(endpoints).await?;
            if !confirmed(
                &format!("Delete relation `{id}`? This cannot be undone."),
                yes,
            )? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client.delete_relation_definition(&id).await?;
            eprintln!("Deleted relation {id}");
            Ok(())
        }
    }
}

/// Asks for a relation between two card definitions and the properties that link them.
async fn prompt_relation(client: &Client) -> Result<NewRelationDefinition> {
    cliclack::intro("Create a relation")?;
    let id: String = cliclack::input("Id (a lowercase letter, then letters and digits)")
        .placeholder("productVariants")
        .interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let source = pick_card(client, "Source card (type to filter)").await?;
    let target = pick_card(client, "Target card (type to filter)").await?;
    let source_property = pick_property(&source, "Property of the source card to match on")?;
    let target_property = pick_property(&target, "Property of the target card it matches")?;
    Ok(NewRelationDefinition {
        id,
        name,
        source_card_id: source.id,
        target_card_id: target.id,
        matching: RelationMatch {
            source_property,
            target_property,
        },
        description: None,
        tags: None,
        source_display_name: None,
        target_display_name: None,
        order: None,
    })
}

/// Asks which property of a card to match on: the id of the card, or one of its properties
/// that a relation can match on.
fn pick_property(card: &CardDefinition, question: &str) -> Result<String> {
    Ok(match_properties(card)
        .into_iter()
        .fold(
            cliclack::select(question).item("id".to_owned(), "id", "the id of the card"),
            |select, (id, kind)| select.item(id.clone(), id, kind),
        )
        .filter_mode()
        .max_rows(PICK_ROWS)
        .interact()?)
}

/// The properties of a card that a relation can match on: its texts and lists.
fn match_properties(card: &CardDefinition) -> Vec<(String, PropertyType)> {
    card.properties
        .iter()
        .filter(|property| matches!(property.kind, PropertyType::Text | PropertyType::List))
        .map(|property| (property.id.clone(), property.kind))
        .collect()
}

fn prompt_changes(current: &RelationDefinition) -> Result<RelationChanges> {
    cliclack::intro(format!("Edit relation {}", current.id))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let description: String = cliclack::input("Description (empty clears it)")
        .default_input(current.description.as_deref().unwrap_or_default())
        .required(false)
        .interact()?;
    Ok(RelationChanges {
        name: Some(name).filter(|name| *name != current.name),
        description: Some(description).filter(|description| {
            description != current.description.as_deref().unwrap_or_default()
        }),
        ..RelationChanges::default()
    })
}

fn print_relation(relation: &RelationDefinition, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(relation),
        _ => {
            println!("{}", relation_table(relation));
            Ok(())
        }
    }
}

/// The two sides of a relation with the property each matches on: `products.sku`.
fn sides(relation: &RelationDefinition) -> (String, String) {
    (
        format!(
            "{}.{}",
            relation.source_card_id, relation.matching.source_property
        ),
        format!(
            "{}.{}",
            relation.target_card_id, relation.matching.target_property
        ),
    )
}

fn relations_table(relations: &[RelationDefinition]) -> Table {
    let mut table = table(&["Id", "Name", "From", "To", "Status", "Updated (UTC)"]);
    table.add_rows(relations.iter().map(|relation| {
        let (from, to) = sides(relation);
        vec![
            relation.id.clone(),
            relation.name.clone(),
            from,
            to,
            format!("{:?}", relation.status),
            short_time(&relation.updated_at),
        ]
    }));
    table
}

fn relation_table(relation: &RelationDefinition) -> Table {
    let (from, to) = sides(relation);
    let order = relation
        .order
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    let rows = [
        ("Name", relation.name.clone()),
        (
            "Description",
            relation.description.clone().unwrap_or_default(),
        ),
        ("From", from),
        ("To", to),
        (
            "Shown on the source as",
            relation.source_display_name.clone().unwrap_or_default(),
        ),
        (
            "Shown on the target as",
            relation.target_display_name.clone().unwrap_or_default(),
        ),
        ("Order", order),
        ("Status", format!("{:?}", relation.status)),
        ("Tags", relation.tags.join(", ")),
        ("Updated (UTC)", short_time(&relation.updated_at)),
    ];
    let mut table = table(&["Relation", &relation.id]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    table
}
