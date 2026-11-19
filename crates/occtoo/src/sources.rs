use std::fmt;

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::client::NoFilter;
use crate::{Client, Error};

/// What a source holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceType {
    /// Entries with properties.
    Generic,
    /// Files, uploaded through the Assets API.
    Media,
    /// A type this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Whether a source is in use or being removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceStatus {
    /// In use.
    Active,
    /// Deleted and being cleaned up.
    Purging,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// A source: a named collection of entries or files.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// Identifier, unique in the organization.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// Whether the source is in use or being removed.
    pub status: SourceStatus,
    /// What the source holds.
    #[serde(rename = "type")]
    pub kind: SourceType,
    /// When the source was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When the source was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// A property of a source: one named, typed value that its entries can carry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceProperty {
    /// Identifier, unique in the source.
    pub id: String,
    /// Display name.
    pub display_name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// Data type, for example `Text` or `LocalizedList`. `None` until a type is configured.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// Separator between the items of a list value.
    pub delimiter: Option<String>,
    /// `Active`, or `Updating` / `Deleting` while a change is being applied.
    pub state: String,
}

/// Which sources to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
pub struct SourceFilter {
    /// Keep sources whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Keep sources of this type.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<SourceType>,
    /// Keep sources with this status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<SourceStatus>,
}

/// A source to create.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewSource {
    /// Identifier, unique in the organization. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What the source holds. The API uses `Generic` when this is left out.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<SourceType>,
}

/// Changes to a source. A field left as `None` stays as it is.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceChanges {
    /// New display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New description. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Client {
    /// Lists the sources that match `filter`, at most `max` of them.
    pub async fn list_sources(
        &self,
        filter: &SourceFilter,
        max: usize,
    ) -> Result<Vec<Source>, Error> {
        self.pages(&["v1", "sources"], filter, max).await
    }

    /// Reads one source.
    pub async fn source(&self, id: &str) -> Result<Source, Error> {
        self.json(self.request(Method::GET, &["v1", "sources", id]))
            .await
    }

    /// Creates a source.
    pub async fn create_source(&self, source: &NewSource) -> Result<Source, Error> {
        self.json(self.request(Method::POST, &["v1", "sources"]).json(source))
            .await
    }

    /// Changes the name or description of a source.
    pub async fn update_source(&self, id: &str, changes: &SourceChanges) -> Result<Source, Error> {
        self.json(
            self.request(Method::PATCH, &["v1", "sources", id])
                .json(changes),
        )
        .await
    }

    /// Lists the properties of a source, at most `max` of them.
    pub async fn list_source_properties(
        &self,
        id: &str,
        max: usize,
    ) -> Result<Vec<SourceProperty>, Error> {
        self.pages(&["v1", "sources", id, "properties"], &NoFilter {}, max)
            .await
    }
}

impl fmt::Display for SourceType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            SourceType::Generic => "Generic",
            SourceType::Media => "Media",
            SourceType::Unknown => "Unknown",
        })
    }
}

impl fmt::Display for SourceStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            SourceStatus::Active => "Active",
            SourceStatus::Purging => "Purging",
            SourceStatus::Unknown => "Unknown",
        })
    }
}
