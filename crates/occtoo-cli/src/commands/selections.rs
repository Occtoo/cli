use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use comfy_table::Table;
use occtoo::{
    Client, NewSelection, Selection, SelectionContent, SelectionDirection, SelectionFilter,
    SelectionOrder, SelectionRelated, SelectionSegments, SelectionSettings,
};
use serde::Deserialize;

use super::auth;
use super::cards::definitions::{pick_card, pick_properties};
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

const SELECTION_HELP: &str = "A selection describes content: the cards of one card definition, \
    some of their properties, the segments that limit them and the related cards that come \
    with them. Prompts ask for the card and its properties; segments and related cards are \
    JSON only.\n\n\
    JSON input of `create` (in content, only cardDefinitionId is required):\n  \
    {\"id\": \"webshopProducts\", \"name\": \"Webshop products\", \"content\": {\n    \
    \"cardDefinitionId\": \"products\", \"properties\": [\"title\", \"price\"],\n    \
    \"segments\": {\"include\": [\"inStock\"], \"exclude\": [\"hidden\"]},\n    \
    \"related\": [{\"relationId\": \"productVariants\", \"name\": \"variants\", \"properties\": [\"size\"],\n      \
    \"direction\": \"Outbound\", \"single\": false, \"order\": {\"by\": \"size\", \"direction\": \"Asc\"}}]}}\n\n\
    JSON input of `edit`, both fields optional; a field left out stays as it is, and content \
    replaces the whole content:\n  \
    {\"name\": \"Products\", \"content\": {\"cardDefinitionId\": \"products\", \"properties\": [\"title\"]}}\n\n\
    A related step takes segments and related too, up to 6 levels deep. It follows its relation \
    Outbound, from source to target, or Inbound, from target to source. The id of a card is \
    always included, so do not list it.\n\n\
    To start from a saved selection:\n  \
    occtoo selections show <ID> --output json | jq '{name, content}' > selection.json";

#[derive(Subcommand)]
pub enum SelectionsCommand {
    /// List selections
    List {
        /// Only selections whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Maximum number of selections to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a selection and what it selects
    Show {
        /// Selection id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a selection: answer prompts in a terminal, or give JSON through --file or stdin
    #[command(after_help = SELECTION_HELP)]
    Create {
        /// Read the selection from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change a selection: prompts for name and properties in a terminal, or JSON through --file
    /// or stdin
    #[command(after_help = SELECTION_HELP)]
    Edit {
        /// Selection id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a selection for good
    Delete {
        /// Selection id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

/// Changes to a selection. A field left out stays as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionChanges {
    name: Option<String>,
    content: Option<SelectionContent>,
}

pub async fn run(command: SelectionsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        SelectionsCommand::List {
            name,
            limit,
            output,
        } => {
            let selections = auth::client(endpoints)
                .await?
                .list_selections(&SelectionFilter { name }, limit as usize)
                .await?;
            match output {
                Some(Output::Json) => print_json(&selections),
                _ => {
                    println!("{}", selections_table(&selections));
                    Ok(())
                }
            }
        }
        SelectionsCommand::Show { id, output } => {
            let selection = auth::client(endpoints).await?.selection(&id).await?;
            print_selection(&selection, output)
        }
        SelectionsCommand::Create { file, output } => {
            create(endpoints, file.as_deref(), output).await
        }
        SelectionsCommand::Edit { id, file, output } => {
            edit(endpoints, &id, file.as_deref(), output).await
        }
        SelectionsCommand::Delete { id, yes } => delete(endpoints, &id, yes).await,
    }
}

async fn create(endpoints: &Endpoints, file: Option<&Path>, output: Option<Output>) -> Result<()> {
    let from_json: Option<NewSelection> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let selection = match from_json {
        Some(selection) => selection,
        None => prompt_selection(&client).await?,
    };
    let created = client.create_selection(&selection).await?;
    eprintln!("Created selection {}", created.id);
    print_selection(&created, output)
}

async fn edit(
    endpoints: &Endpoints,
    id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<SelectionChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.selection(id).await?;
    let changes = match from_json {
        Some(changes) => changes,
        None => prompt_changes(&client, &current).await?,
    };
    let settings = SelectionSettings {
        name: changes.name.unwrap_or(current.name),
        content: changes.content.unwrap_or(current.content),
    };
    let saved = client
        .replace_selection(id, current.etag, &settings)
        .await?;
    eprintln!("Saved selection {id}");
    print_selection(&saved, output)
}

async fn delete(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let selection = client.selection(id).await?;
    let question = format!(
        "Delete selection `{}` ({id})? This cannot be undone.",
        selection.name
    );
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_selection(id, selection.etag).await?;
    eprintln!("Deleted selection {id}");
    Ok(())
}

/// Asks for a selection of the cards of one card definition.
async fn prompt_selection(client: &Client) -> Result<NewSelection> {
    cliclack::intro("Create a selection")?;
    let id: String = cliclack::input("Id (a lowercase letter, then letters and digits)")
        .placeholder("webshopProducts")
        .interact()?;
    let name: String = cliclack::input("Name").default_input(&id).interact()?;
    let card = pick_card(client, "Card it selects (type to filter)").await?;
    let all = card.properties.iter().map(|property| property.id.clone());
    let picked = pick_properties(&card, all.collect(), false)?;
    let empty = SelectionContent {
        card_definition_id: card.id,
        properties: None,
        segments: None,
        related: None,
    };
    Ok(NewSelection {
        id,
        name,
        content: with_properties(empty, picked),
    })
}

/// Asks for the name and the card properties of a selection. Its segments and related cards stay
/// as they are.
async fn prompt_changes(client: &Client, current: &Selection) -> Result<SelectionChanges> {
    cliclack::intro(format!("Edit selection {}", current.id))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let content = &current.content;
    let card = client
        .card_definition(&content.card_definition_id)
        .await
        .with_context(|| format!("could not read the card `{}`", content.card_definition_id))?;
    let picked = pick_properties(&card, content.properties.clone().unwrap_or_default(), false)?;
    Ok(SelectionChanges {
        name: Some(name),
        content: Some(with_properties(content.clone(), picked)),
    })
}

/// `content` with the card properties `picked`. Those it had keep their order and new ones go
/// last, so picking the same ones changes nothing.
fn with_properties(content: SelectionContent, picked: Vec<String>) -> SelectionContent {
    let had = content.properties.unwrap_or_default();
    let (kept, new): (Vec<String>, Vec<String>) =
        picked.into_iter().partition(|id| had.contains(id));
    let properties: Vec<String> = had
        .into_iter()
        .filter(|id| kept.contains(id))
        .chain(new)
        .collect();
    SelectionContent {
        properties: Some(properties).filter(|properties| !properties.is_empty()),
        ..content
    }
}

fn print_selection(selection: &Selection, output: Option<Output>) -> Result<()> {
    if let Some(Output::Json) = output {
        return print_json(selection);
    }
    println!("{}", selection_table(selection));
    let related = related_rows(selection.content.related.as_deref(), "");
    if !related.is_empty() {
        println!("{}", related_table(related));
    }
    Ok(())
}

fn selections_table(selections: &[Selection]) -> Table {
    let mut table = table(&["Id", "Name", "Card", "Revision", "Updated (UTC)"]);
    table.add_rows(selections.iter().map(|selection| {
        vec![
            selection.id.clone(),
            selection.name.clone(),
            selection.content.card_definition_id.clone(),
            selection.revision.to_string(),
            short_time(&selection.updated_at),
        ]
    }));
    table
}

fn selection_table(selection: &Selection) -> Table {
    let content = &selection.content;
    let rows = [
        ("Name", selection.name.clone()),
        ("Card", content.card_definition_id.clone()),
        ("Properties", listed(content.properties.as_deref())),
        ("Segments", segments_text(content.segments.as_ref())),
        ("Revision", selection.revision.to_string()),
        ("Updated (UTC)", short_time(&selection.updated_at)),
    ];
    let mut table = table(&["Selection", &selection.id]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    table
}

fn related_table(rows: Vec<Vec<String>>) -> Table {
    let mut table = table(&[
        "Related cards",
        "Relation",
        "Properties",
        "Segments",
        "Order",
        "Takes",
    ]);
    table.add_rows(rows);
    table
}

/// A row per related step, each followed by the steps below it. A step is named by its path from
/// the selected card: `variants.images`.
fn related_rows(related: Option<&[SelectionRelated]>, path: &str) -> Vec<Vec<String>> {
    related
        .unwrap_or_default()
        .iter()
        .flat_map(|step| {
            let name = step.name.as_deref().unwrap_or(&step.relation_id);
            let row = vec![
                format!("{path}{name}"),
                match step.direction {
                    SelectionDirection::Outbound => step.relation_id.clone(),
                    SelectionDirection::Inbound => format!("{} (inbound)", step.relation_id),
                },
                listed(step.properties.as_deref()),
                segments_text(step.segments.as_ref()),
                step.order.as_ref().map(order_text).unwrap_or_default(),
                if step.single { "first" } else { "all" }.to_owned(),
            ];
            let below = related_rows(step.related.as_deref(), &format!("{path}{name}."));
            std::iter::once(row).chain(below)
        })
        .collect()
}

fn listed(ids: Option<&[String]>) -> String {
    ids.unwrap_or_default().join(", ")
}

fn order_text(order: &SelectionOrder) -> String {
    format!("{} {:?}", order.by, order.direction)
}

/// Which segments limit the cards: `in summer, sale; not in hidden`.
fn segments_text(segments: Option<&SelectionSegments>) -> String {
    segments
        .map(|segments| {
            [("in", &segments.include), ("not in", &segments.exclude)]
                .into_iter()
                .map(|(label, ids)| (label, listed(ids.as_deref())))
                .filter(|(_, ids)| !ids.is_empty())
                .map(|(label, ids)| format!("{label} {ids}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_properties_keeps_the_order_it_had_segments_and_related() {
        let content: SelectionContent = serde_json::from_value(serde_json::json!({
            "cardDefinitionId": "products",
            "properties": ["title", "old", "brand"],
            "segments": { "include": ["summer"] },
            "related": [{ "relationId": "productVariants" }]
        }))
        .unwrap();
        let picked = ["brand", "price", "title"].map(str::to_owned).to_vec();

        let changed = with_properties(content.clone(), picked);

        assert_eq!(
            changed,
            SelectionContent {
                properties: Some(["title", "brand", "price"].map(str::to_owned).to_vec()),
                ..content
            }
        );
    }
}
