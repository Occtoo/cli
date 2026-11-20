use std::collections::BTreeMap;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Client, Error};

/// A list of values that the organization maintains, to tag content with.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedTag {
    /// Identifier of the managed tag.
    pub id: String,
    /// Display name.
    pub display_name: String,
    /// Whether its values are plain or translated. Cannot be changed later.
    #[serde(rename = "type")]
    pub kind: ManagedTagType,
    /// The managed tag its values can be children of.
    pub parent_id: Option<String>,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub last_modified_at: String,
}

/// What the values of a managed tag hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManagedTagType {
    /// One text per value.
    Text,
    /// One text per language per value.
    LocalizedText,
    /// A type this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Which managed tags to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedTagFilter {
    /// Keep managed tags whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Keep managed tags of this type.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<ManagedTagType>,
    /// Keep the children of this managed tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// A managed tag to create.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewManagedTag {
    /// Display name.
    pub display_name: String,
    /// Whether its values are plain or translated.
    #[serde(rename = "type")]
    pub kind: ManagedTagType,
    /// The managed tag its values can be children of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// The name and parent of a managed tag. Replaces what is there.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedTagSettings {
    /// Display name.
    pub display_name: String,
    /// The parent managed tag. `None` removes it. Removing or changing the parent clears the
    /// parent of every value.
    pub parent_id: Option<String>,
}

/// One value of a managed tag.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedTagValue {
    /// Identifier of the value, unique in its managed tag. Cannot be changed later.
    pub key: String,
    /// The text of a `Text` tag, or an object of language to text for a `LocalizedText` tag.
    pub value: Value,
    /// Position among the values. Lower comes first.
    pub order: f64,
    /// Key of the value this one is a child of. A value of this same managed tag.
    pub parent_key: Option<String>,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub last_modified_at: Option<String>,
}

/// The text of a managed tag value, in the form that matches the type of its tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TagText {
    /// The text of a value of a `Text` tag.
    SingleValue(String),
    /// The text per language of a value of a `LocalizedText` tag.
    LocalizedValue(BTreeMap<String, String>),
}

/// Which values of a managed tag to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedTagValueFilter {
    /// Keep values whose key contains this text. Case matters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Keep the children of the value with this key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<String>,
}

/// A managed tag value to create.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewManagedTagValue {
    /// Identifier of the value, unique in its managed tag.
    pub key: String,
    /// The text.
    pub value: TagText,
    /// Position among the values. The API picks one when this is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    /// Key of the value this one is a child of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<String>,
}

/// Everything about a managed tag value that can be changed. Replaces what is there.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedTagValueSettings {
    /// The text.
    pub value: TagText,
    /// Position among the values.
    pub order: f64,
    /// Key of the value this one is a child of. `None` removes the parent.
    pub parent_key: Option<String>,
}

impl Client {
    /// Lists the managed tags that match `filter`, at most `max` of them.
    pub async fn list_managed_tags(
        &self,
        filter: &ManagedTagFilter,
        max: usize,
    ) -> Result<Vec<ManagedTag>, Error> {
        self.pages(&["v1", "managed-tags"], filter, max).await
    }

    /// Reads one managed tag.
    pub async fn managed_tag(&self, id: &str) -> Result<ManagedTag, Error> {
        self.json(self.request(Method::GET, &["v1", "managed-tags", id]))
            .await
    }

    /// Creates a managed tag.
    pub async fn create_managed_tag(&self, tag: &NewManagedTag) -> Result<ManagedTag, Error> {
        self.json(
            self.request(Method::POST, &["v1", "managed-tags"])
                .json(tag),
        )
        .await
    }

    /// Replaces the name and parent of a managed tag.
    pub async fn replace_managed_tag(
        &self,
        id: &str,
        settings: &ManagedTagSettings,
    ) -> Result<ManagedTag, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "managed-tags", id])
                .json(settings),
        )
        .await
    }

    /// Deletes a managed tag and its values. Fails with status 409 while a card uses it.
    pub async fn delete_managed_tag(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "managed-tags", id]))
            .await
            .map(|_| ())
    }

    /// Lists the values of a managed tag that match `filter`, at most `max` of them.
    pub async fn list_managed_tag_values(
        &self,
        tag_id: &str,
        filter: &ManagedTagValueFilter,
        max: usize,
    ) -> Result<Vec<ManagedTagValue>, Error> {
        self.pages(&["v1", "managed-tags", tag_id, "values"], filter, max)
            .await
    }

    /// Reads one value of a managed tag.
    pub async fn managed_tag_value(
        &self,
        tag_id: &str,
        key: &str,
    ) -> Result<ManagedTagValue, Error> {
        self.json(self.request(Method::GET, &["v1", "managed-tags", tag_id, "values", key]))
            .await
    }

    /// Adds a value to a managed tag. Fails with status 409 when the key is taken.
    pub async fn create_managed_tag_value(
        &self,
        tag_id: &str,
        value: &NewManagedTagValue,
    ) -> Result<ManagedTagValue, Error> {
        self.json(
            self.request(Method::POST, &["v1", "managed-tags", tag_id, "values"])
                .json(value),
        )
        .await
    }

    /// Replaces the text, order and parent of a managed tag value.
    pub async fn replace_managed_tag_value(
        &self,
        tag_id: &str,
        key: &str,
        settings: &ManagedTagValueSettings,
    ) -> Result<ManagedTagValue, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "managed-tags", tag_id, "values", key])
                .json(settings),
        )
        .await
    }

    /// Deletes a value of a managed tag. Values that had it as parent lose their parent.
    pub async fn delete_managed_tag_value(&self, tag_id: &str, key: &str) -> Result<(), Error> {
        self.send(self.request(
            Method::DELETE,
            &["v1", "managed-tags", tag_id, "values", key],
        ))
        .await
        .map(|_| ())
    }
}
