use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cards::CardEntrySort;
use crate::{Client, Error};

/// What to look for among the entries an endpoint of a destination publishes. An empty search
/// returns the first entries.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DestinationEntrySearch {
    /// Keep entries that match this search predicate over the properties of the endpoint, a
    /// JSON document the API checks.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    /// The language the search works in, for localized values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// What to order the entries by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<CardEntrySort>,
    /// Entries per page, 1 to 500. The API uses 50 when this is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Continue after this cursor, the [`DestinationEntries::after`] of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Whether to count every matching entry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_total_count: bool,
}

/// One page of the entries an endpoint of a destination publishes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationEntries {
    /// The entries.
    pub items: Vec<DestinationEntry>,
    /// Cursor for the next page. `None` on the last one.
    pub after: Option<String>,
    /// How many entries match, when the search asked for it.
    pub total_count: Option<i64>,
}

/// An entry as an endpoint of a destination publishes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DestinationEntry {
    /// Identifier of the entry.
    pub id: String,
    /// The published document. Its shape is that of the endpoint.
    pub content: Value,
}

impl Client {
    /// Searches the entries one endpoint of one version of a destination publishes, and returns
    /// one page.
    pub async fn search_destination_entries(
        &self,
        destination_id: &str,
        version: u32,
        endpoint: &str,
        search: &DestinationEntrySearch,
    ) -> Result<DestinationEntries, Error> {
        let version = version.to_string();
        let segments = [
            "v1",
            "destinations",
            destination_id,
            "versions",
            &version,
            "endpoints",
            endpoint,
            "entries",
            "search",
        ];
        self.json(self.request(Method::POST, &segments).json(search))
            .await
    }
}
