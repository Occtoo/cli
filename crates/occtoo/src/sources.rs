use std::fmt;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

/// Data type of a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropertyType {
    /// One string.
    Text,
    /// One string per language.
    LocalizedText,
    /// Several strings.
    List,
    /// Several strings per language.
    LocalizedList,
    /// True or false.
    Boolean,
    /// A point in time.
    Timestamp,
    /// A whole number.
    Integer,
    /// A number with decimals.
    Decimal,
    /// Any value, stored as it is given.
    Wildcard,
    /// A type this version of the library does not know.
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
    /// Data type. `None` until a type is configured.
    #[serde(rename = "type")]
    pub kind: Option<PropertyType>,
    /// Separator between the items of a list value.
    pub delimiter: Option<String>,
    /// `Active`, or `Updating` / `Deleting` while a change is being applied.
    pub state: String,
}

/// A folder of a source. Every source has a root folder that the system keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceFolder {
    /// Identifier of the folder.
    pub id: String,
    /// The folder it is in. `None` for the root folder.
    pub parent_id: Option<String>,
    /// Display name.
    pub display_name: String,
    /// The name as it appears in paths.
    pub safe_name: String,
    /// Where the folder is, from the root down.
    pub path: String,
    /// Whether the system keeps the folder, as it does the root.
    pub is_system: bool,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FolderFilter<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<&'a str>,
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
#[derive(Debug, Serialize)]
pub struct NewSource {
    /// Identifier, unique in the organization. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What the source holds. The API uses `Generic` when this is left out.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<SourceType>,
}

/// What a property should look like. A field left as `None` keeps its current value.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyDefinition {
    /// Display name.
    pub display_name: String,
    /// Data type. Changing it re-indexes the stored values in the background.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<PropertyType>,
    /// Separator between the items of a list value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// Free-text description. An empty string clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A property to create or change together with others: its id and what it should look like.
#[derive(Debug, Serialize)]
pub struct NamedProperty {
    /// Identifier of the property, unique in the source.
    pub id: String,
    /// What the property should look like.
    #[serde(flatten)]
    pub definition: PropertyDefinition,
}

/// A folder to create in a source.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFolder {
    /// The folder to create it in. The top folder of a source is the one without a parent.
    pub parent_id: String,
    /// Display name.
    pub display_name: String,
    /// The name as it appears in paths: letters and digits only.
    pub safe_name: String,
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

/// An entry of a source: its id and the values to write.
#[derive(Debug, Clone, Serialize)]
pub struct SourceEntry {
    /// Identifier of the entry, unique in the source.
    pub id: String,
    /// The values to write. Properties left out keep their current value.
    pub properties: Vec<EntryValue>,
}

/// One value of an entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryValue {
    /// Id of the property the value belongs to.
    pub id: String,
    /// A string, number, boolean, null or list of strings, matching the type of the property.
    pub value: Value,
    /// Language of the value. Required for localized properties, `None` for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// The answer to accepted entries. They are processed in the background.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestReceipt {
    /// Identifies the batch in the processing that follows.
    pub correlation_id: String,
    /// How many entries were accepted. A request is accepted as a whole or not at all.
    pub accepted_entry_count: usize,
}

/// An entry as it is stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredEntry {
    /// Identifier of the entry, unique in the source.
    pub id: String,
    /// The values of the entry. A localized property has one value per language.
    pub properties: Vec<StoredValue>,
    /// When the entry last changed, as an RFC 3339 timestamp.
    pub last_updated: String,
}

/// One stored value of an entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredValue {
    /// Id of the property the value belongs to.
    pub id: String,
    /// A string, number, boolean or list of strings; `null` when the value was cleared.
    pub value: Value,
    /// Type of the property. `None` when the property has no type, and the value is then the
    /// raw string.
    #[serde(rename = "type")]
    pub kind: Option<PropertyType>,
    /// Separator between the items of a list value.
    pub delimiter: Option<String>,
    /// When the value last changed, as an RFC 3339 timestamp.
    pub last_updated: Option<String>,
    /// Language of the value, for a localized property.
    pub language: Option<String>,
}

#[derive(Deserialize)]
struct StoredEntries {
    items: Vec<StoredEntry>,
}

#[derive(Serialize)]
struct PropertyBatch<'a> {
    properties: &'a [NamedProperty],
}

#[derive(Deserialize)]
struct Properties {
    items: Vec<SourceProperty>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FolderName<'a> {
    display_name: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FolderParent<'a> {
    parent_id: &'a str,
}

#[derive(Serialize)]
struct Ingest<'a> {
    entries: &'a [SourceEntry],
}

#[derive(Serialize)]
struct Removal<'a> {
    entries: Vec<RemovedEntry<'a>>,
}

#[derive(Serialize)]
struct RemovedEntry<'a> {
    id: &'a str,
    delete: bool,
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

    /// Deletes a source. Its entries are cleaned up in the background, and its id stays taken
    /// until that is done. Fails with status 409 while a card definition uses the source.
    pub async fn delete_source(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "sources", id]))
            .await
            .map(|_| ())
    }

    /// Removes every entry of a source in the background. The source, its properties and its
    /// folders stay, and the source has the status [`SourceStatus::Purging`] until it is done.
    /// Fails with status 409 while an earlier purge is running.
    pub async fn purge_source(&self, id: &str) -> Result<Source, Error> {
        self.json(self.request(Method::POST, &["v1", "sources", id, "purge"]))
            .await
    }

    /// Creates or changes several properties of a source at once. One property that is not
    /// valid refuses them all. Properties that are not named stay as they are.
    pub async fn upsert_source_properties(
        &self,
        source_id: &str,
        properties: &[NamedProperty],
    ) -> Result<Vec<SourceProperty>, Error> {
        let segments = ["v1", "sources", source_id, "properties"];
        self.json::<Properties>(
            self.request(Method::PATCH, &segments)
                .json(&PropertyBatch { properties }),
        )
        .await
        .map(|properties| properties.items)
    }

    /// Deletes several properties of a source, at least one. Their values are removed in the
    /// background. Ids that do not exist are ignored.
    pub async fn delete_source_properties(
        &self,
        source_id: &str,
        property_ids: &[String],
    ) -> Result<(), Error> {
        let ids: Vec<(&str, &str)> = property_ids.iter().map(|id| ("id", id.as_str())).collect();
        let segments = ["v1", "sources", source_id, "properties"];
        self.send(self.request(Method::DELETE, &segments).query(&ids))
            .await
            .map(|_| ())
    }

    /// Creates a folder in a source. Fails with status 409 when its path is taken.
    pub async fn create_source_folder(
        &self,
        source_id: &str,
        folder: &NewFolder,
    ) -> Result<SourceFolder, Error> {
        let segments = ["v1", "sources", source_id, "folders"];
        self.json(self.request(Method::POST, &segments).json(folder))
            .await
    }

    /// Changes the display name of a folder. Its path stays as it is.
    pub async fn rename_source_folder(
        &self,
        source_id: &str,
        folder_id: &str,
        display_name: &str,
    ) -> Result<SourceFolder, Error> {
        let segments = ["v1", "sources", source_id, "folders", folder_id];
        self.json(
            self.request(Method::PATCH, &segments)
                .json(&FolderName { display_name }),
        )
        .await
    }

    /// Moves a folder, with everything in it, into another folder of the same source. The
    /// entries in it get their new paths in the background.
    pub async fn move_source_folder(
        &self,
        source_id: &str,
        folder_id: &str,
        parent_id: &str,
    ) -> Result<SourceFolder, Error> {
        let segments = ["v1", "sources", source_id, "folders", folder_id, "move"];
        self.json(
            self.request(Method::POST, &segments)
                .json(&FolderParent { parent_id }),
        )
        .await
    }

    /// Deletes a folder with the folders in it and the entries they hold.
    pub async fn delete_source_folder(
        &self,
        source_id: &str,
        folder_id: &str,
    ) -> Result<(), Error> {
        let segments = ["v1", "sources", source_id, "folders", folder_id];
        self.send(self.request(Method::DELETE, &segments))
            .await
            .map(|_| ())
    }

    /// Creates the property `property_id` of a source, or changes it when it exists.
    pub async fn upsert_source_property(
        &self,
        source_id: &str,
        property_id: &str,
        definition: &PropertyDefinition,
    ) -> Result<SourceProperty, Error> {
        let segments = ["v1", "sources", source_id, "properties", property_id];
        self.json(self.request(Method::PUT, &segments).json(definition))
            .await
    }

    /// Writes entries to a source: new ones are created, existing ones get the values given.
    ///
    /// Values are checked against the property types before anything is accepted. The
    /// organization has a ceiling on entries per request; split larger sets into several calls.
    pub async fn ingest_source_entries(
        &self,
        source_id: &str,
        entries: &[SourceEntry],
    ) -> Result<IngestReceipt, Error> {
        self.json(
            self.request(Method::POST, &["v1", "sources", source_id])
                .json(&Ingest { entries }),
        )
        .await
    }

    /// Deletes entries of a source by id. Ids that do not exist are ignored.
    pub async fn delete_source_entries(
        &self,
        source_id: &str,
        entry_ids: &[String],
    ) -> Result<IngestReceipt, Error> {
        let entries = entry_ids
            .iter()
            .map(|id| RemovedEntry { id, delete: true })
            .collect();
        self.json(
            self.request(Method::POST, &["v1", "sources", source_id])
                .json(&Removal { entries }),
        )
        .await
    }

    /// Reads entries of a source by id, 1 to 100 of them, in the order asked for. Ids that do
    /// not exist are left out. What was ingested a moment ago may not be there yet.
    pub async fn source_entries(
        &self,
        source_id: &str,
        entry_ids: &[String],
    ) -> Result<Vec<StoredEntry>, Error> {
        let ids: Vec<(&str, &str)> = entry_ids.iter().map(|id| ("id", id.as_str())).collect();
        let request = self
            .request(Method::GET, &["v1", "sources", source_id, "entries"])
            .query(&ids);
        self.json::<StoredEntries>(request)
            .await
            .map(|entries| entries.items)
    }

    /// Reads one property of a source.
    pub async fn source_property(
        &self,
        source_id: &str,
        property_id: &str,
    ) -> Result<SourceProperty, Error> {
        let segments = ["v1", "sources", source_id, "properties", property_id];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Deletes a property of a source. Its values are removed in the background.
    pub async fn delete_source_property(
        &self,
        source_id: &str,
        property_id: &str,
    ) -> Result<(), Error> {
        let segments = ["v1", "sources", source_id, "properties", property_id];
        self.send(self.request(Method::DELETE, &segments))
            .await
            .map(|_| ())
    }

    /// Lists the folders of a source ordered by path, root included, at most `max` of them.
    /// With `parent_id`, only the folders directly inside that folder.
    pub async fn list_source_folders(
        &self,
        id: &str,
        parent_id: Option<&str>,
        max: usize,
    ) -> Result<Vec<SourceFolder>, Error> {
        let filter = FolderFilter { parent_id };
        self.pages(&["v1", "sources", id, "folders"], &filter, max)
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

impl fmt::Display for PropertyType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            PropertyType::Text => "Text",
            PropertyType::LocalizedText => "LocalizedText",
            PropertyType::List => "List",
            PropertyType::LocalizedList => "LocalizedList",
            PropertyType::Boolean => "Boolean",
            PropertyType::Timestamp => "Timestamp",
            PropertyType::Integer => "Integer",
            PropertyType::Decimal => "Decimal",
            PropertyType::Wildcard => "Wildcard",
            PropertyType::Unknown => "Unknown",
        })
    }
}
