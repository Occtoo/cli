use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cards::CardEntrySort;
use crate::client::{NoFilter, if_match};
use crate::{Client, Error};

/// A destination: a named API that publishes card entries through its versions and endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Destination {
    /// Identifier, part of the address of the API it publishes.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// Labels to group destinations by.
    pub tags: Vec<String>,
    /// Version of the destination. Changing it takes the value from the latest read, and
    /// fails with status 412 when the destination changed since.
    pub etag: u32,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// Which destinations to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
pub struct DestinationFilter {
    /// Keep destinations whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A destination to create. It starts without versions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDestination {
    /// Identifier: 3 to 50 letters and digits. Cannot be changed later.
    pub id: String,
    /// Display name, 3 to 50 characters.
    pub name: String,
    /// Free-text description, up to 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Labels to group destinations by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

/// Changes to a destination. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DestinationChanges {
    /// New display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New description. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New labels, replacing the current ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

/// Where a version of a destination is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VersionState {
    /// Created and never published: its API does not answer yet.
    New,
    /// A publish is running.
    PreviewPublishStarted,
    /// No longer used.
    Preview,
    /// No longer used.
    PublishStarted,
    /// Live: its API serves the data of the version.
    Published,
    /// Being deleted.
    DeleteStarted,
    /// Deleted.
    Deleted,
    /// Stopped: its API answers, but data changes no longer reach it.
    Stopped,
    /// The last publish did not finish.
    PublishFailed,
    /// A publish of the version or of its changes is running.
    Updating,
    /// Its API answers while its data is still loading.
    Operational,
    /// The published data is being rebuilt.
    Restarting,
    /// A state this version of the library does not know.
    #[serde(other)]
    Unknown,
}

impl VersionState {
    /// Whether work on the version is still going on, so that the state will change by itself.
    pub fn is_in_progress(self) -> bool {
        matches!(
            self,
            VersionState::PreviewPublishStarted
                | VersionState::PublishStarted
                | VersionState::DeleteStarted
                | VersionState::Updating
                | VersionState::Operational
                | VersionState::Restarting
        )
    }
}

/// How the callers of the API of a version identify themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VersionAccess {
    /// Callers send an access token of one of the applications of the version, or an API key.
    Protected,
    /// Callers need no credentials.
    AllowAnonymous,
    /// A setting this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// One language a version of a destination serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VersionLanguage {
    /// The language code callers of the published API send.
    pub language: String,
    /// The language of the card data that is served for it.
    pub source_language: String,
}

/// One version of the API of a destination, with its access and language settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationVersion {
    /// The version number, counted from 1. Part of the address of the published API.
    pub version: u32,
    /// The identifier access tokens for a protected version are issued for.
    pub id: String,
    /// Where the version is in its life.
    pub state: VersionState,
    /// Grows each time the published content of the version changes.
    pub revision: i64,
    /// How callers of the published API identify themselves.
    pub authentication: VersionAccess,
    /// Origins browsers may call the published API from. `*` allows any.
    pub allowed_origins: Vec<String>,
    /// The languages the published API serves.
    pub languages: Vec<VersionLanguage>,
    /// The language used when a caller names none.
    pub default_language: String,
    /// Free-text description of the version.
    pub description: Option<String>,
    /// Why the version is stopped. Empty unless it is.
    pub stop_reason: Vec<String>,
    /// Version of this resource, see [`Destination::etag`].
    pub etag: u32,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// The settings of the first version of a destination. A later version copies the latest one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FirstVersion {
    /// How callers of the published API identify themselves. Cannot be changed later.
    pub authentication: VersionAccess,
    /// The languages the published API serves.
    pub languages: Vec<VersionLanguage>,
    /// One of the language codes in `languages`.
    pub default_language: String,
    /// Origins browsers may call the published API from. Any origin when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_origins: Option<Vec<String>>,
    /// Free-text description of the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Changes to a version of a destination. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VersionChanges {
    /// New languages, replacing the current ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<VersionLanguage>>,
    /// New default language, one of the language codes of the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_language: Option<String>,
    /// New origins browsers may call the published API from, replacing the current ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_origins: Option<Vec<String>>,
    /// New description. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// How far the latest publish of a version of a destination is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Publication {
    /// `NeverStarted` before the first publish, then `Running`, `Completed` or `Failed`.
    pub status: String,
    /// When the publish started, as an RFC 3339 timestamp.
    pub started_at: Option<String>,
    /// When the publish last moved on, as an RFC 3339 timestamp.
    pub updated_at: Option<String>,
    /// The steps of the publish, in the order they ran.
    pub steps: Vec<PublicationStep>,
}

/// One step of a publish.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicationStep {
    /// What the step works on: `Configuration`, `Infrastructure`, `Content` or `Delete`.
    #[serde(rename = "type")]
    pub kind: String,
    /// What the step does.
    pub title: String,
    /// `Running`, `Completed` or `Failed`.
    pub status: String,
    /// How many times the step has run, counted from 1.
    pub attempt: u32,
    /// When the step last changed, as an RFC 3339 timestamp.
    pub timestamp: String,
}

/// An endpoint of a version of a destination: one route of the published API and what it
/// returns.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationEndpoint {
    /// Identifier, part of the address of the published API.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// What the published endpoint returns.
    pub content: EndpointContent,
    /// Changed content that waits for the next publish. `None` when nothing waits.
    pub pending_content: Option<EndpointContent>,
    /// Version of the endpoint, see [`Destination::etag`].
    pub etag: u32,
}

/// What an endpoint returns for the entries of one card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndpointContent {
    /// The card definition whose entries are returned.
    pub card_id: String,
    /// The card properties returned for each entry.
    pub properties: Vec<EndpointProperty>,
    /// Limits the entries by segments of the card, as a JSON document with `include` and
    /// `exclude`. Every entry when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<Value>,
    /// Related entries returned inside each entry, as JSON documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Value>>,
}

/// A card property an endpoint returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointProperty {
    /// Id of the card property.
    pub id: String,
    /// The name the property has in the published API. Its id when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Set to offer the property as a facet in the published API, as a JSON document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facet: Option<Value>,
}

/// An endpoint to add to a version of a destination.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewEndpoint {
    /// Identifier: 3 to 50 letters and digits. Cannot be changed later.
    pub id: String,
    /// Display name, 3 to 50 characters.
    pub name: String,
    /// What the endpoint returns.
    pub content: EndpointContent,
    /// Free-text description, up to 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Changes to an endpoint. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointChanges {
    /// New display name. Fixed once the version is published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New description. Fixed once the version is published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Replaces everything the endpoint returns. On a published version it waits for the next
    /// publish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<EndpointContent>,
}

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
    /// Lists the destinations that match `filter`, at most `max` of them.
    pub async fn list_destinations(
        &self,
        filter: &DestinationFilter,
        max: usize,
    ) -> Result<Vec<Destination>, Error> {
        self.pages(&["v1", "destinations"], filter, max).await
    }

    /// Reads one destination.
    pub async fn destination(&self, id: &str) -> Result<Destination, Error> {
        self.json(self.request(Method::GET, &["v1", "destinations", id]))
            .await
    }

    /// Creates a destination without versions. Fails with status 409 when the id is taken.
    pub async fn create_destination(
        &self,
        destination: &NewDestination,
    ) -> Result<Destination, Error> {
        self.json(
            self.request(Method::POST, &["v1", "destinations"])
                .json(destination),
        )
        .await
    }

    /// Changes a destination. `etag` is the [`Destination::etag`] of the latest read.
    pub async fn update_destination(
        &self,
        id: &str,
        etag: u32,
        changes: &DestinationChanges,
    ) -> Result<Destination, Error> {
        self.json(
            self.request(Method::PATCH, &["v1", "destinations", id])
                .header("If-Match", if_match(etag))
                .json(changes),
        )
        .await
    }

    /// Deletes a destination for good. Fails with status 409 while it has a version that is
    /// not fully deleted.
    pub async fn delete_destination(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "destinations", id]))
            .await
            .map(|_| ())
    }

    /// Lists the versions of a destination by version number, at most `max` of them.
    pub async fn list_destination_versions(
        &self,
        destination_id: &str,
        max: usize,
    ) -> Result<Vec<DestinationVersion>, Error> {
        let segments = ["v1", "destinations", destination_id, "versions"];
        self.pages(&segments, &NoFilter {}, max).await
    }

    /// Reads one version of a destination.
    pub async fn destination_version(
        &self,
        destination_id: &str,
        version: u32,
    ) -> Result<DestinationVersion, Error> {
        let version = version.to_string();
        let segments = ["v1", "destinations", destination_id, "versions", &version];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Creates a version of a destination. The first one takes `settings`; a later one takes
    /// `None` and is a copy of the latest version with its endpoints, which has to be published.
    pub async fn create_destination_version(
        &self,
        destination_id: &str,
        settings: Option<&FirstVersion>,
    ) -> Result<DestinationVersion, Error> {
        let segments = ["v1", "destinations", destination_id, "versions"];
        let request = self.request(Method::POST, &segments);
        self.json(match settings {
            Some(settings) => request.json(settings),
            None => request,
        })
        .await
    }

    /// Changes a version of a destination. `etag` is the [`DestinationVersion::etag`] of the
    /// latest read.
    pub async fn update_destination_version(
        &self,
        destination_id: &str,
        version: u32,
        etag: u32,
        changes: &VersionChanges,
    ) -> Result<DestinationVersion, Error> {
        let version = version.to_string();
        let segments = ["v1", "destinations", destination_id, "versions", &version];
        self.json(
            self.request(Method::PATCH, &segments)
                .header("If-Match", if_match(etag))
                .json(changes),
        )
        .await
    }

    /// Starts deleting a version of a destination and what it published. The version has the
    /// state [`VersionState::DeleteStarted`] until it is gone.
    pub async fn delete_destination_version(
        &self,
        destination_id: &str,
        version: u32,
        etag: u32,
    ) -> Result<(), Error> {
        let version = version.to_string();
        let segments = ["v1", "destinations", destination_id, "versions", &version];
        self.send(
            self.request(Method::DELETE, &segments)
                .header("If-Match", if_match(etag)),
        )
        .await
        .map(|_| ())
    }

    /// Publishes a new version of a destination, or the pending endpoint content of a
    /// published one. The publish runs in the background: follow it with
    /// [`Client::latest_publication`] or read the version until it is
    /// [`VersionState::Published`]. Fails with status 409 when the version has no endpoint or
    /// a publish already runs.
    pub async fn publish_destination_version(
        &self,
        destination_id: &str,
        version: u32,
    ) -> Result<DestinationVersion, Error> {
        let version = version.to_string();
        let segments = [
            "v1",
            "destinations",
            destination_id,
            "versions",
            &version,
            "publications",
        ];
        self.json(self.request(Method::POST, &segments)).await
    }

    /// Reads how far the latest publish of a version of a destination is.
    pub async fn latest_publication(
        &self,
        destination_id: &str,
        version: u32,
    ) -> Result<Publication, Error> {
        let version = version.to_string();
        let segments = [
            "v1",
            "destinations",
            destination_id,
            "versions",
            &version,
            "publications",
            "latest",
        ];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Lists the endpoints of a version of a destination with their content, at most `max`.
    pub async fn list_destination_endpoints(
        &self,
        destination_id: &str,
        version: u32,
        max: usize,
    ) -> Result<Vec<DestinationEndpoint>, Error> {
        let version = version.to_string();
        let segments = [
            "v1",
            "destinations",
            destination_id,
            "versions",
            &version,
            "endpoints",
        ];
        self.pages(&segments, &NoFilter {}, max).await
    }

    /// Reads one endpoint of a version of a destination.
    pub async fn destination_endpoint(
        &self,
        destination_id: &str,
        version: u32,
        endpoint: &str,
    ) -> Result<DestinationEndpoint, Error> {
        let version = version.to_string();
        self.json(self.request(
            Method::GET,
            &endpoint_path(destination_id, &version, endpoint),
        ))
        .await
    }

    /// Adds an endpoint to a version of a destination. On a published version this starts a
    /// publish of the new endpoint.
    pub async fn create_destination_endpoint(
        &self,
        destination_id: &str,
        version: u32,
        endpoint: &NewEndpoint,
    ) -> Result<DestinationEndpoint, Error> {
        let version = version.to_string();
        let segments = [
            "v1",
            "destinations",
            destination_id,
            "versions",
            &version,
            "endpoints",
        ];
        self.json(self.request(Method::POST, &segments).json(endpoint))
            .await
    }

    /// Changes an endpoint. `etag` is the [`DestinationEndpoint::etag`] of the latest read. On
    /// a published version new content waits as pending content for the next publish.
    pub async fn update_destination_endpoint(
        &self,
        destination_id: &str,
        version: u32,
        endpoint: &str,
        etag: u32,
        changes: &EndpointChanges,
    ) -> Result<DestinationEndpoint, Error> {
        let version = version.to_string();
        self.json(
            self.request(
                Method::PATCH,
                &endpoint_path(destination_id, &version, endpoint),
            )
            .header("If-Match", if_match(etag))
            .json(changes),
        )
        .await
    }

    /// Deletes an endpoint. Fails with status 409 while the version is being published, or
    /// when it is the last endpoint of a published version.
    pub async fn delete_destination_endpoint(
        &self,
        destination_id: &str,
        version: u32,
        endpoint: &str,
    ) -> Result<(), Error> {
        let version = version.to_string();
        self.send(self.request(
            Method::DELETE,
            &endpoint_path(destination_id, &version, endpoint),
        ))
        .await
        .map(|_| ())
    }

    /// Drops the content of an endpoint that waits for the next publish. The published content
    /// stays.
    pub async fn discard_pending_endpoint_content(
        &self,
        destination_id: &str,
        version: u32,
        endpoint: &str,
    ) -> Result<(), Error> {
        let version = version.to_string();
        let segments = [
            "v1",
            "destinations",
            destination_id,
            "versions",
            &version,
            "endpoints",
            endpoint,
            "pending-content",
        ];
        self.send(self.request(Method::DELETE, &segments))
            .await
            .map(|_| ())
    }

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

/// The path of one endpoint of one version of a destination.
fn endpoint_path<'a>(destination_id: &'a str, version: &'a str, endpoint: &'a str) -> [&'a str; 7] {
    [
        "v1",
        "destinations",
        destination_id,
        "versions",
        version,
        "endpoints",
        endpoint,
    ]
}
