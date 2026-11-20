use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use comfy_table::Table;
use occtoo::{
    ManagedTag, ManagedTagFilter, ManagedTagSettings, ManagedTagType, ManagedTagValue,
    ManagedTagValueFilter, ManagedTagValueSettings, NewManagedTag, NewManagedTagValue, TagText,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::auth;
use crate::Endpoints;
use crate::input::{confirmed, explicit, json_input};
use crate::output::{Output, print_json, short_time, table};

const VALUE_LIMIT: usize = 1000;

#[derive(Subcommand)]
pub enum ManagedTagsCommand {
    /// List managed tags
    List {
        /// Only managed tags whose name contains this text
        #[arg(long)]
        name: Option<String>,
        /// Only managed tags of this type
        #[arg(long = "type", value_enum)]
        kind: Option<TypeArg>,
        /// Only the children of this managed tag
        #[arg(long)]
        parent: Option<String>,
        /// Maximum number of managed tags to return
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Show a managed tag and its values
    Show {
        /// Managed tag id
        id: String,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Create a managed tag: answer prompts in a terminal, or give JSON through --file or stdin
    #[command(after_help = "JSON input (parentId is optional):\n  \
        {\"displayName\": \"Colors\", \"type\": \"Text\", \"parentId\": \"<ID>\"}\n\n\
        Types: Text, LocalizedText. The type cannot be changed later.\n\n\
        Examples:\n  \
        occtoo managed-tags create --file tag.json\n  \
        echo '{\"displayName\": \"Colors\", \"type\": \"Text\"}' | occtoo managed-tags create")]
    Create {
        /// Read the managed tag from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change the name or parent of a managed tag: prompts in a terminal, or JSON through
    /// --file or stdin
    #[command(
        after_help = "JSON input, both fields optional. A field left out stays as it is, a null parentId \
        removes the parent. Changing or removing the parent clears the parent of every value:\n  \
        {\"displayName\": \"Colours\", \"parentId\": null}\n\n\
        Examples:\n  \
        echo '{\"displayName\": \"Colours\"}' | occtoo managed-tags edit <ID>"
    )]
    Edit {
        /// Managed tag id
        id: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a managed tag and its values
    Delete {
        /// Managed tag id
        id: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
    /// Add, change and remove the values of a managed tag
    #[command(subcommand)]
    Values(ValuesCommand),
}

#[derive(Subcommand)]
pub enum ValuesCommand {
    /// List the values of a managed tag
    List {
        /// Managed tag id
        tag: String,
        /// Only values whose key contains this text
        #[arg(long)]
        key: Option<String>,
        /// Only the children of the value with this key
        #[arg(long)]
        parent_key: Option<String>,
        /// Maximum number of values to return
        #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Add a value: answer prompts in a terminal, or give JSON through --file or stdin
    #[command(
        after_help = "JSON input (order and parentKey are optional). Give the text as singleValue for a \
        Text tag, as localizedValue for a LocalizedText tag:\n  \
        {\"key\": \"red\", \"value\": {\"singleValue\": \"Red\"}, \"order\": 1, \"parentKey\": \"warm\"}\n  \
        {\"key\": \"red\", \"value\": {\"localizedValue\": {\"en\": \"Red\", \"sv\": \"Röd\"}}}\n\n\
        Examples:\n  \
        echo '{\"key\": \"red\", \"value\": {\"singleValue\": \"Red\"}}' | occtoo managed-tags values create <TAG>"
    )]
    Create {
        /// Managed tag id
        tag: String,
        /// Read the value from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Change a value: prompts in a terminal, or JSON through --file or stdin
    #[command(
        after_help = "JSON input, every field optional. A field left out stays as it is, a null parentKey \
        removes the parent:\n  \
        {\"value\": {\"singleValue\": \"Crimson\"}, \"order\": 2, \"parentKey\": null}\n\n\
        Examples:\n  \
        echo '{\"order\": 2}' | occtoo managed-tags values edit <TAG> red"
    )]
    Edit {
        /// Managed tag id
        tag: String,
        /// Key of the value
        key: String,
        /// Read the changes from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Delete a value. Values that had it as parent lose their parent
    Delete {
        /// Managed tag id
        tag: String,
        /// Key of the value
        key: String,
        /// Delete without asking
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TypeArg {
    Text,
    LocalizedText,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TagChanges {
    display_name: Option<String>,
    #[serde(default, deserialize_with = "explicit")]
    parent_id: Option<Option<String>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ValueChanges {
    value: Option<TagText>,
    order: Option<f64>,
    #[serde(default, deserialize_with = "explicit")]
    parent_key: Option<Option<String>>,
}

/// A managed tag together with its values, as `show` prints it in JSON.
#[derive(Serialize)]
struct Details<'a> {
    #[serde(flatten)]
    tag: &'a ManagedTag,
    values: &'a [ManagedTagValue],
}

pub async fn run(command: ManagedTagsCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        ManagedTagsCommand::List {
            name,
            kind,
            parent,
            limit,
            output,
        } => {
            let filter = ManagedTagFilter {
                name,
                kind: kind.map(|kind| match kind {
                    TypeArg::Text => ManagedTagType::Text,
                    TypeArg::LocalizedText => ManagedTagType::LocalizedText,
                }),
                parent_id: parent,
            };
            list(endpoints, &filter, limit as usize, output).await
        }
        ManagedTagsCommand::Show { id, output } => show(endpoints, &id, output).await,
        ManagedTagsCommand::Create { file, output } => {
            create(endpoints, file.as_deref(), output).await
        }
        ManagedTagsCommand::Edit { id, file, output } => {
            edit(endpoints, &id, file.as_deref(), output).await
        }
        ManagedTagsCommand::Delete { id, yes } => delete(endpoints, &id, yes).await,
        ManagedTagsCommand::Values(command) => values(command, endpoints).await,
    }
}

async fn values(command: ValuesCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        ValuesCommand::List {
            tag,
            key,
            parent_key,
            limit,
            output,
        } => {
            let filter = ManagedTagValueFilter { key, parent_key };
            list_values(endpoints, &tag, &filter, limit as usize, output).await
        }
        ValuesCommand::Create { tag, file, output } => {
            create_value(endpoints, &tag, file.as_deref(), output).await
        }
        ValuesCommand::Edit {
            tag,
            key,
            file,
            output,
        } => edit_value(endpoints, &tag, &key, file.as_deref(), output).await,
        ValuesCommand::Delete { tag, key, yes } => delete_value(endpoints, &tag, &key, yes).await,
    }
}

async fn list(
    endpoints: &Endpoints,
    filter: &ManagedTagFilter,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let tags = auth::client(endpoints)
        .await?
        .list_managed_tags(filter, limit)
        .await?;
    if let Some(Output::Json) = output {
        return print_json(&tags);
    }
    let mut table = table(&["Id", "Name", "Type", "Parent", "Updated (UTC)"]);
    table.add_rows(tags.iter().map(|tag| {
        vec![
            tag.id.clone(),
            tag.display_name.clone(),
            format!("{:?}", tag.kind),
            tag.parent_id.clone().unwrap_or_default(),
            short_time(&tag.last_modified_at),
        ]
    }));
    println!("{table}");
    Ok(())
}

async fn show(endpoints: &Endpoints, id: &str, output: Option<Output>) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let tag = client.managed_tag(id).await?;
    let values = client
        .list_managed_tag_values(id, &ManagedTagValueFilter::default(), VALUE_LIMIT)
        .await?;
    match output {
        Some(Output::Json) => print_json(&Details {
            tag: &tag,
            values: &values,
        }),
        _ => {
            println!("{}", tag_table(&tag));
            if !values.is_empty() {
                println!("{}", values_table(&values));
            }
            Ok(())
        }
    }
}

async fn create(endpoints: &Endpoints, file: Option<&Path>, output: Option<Output>) -> Result<()> {
    let from_json: Option<NewManagedTag> = json_input(file)?;
    let tag = match from_json {
        Some(tag) => tag,
        None => prompt_create()?,
    };
    if tag.kind == ManagedTagType::Unknown {
        bail!("unknown managed tag type: use Text or LocalizedText");
    }
    let tag = auth::client(endpoints)
        .await?
        .create_managed_tag(&tag)
        .await?;
    eprintln!("Created managed tag {}", tag.id);
    print_tag(&tag, output)
}

async fn edit(
    endpoints: &Endpoints,
    id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<TagChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.managed_tag(id).await?;
    let changes = match from_json {
        Some(changes) => changes,
        None => prompt_changes(&current)?,
    };
    let settings = ManagedTagSettings {
        display_name: changes.display_name.unwrap_or(current.display_name),
        parent_id: changes.parent_id.unwrap_or(current.parent_id),
    };
    let tag = client.replace_managed_tag(id, &settings).await?;
    eprintln!("Updated managed tag {}", tag.id);
    print_tag(&tag, output)
}

async fn delete(endpoints: &Endpoints, id: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    let tag = client.managed_tag(id).await?;
    let question = format!("Delete managed tag `{}` and its values?", tag.display_name);
    if !confirmed(&question, yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_managed_tag(id).await?;
    eprintln!("Deleted managed tag {id}");
    Ok(())
}

async fn list_values(
    endpoints: &Endpoints,
    tag_id: &str,
    filter: &ManagedTagValueFilter,
    limit: usize,
    output: Option<Output>,
) -> Result<()> {
    let values = auth::client(endpoints)
        .await?
        .list_managed_tag_values(tag_id, filter, limit)
        .await?;
    match output {
        Some(Output::Json) => print_json(&values),
        _ => {
            println!("{}", values_table(&values));
            Ok(())
        }
    }
}

async fn create_value(
    endpoints: &Endpoints,
    tag_id: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<NewManagedTagValue> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let value = match from_json {
        Some(value) => value,
        None => prompt_value(&client.managed_tag(tag_id).await?)?,
    };
    let value = client.create_managed_tag_value(tag_id, &value).await?;
    eprintln!("Created value {}", value.key);
    print_value(&value, output)
}

async fn edit_value(
    endpoints: &Endpoints,
    tag_id: &str,
    key: &str,
    file: Option<&Path>,
    output: Option<Output>,
) -> Result<()> {
    let from_json: Option<ValueChanges> = json_input(file)?;
    let client = auth::client(endpoints).await?;
    let current = client.managed_tag_value(tag_id, key).await?;
    let changes = match from_json {
        Some(changes) => changes,
        None => prompt_value_changes(&current)?,
    };
    let settings = merged_value(current, changes)?;
    let value = client
        .replace_managed_tag_value(tag_id, key, &settings)
        .await?;
    eprintln!("Updated value {}", value.key);
    print_value(&value, output)
}

async fn delete_value(endpoints: &Endpoints, tag_id: &str, key: &str, yes: bool) -> Result<()> {
    let client = auth::client(endpoints).await?;
    if !confirmed(&format!("Delete value `{key}`?"), yes)? {
        eprintln!("Nothing deleted");
        return Ok(());
    }
    client.delete_managed_tag_value(tag_id, key).await?;
    eprintln!("Deleted value {key}");
    Ok(())
}

/// The settings to send: what the value has now, with the given changes on top.
fn merged_value(
    current: ManagedTagValue,
    changes: ValueChanges,
) -> Result<ManagedTagValueSettings> {
    let value = match changes.value {
        Some(value) => value,
        None => tag_text(&current.value)
            .context("could not read the current text of the value; pass `value` to replace it")?,
    };
    Ok(ManagedTagValueSettings {
        value,
        order: changes.order.unwrap_or(current.order),
        parent_key: changes.parent_key.unwrap_or(current.parent_key),
    })
}

/// The text of a value as the API returns it, in the form the API takes it back.
fn tag_text(value: &Value) -> Option<TagText> {
    match value {
        Value::String(text) => Some(TagText::SingleValue(text.clone())),
        Value::Object(texts) => texts
            .iter()
            .map(|(language, text)| Some((language.clone(), text.as_str()?.to_owned())))
            .collect::<Option<BTreeMap<String, String>>>()
            .map(TagText::LocalizedValue),
        _ => None,
    }
}

/// The text of a value on one line: the text itself, or `en: Red, sv: Röd`.
fn text_line(value: &Value) -> String {
    match tag_text(value) {
        Some(TagText::SingleValue(text)) => text,
        Some(TagText::LocalizedValue(texts)) => texts
            .iter()
            .map(|(language, text)| format!("{language}: {text}"))
            .collect::<Vec<_>>()
            .join(", "),
        None => value.to_string(),
    }
}

fn prompt_create() -> Result<NewManagedTag> {
    cliclack::intro("Create a managed tag")?;
    let display_name: String = cliclack::input("Name").placeholder("Colors").interact()?;
    let kind = cliclack::select("Type (cannot be changed later)")
        .item(ManagedTagType::Text, "Text", "one text per value")
        .item(
            ManagedTagType::LocalizedText,
            "LocalizedText",
            "one text per language per value",
        )
        .interact()?;
    let parent_id = prompt_optional("Parent managed tag id (optional)", None)?;
    Ok(NewManagedTag {
        display_name,
        kind,
        parent_id,
    })
}

fn prompt_changes(current: &ManagedTag) -> Result<TagChanges> {
    cliclack::intro(format!("Edit managed tag {}", current.display_name))?;
    let display_name: String = cliclack::input("Name")
        .default_input(&current.display_name)
        .interact()?;
    let parent_id = prompt_optional(
        "Parent managed tag id (empty removes it)",
        current.parent_id.as_deref(),
    )?;
    Ok(TagChanges {
        display_name: Some(display_name),
        parent_id: Some(parent_id),
    })
}

fn prompt_value(tag: &ManagedTag) -> Result<NewManagedTagValue> {
    cliclack::intro(format!("Add a value to {}", tag.display_name))?;
    let key: String = cliclack::input("Key").placeholder("red").interact()?;
    let value = match tag.kind {
        ManagedTagType::LocalizedText => TagText::LocalizedValue(prompt_texts(BTreeMap::new())?),
        _ => TagText::SingleValue(cliclack::input("Text").interact()?),
    };
    let order: String = cliclack::input("Order (optional)")
        .required(false)
        .validate(
            |order: &String| match order.is_empty() || order.parse::<f64>().is_ok() {
                true => Ok(()),
                false => Err("a number, or nothing"),
            },
        )
        .interact()?;
    let parent_key = prompt_optional("Parent value key (optional)", None)?;
    Ok(NewManagedTagValue {
        key,
        value,
        order: order.parse().ok(),
        parent_key,
    })
}

fn prompt_value_changes(current: &ManagedTagValue) -> Result<ValueChanges> {
    cliclack::intro(format!("Edit value {}", current.key))?;
    let value = match tag_text(&current.value) {
        Some(TagText::LocalizedValue(texts)) => TagText::LocalizedValue(prompt_texts(texts)?),
        Some(TagText::SingleValue(text)) => {
            TagText::SingleValue(cliclack::input("Text").default_input(&text).interact()?)
        }
        None => TagText::SingleValue(cliclack::input("Text").interact()?),
    };
    let order: f64 = cliclack::input("Order")
        .default_input(&current.order.to_string())
        .interact()?;
    let parent_key = prompt_optional(
        "Parent value key (empty removes it)",
        current.parent_key.as_deref(),
    )?;
    Ok(ValueChanges {
        value: Some(value),
        order: Some(order),
        parent_key: Some(parent_key),
    })
}

/// Asks for the text in every language of `current`, then for more languages until declined.
fn prompt_texts(current: BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let mut texts = BTreeMap::new();
    for (language, text) in current {
        let text: String = cliclack::input(format!("Text ({language})"))
            .default_input(&text)
            .interact()?;
        texts.insert(language, text);
    }
    while texts.is_empty() || cliclack::confirm("Add a language?").interact()? {
        let language: String = cliclack::input("Language").placeholder("en").interact()?;
        let text: String = cliclack::input(format!("Text ({language})")).interact()?;
        texts.insert(language, text);
    }
    Ok(texts)
}

/// Asks for something that may be left empty. `None` when it was.
fn prompt_optional(question: &str, current: Option<&str>) -> Result<Option<String>> {
    let answer: String = cliclack::input(question)
        .default_input(current.unwrap_or_default())
        .required(false)
        .interact()?;
    Ok(Some(answer).filter(|answer| !answer.is_empty()))
}

fn print_tag(tag: &ManagedTag, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(tag),
        _ => {
            println!("{}", tag_table(tag));
            Ok(())
        }
    }
}

fn print_value(value: &ManagedTagValue, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(value),
        _ => {
            println!("{}", values_table(std::slice::from_ref(value)));
            Ok(())
        }
    }
}

fn tag_table(tag: &ManagedTag) -> Table {
    let rows = [
        ("Name", tag.display_name.clone()),
        ("Type", format!("{:?}", tag.kind)),
        ("Parent", tag.parent_id.clone().unwrap_or_default()),
        ("Created (UTC)", short_time(&tag.created_at)),
        ("Updated (UTC)", short_time(&tag.last_modified_at)),
    ];
    let mut table = table(&["Id", &tag.id]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    table
}

fn values_table(values: &[ManagedTagValue]) -> Table {
    let mut table = table(&["Key", "Text", "Order", "Parent"]);
    table.add_rows(values.iter().map(|value| {
        vec![
            value.key.clone(),
            text_line(&value.value),
            value.order.to_string(),
            value.parent_key.clone().unwrap_or_default(),
        ]
    }));
    table
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn value(text: Value) -> ManagedTagValue {
        serde_json::from_value(json!({
            "key": "red",
            "value": text,
            "order": 1.0,
            "parentKey": "warm",
            "createdAt": "2026-11-19T20:58:35Z",
            "lastModifiedAt": null,
            "createdBy": "5d1f5f0c-6b0a-4c1e-9a53-0d5f3f1f2a10",
            "updatedBy": null
        }))
        .unwrap()
    }

    #[test]
    fn merged_value_field_left_out_keeps_what_the_value_has() {
        let changes: ValueChanges = serde_json::from_str(r#"{"order": 2}"#).unwrap();
        let settings = merged_value(value(json!({ "en": "Red" })), changes).unwrap();
        assert_eq!(settings.order, 2.0);
        assert_eq!(settings.parent_key.as_deref(), Some("warm"));
        assert_eq!(
            settings.value,
            TagText::LocalizedValue(BTreeMap::from([("en".to_owned(), "Red".to_owned())]))
        );
    }

    #[test]
    fn merged_value_null_parent_key_removes_the_parent() {
        let changes: ValueChanges = serde_json::from_str(r#"{"parentKey": null}"#).unwrap();
        let settings = merged_value(value(json!("Red")), changes).unwrap();
        assert_eq!(settings.parent_key, None);
        assert_eq!(settings.value, TagText::SingleValue("Red".to_owned()));
    }

    #[test]
    fn text_line_localized_value_lists_every_language() {
        assert_eq!(
            text_line(&json!({ "sv": "Röd", "en": "Red" })),
            "en: Red, sv: Röd"
        );
    }
}
