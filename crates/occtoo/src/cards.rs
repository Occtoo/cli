use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lifecycles::EntryReadiness;
use crate::sources::StoredValue;
use crate::{Client, Error};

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
