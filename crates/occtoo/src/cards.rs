use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use std::collections::BTreeMap;

use crate::client::if_match;
use crate::lifecycles::EntryReadiness;
use crate::sources::{PropertyType, StoredValue};
use crate::{Client, Error};

/// Where a card definition stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardStatus {
    /// Saved, never activated: the card has no entries yet.
    Draft,
    /// In use.
    Active,
    /// Activated, and its entries are being rebuilt.
    Updating,
    /// Taken out of use. Its id stays taken.
    Archived,
    /// Being taken out of use.
    Archiving,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// A card definition as lists return it: without its properties.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardSummary {
    /// Identifier, unique in the organization.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// Labels to find the card definition by.
    pub tags: Vec<String>,
    /// Where it stands.
    pub status: CardStatus,
    /// Version of the card definition. Changing, activating or deleting it takes the value
    /// from the latest read, and fails with status 412 when the card definition changed since.
    pub etag: u32,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// A card definition: which properties of which sources make up the entries of a card.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardDefinition {
    /// Identifier, unique in the organization.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// Labels to find the card definition by.
    pub tags: Vec<String>,
    /// Where it stands.
    pub status: CardStatus,
    /// Version of the card definition, see [`CardSummary::etag`].
    pub etag: u32,
    /// Which property shows as the name, description and image of an entry, by those words.
    pub display_options: BTreeMap<String, String>,
    /// How the properties are grouped for display, as JSON documents.
    pub property_groups: Vec<Value>,
    /// The properties in use. Empty until the first activation is done.
    pub properties: Vec<CardProperty>,
    /// Saved property changes that are not activated yet. `None` when there are none.
    pub pending_changes: Option<CardPropertyChanges>,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// A property of a card: a value its entries take from a property of a source.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardProperty {
    /// Identifier: a lowercase letter, then letters and digits. Cannot be changed later.
    pub id: String,
    /// The source the value comes from.
    pub source_id: String,
    /// The property of that source the value comes from.
    pub source_property_id: String,
    /// Data type, the same as that of the source property. Cannot change once in use.
    #[serde(rename = "type")]
    pub kind: PropertyType,
    /// Display name by language code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<BTreeMap<String, String>>,
    /// Description by language code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<BTreeMap<String, String>>,
    /// Display settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, String>>,
    /// Separator between the items of a list value. Required for the list types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// Position among the properties of the card. 0 keeps the position of a property in use.
    #[serde(default)]
    pub order: f64,
    /// Whether the property is left out where entries are shown.
    #[serde(default)]
    pub is_hidden: bool,
    /// Whether its value can be changed on the card.
    #[serde(default)]
    pub is_editable: bool,
    /// The managed tag whose values fill the property, as a JSON document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_tag_list: Option<Value>,
}

/// Property changes of a card definition that wait for activation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardPropertyChanges {
    /// Properties to add or change: one that is not in use yet is added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<CardProperty>,
    /// Ids of properties in use to remove.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
}

/// A card definition to create. It starts as a draft.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewCardDefinition {
    /// Identifier: a lowercase letter, then letters and digits. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Labels to find the card definition by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Which property shows as the name, description and image of an entry, by those words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_options: Option<BTreeMap<String, String>>,
    /// How the properties are grouped for display, as JSON documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property_groups: Option<Vec<Value>>,
    /// The first properties. They wait as pending changes until the first activation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<CardProperty>,
}

/// Changes to a card definition. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardDefinitionChanges {
    /// New display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New description. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New labels, replacing the current ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Which property shows as the name, description and image of an entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_options: Option<BTreeMap<String, String>>,
    /// How the properties are grouped for display, as JSON documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property_groups: Option<Vec<Value>>,
    /// Replaces every pending property change. Changes without anything in them discard what
    /// is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_changes: Option<CardPropertyChanges>,
}

/// Which card definitions to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
pub struct CardFilter {
    /// Keep card definitions whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Keep card definitions with this status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<CardStatus>,
}

/// What to look for among the entries of a card. An empty search returns the first entries
/// without their values.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardEntrySearch {
    /// Keep entries that match this search predicate, a JSON document the API checks.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    /// The language the search works in, for localized values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// What to order the entries by, at most 10 properties.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<CardEntrySort>,
    /// Ids of the properties to return, at most 100. None returns entries without values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
    /// Ids of the lifecycles to return the readiness of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifecycle_ids: Vec<String>,
    /// Entries per page, 1 to 100. The API uses 25 when this is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Continue after this cursor, the [`CardEntries::after`] of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// `Some(false)` returns counts and facets without the entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_entries: Option<bool>,
    /// Whether to count every matching entry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_total_count: bool,
    /// Whether to return the segments each entry is in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_segments: bool,
    /// Properties to count the values of, at most 10. Each is a JSON document the API checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facets: Vec<Value>,
}

/// One property to order entries by.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardEntrySort {
    /// Id of the property.
    pub property: String,
    /// Which way to order.
    pub direction: SortDirection,
    /// Which item of a list value to order by: `Min` or `Max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// Which way to order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDirection {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// One page of the entries of a card that match a search.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardEntries {
    /// The entries.
    pub items: Vec<CardEntry>,
    /// Cursor for the next page. `None` on the last one.
    pub after: Option<String>,
    /// How many entries match, when the search asked for it.
    pub total_count: Option<i64>,
    /// Where each lifecycle the search asked for stands.
    pub lifecycle_states: Vec<Value>,
    /// The counted values of each property the search asked facets for.
    pub facets: Vec<Facet>,
}

/// An entry of a card.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardEntry {
    /// Identifier of the entry, unique in the card.
    pub id: String,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
    /// The values the search asked for. A localized property has one value per language.
    pub properties: Vec<StoredValue>,
    /// What each lifecycle the search asked for says about the entry.
    pub lifecycles: Vec<EntryReadiness>,
    /// Ids of the segments the entry is in, when the search asked for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<Vec<String>>,
}

/// The format of the file an export writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    /// An Excel workbook, `.xlsx`.
    Excel,
    /// A delimited text file, `.csv`.
    #[serde(rename = "CSV")]
    Csv,
}

/// What to export from a card.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCardExport {
    /// Format of the file.
    pub format: ExportFormat,
    /// Export the entries that match this search predicate, of the kind a segment takes. Every
    /// entry when left out.
    #[serde(rename = "where", skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    /// The language `filter` compares localized values in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Ids of the card properties to export. Every property that is not hidden when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<Vec<String>>,
    /// Codes of the languages to export. The default language of the organization when left
    /// out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
    /// Whether to add the time each entry last changed.
    pub include_timestamp: bool,
    /// What joins the items of a list value in the file. The delimiter of each card property
    /// when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// Name of the file without its extension. The id of the card when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

/// Where an export is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportStatus {
    /// Waiting to start.
    Pending,
    /// Running.
    InProgress,
    /// Finished: the file can be downloaded.
    Completed,
    /// Stopped with an error.
    Failed,
    /// Cancelled by a person.
    Cancelled,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

impl ExportStatus {
    /// Whether the export will not change any more.
    pub fn is_final(self) -> bool {
        !matches!(self, ExportStatus::Pending | ExportStatus::InProgress)
    }
}

/// An export of the entries of a card to a file, written in the background.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardExport {
    /// Identifier of the export.
    pub id: String,
    /// Where the export is.
    pub status: ExportStatus,
    /// Share of the entries written, from 0 to 100. `None` while their number is not known.
    pub progress: Option<f64>,
    /// How many entries the export matches.
    pub total_entries: Option<u64>,
    /// How many entries are written so far.
    pub processed_entries: Option<u64>,
    /// When it was started, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
    /// When the export and its file stop being kept, as an RFC 3339 timestamp.
    pub expires_at: String,
    /// The file, once it can be downloaded.
    pub file: Option<ExportFile>,
}

/// The file an export wrote. Its address is signed: whoever has it can download the file.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFile {
    /// Name of the file.
    pub name: String,
    /// Size of the file in bytes.
    pub size_bytes: Option<u64>,
    /// Where to download it from, with [`Client::download`]. New on every read and valid for
    /// up to 24 hours.
    pub url: String,
}

/// The values a property has among the matching entries, each with the number of entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Facet {
    /// Id of the property.
    pub property: String,
    /// The values, one page of them.
    pub items: Vec<FacetValue>,
    /// Cursor for the next page of values. `None` on the last one.
    pub after: Option<String>,
    /// How many different values there are.
    pub total_count: i64,
}

/// One value of a property and how many matching entries have it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FacetValue {
    /// The value.
    pub value: Value,
    /// The number of entries.
    pub count: i64,
}

impl Client {
    /// Lists the card definitions that match `filter`, at most `max` of them.
    pub async fn list_card_definitions(
        &self,
        filter: &CardFilter,
        max: usize,
    ) -> Result<Vec<CardSummary>, Error> {
        self.pages(&["v1", "card-definitions"], filter, max).await
    }

    /// Reads one card definition, with its properties and pending changes.
    pub async fn card_definition(&self, id: &str) -> Result<CardDefinition, Error> {
        self.json(self.request(Method::GET, &["v1", "card-definitions", id]))
            .await
    }

    /// Creates a card definition as a draft. Its properties wait as pending changes until
    /// [`Client::activate_card_definition`]. Fails with status 409 when the id is taken.
    pub async fn create_card_definition(
        &self,
        card: &NewCardDefinition,
    ) -> Result<CardDefinition, Error> {
        self.json(
            self.request(Method::POST, &["v1", "card-definitions"])
                .json(card),
        )
        .await
    }

    /// Changes a card definition. `etag` is the [`CardDefinition::etag`] of the latest read;
    /// fails with status 412 when the card definition changed since.
    pub async fn update_card_definition(
        &self,
        id: &str,
        etag: u32,
        changes: &CardDefinitionChanges,
    ) -> Result<CardDefinition, Error> {
        self.json(
            self.request(Method::PATCH, &["v1", "card-definitions", id])
                .header("If-Match", if_match(etag))
                .json(changes),
        )
        .await
    }

    /// Puts the pending property changes of a card definition to use. Its entries are rebuilt
    /// in the background: the status is [`CardStatus::Updating`] until that is done. Fails with
    /// status 400 when nothing is pending.
    pub async fn activate_card_definition(
        &self,
        id: &str,
        etag: u32,
    ) -> Result<CardDefinition, Error> {
        let segments = ["v1", "card-definitions", id, "activations"];
        self.json(
            self.request(Method::POST, &segments)
                .header("If-Match", if_match(etag)),
        )
        .await
    }

    /// Deletes a card definition for good. Fails with status 409 while destination endpoints,
    /// relations or segments use it.
    pub async fn delete_card_definition(&self, id: &str, etag: u32) -> Result<(), Error> {
        self.send(
            self.request(Method::DELETE, &["v1", "card-definitions", id])
                .header("If-Match", if_match(etag)),
        )
        .await
        .map(|_| ())
    }

    /// Searches the entries on the other side of a relation of one card entry, and returns one
    /// page. The search applies to the related card; it cannot ask for lifecycles or facets.
    pub async fn search_related_entries(
        &self,
        card_id: &str,
        entry_id: &str,
        relation_id: &str,
        search: &CardEntrySearch,
    ) -> Result<CardEntries, Error> {
        let segments = [
            "v1",
            "card-definitions",
            card_id,
            "entries",
            entry_id,
            "relations",
            relation_id,
            "search",
        ];
        self.json(self.request(Method::POST, &segments).json(search))
            .await
    }

    /// Starts an export of entries of a card to one file. The file is written in the
    /// background: read the export with [`Client::card_export`] until its status is final.
    pub async fn start_card_export(
        &self,
        card_id: &str,
        export: &NewCardExport,
    ) -> Result<CardExport, Error> {
        let segments = ["v1", "card-definitions", card_id, "exports"];
        self.json(self.request(Method::POST, &segments).json(export))
            .await
    }

    /// Reads an export with its status, progress and, once it is completed, its file.
    pub async fn card_export(&self, card_id: &str, export_id: &str) -> Result<CardExport, Error> {
        let segments = ["v1", "card-definitions", card_id, "exports", export_id];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Searches the entries of a card and returns one page.
    pub async fn search_card_entries(
        &self,
        card_id: &str,
        search: &CardEntrySearch,
    ) -> Result<CardEntries, Error> {
        let segments = ["v1", "card-definitions", card_id, "entries", "search"];
        self.json(self.request(Method::POST, &segments).json(search))
            .await
    }
}
