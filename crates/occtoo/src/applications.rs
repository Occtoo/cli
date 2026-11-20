use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::{Client, Error};

/// A machine client of the organization: a client id and secret, and what they may reach.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Application {
    /// Identifier of the application.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// The client id the application signs in with.
    pub client_id: String,
    /// Labels to find the application by.
    pub tags: Vec<String>,
    /// Permissions the application has, as keys of [`GrantType::Scope`] access options.
    pub scope_keys: Vec<String>,
    /// Resources the application may reach, as keys of [`GrantType::Resource`] access options.
    pub resource_selectors: Vec<String>,
    /// APIs the application may call, as keys of [`GrantType::Api`] access options.
    pub api_selectors: Vec<String>,
    /// Token audiences that follow from the selected APIs.
    pub audiences: Vec<String>,
    /// Version of the application. Sent back when replacing it, so a concurrent change is noticed.
    pub etag: u32,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub last_modified_at: String,
}

/// Which applications to list. An empty filter lists all of them.
#[derive(Debug, Default)]
pub struct ApplicationFilter {
    /// Keep applications whose name contains this text, ignoring case.
    pub name: Option<String>,
    /// Keep applications that carry every one of these tags. Case matters.
    pub tags: Vec<String>,
}

/// An application to create.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewApplication {
    /// Display name.
    pub name: String,
    /// Free-text description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Labels to find the application by.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Keys of the [`GrantType::Scope`] access options to grant.
    #[serde(default)]
    pub scope_keys: Vec<String>,
    /// Keys of the [`GrantType::Resource`] access options to grant.
    #[serde(default)]
    pub resource_selectors: Vec<String>,
    /// Keys of the [`GrantType::Api`] access options to grant.
    #[serde(default)]
    pub api_selectors: Vec<String>,
}

/// Everything about an application that can be changed. Replaces what is there: a list left
/// empty removes that access.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationSettings {
    /// Display name.
    pub name: String,
    /// [`Application::etag`] of the version these settings were based on.
    pub etag: u32,
    /// Free-text description. `None` removes it.
    pub description: Option<String>,
    /// Labels to find the application by.
    pub tags: Vec<String>,
    /// Keys of the [`GrantType::Scope`] access options to grant.
    pub scope_keys: Vec<String>,
    /// Keys of the [`GrantType::Resource`] access options to grant.
    pub resource_selectors: Vec<String>,
    /// Keys of the [`GrantType::Api`] access options to grant.
    pub api_selectors: Vec<String>,
}

/// A new application together with its client secret. The secret is returned this once only.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedApplication {
    /// The application.
    pub application: Application,
    /// The secret the application signs in with.
    pub client_secret: String,
}

/// Something an application can be given access to, or a group of such things.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessOption {
    /// The key to grant it by.
    pub key: String,
    /// What kind of access it is, which decides the list its key goes into.
    pub grant_type: GrantType,
    /// Display name.
    pub label: String,
    /// What the access allows.
    pub description: Option<String>,
    /// The resource it gives access to, for [`GrantType::Resource`].
    pub resource_id: Option<String>,
    /// The token audience it adds, for [`GrantType::Api`].
    pub audience: Option<String>,
    /// The options inside a group.
    pub children: Vec<AccessOption>,
}

/// The kind of an [`AccessOption`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrantType {
    /// Not grantable itself: holds other options.
    Group,
    /// A permission. Its key goes into `scope_keys`.
    Scope,
    /// A resource, such as one source. Its key goes into `resource_selectors`.
    Resource,
    /// An API. Its key goes into `api_selectors`.
    Api,
    /// A kind this version of the library does not know.
    #[serde(other)]
    Unknown,
}

impl Client {
    /// Lists the applications that match `filter`, at most `max` of them.
    pub async fn list_applications(
        &self,
        filter: &ApplicationFilter,
        max: usize,
    ) -> Result<Vec<Application>, Error> {
        let name = filter.name.iter().map(|name| ("name", name.as_str()));
        let tags = filter.tags.iter().map(|tag| ("tags", tag.as_str()));
        let query: Vec<(&str, &str)> = name.chain(tags).collect();
        self.pages(&["v1", "applications"], &query, max).await
    }

    /// Reads one application.
    pub async fn application(&self, id: &str) -> Result<Application, Error> {
        self.json(self.request(Method::GET, &["v1", "applications", id]))
            .await
    }

    /// Creates an application. The answer holds its client secret, which cannot be read again.
    pub async fn create_application(
        &self,
        application: &NewApplication,
    ) -> Result<CreatedApplication, Error> {
        self.json(
            self.request(Method::POST, &["v1", "applications"])
                .json(application),
        )
        .await
    }

    /// Replaces the name, description, tags and access of an application. Fails with status 409
    /// when the application changed after `settings.etag` was read.
    pub async fn replace_application(
        &self,
        id: &str,
        settings: &ApplicationSettings,
    ) -> Result<Application, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "applications", id])
                .json(settings),
        )
        .await
    }

    /// Deletes an application. Its client id and secret stop working.
    pub async fn delete_application(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "applications", id]))
            .await
            .map(|_| ())
    }

    /// Lists everything an application can be given access to, as a tree of groups.
    pub async fn application_access_options(&self) -> Result<Vec<AccessOption>, Error> {
        self.json(self.request(Method::GET, &["v1", "applications", "access-catalog"]))
            .await
    }
}
