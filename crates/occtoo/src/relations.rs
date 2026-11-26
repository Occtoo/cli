use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Client, Error};

/// Whether the links between the cards of a relation definition are built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelationStatus {
    /// Just created: the links are being built.
    Initializing,
    /// Its match was changed: the links are being built again.
    Updating,
    /// The links are built. Only now can the match be changed.
    Active,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// The card property on each side whose values link the cards: a source card is related to the
/// target cards whose value matches its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelationMatch {
    /// Card property of the source card definition, or `id` for the id of the card.
    pub source_property: String,
    /// Card property of the target card definition, or `id` for the id of the card.
    pub target_property: String,
}

/// A relation definition: links the cards of two card definitions, a source and a target.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationDefinition {
    /// Identifier, unique in the organization.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// Labels to group relation definitions by.
    pub tags: Vec<String>,
    /// The source card definition.
    pub source_card_id: String,
    /// The target card definition.
    pub target_card_id: String,
    /// The card properties whose values link a source card to its target cards.
    #[serde(rename = "match")]
    pub matching: RelationMatch,
    /// Label of the relation on the source side, for example `Variants`.
    pub source_display_name: Option<String>,
    /// Label of the relation on the target side, for example `Variant of`.
    pub target_display_name: Option<String>,
    /// How the target cards of a source card are ordered, as a JSON document.
    pub order: Option<Value>,
    /// Whether the links between cards are built.
    pub status: RelationStatus,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// A relation definition to create, between two active card definitions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewRelationDefinition {
    /// Identifier: a lowercase letter, then letters and digits. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The source card definition. Cannot be changed later.
    pub source_card_id: String,
    /// The target card definition. Cannot be changed later.
    pub target_card_id: String,
    /// The card properties whose values link a source card to its target cards.
    #[serde(rename = "match")]
    pub matching: RelationMatch,
    /// Free-text description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Labels to group relation definitions by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Label of the relation on the source side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_display_name: Option<String>,
    /// Label of the relation on the target side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_display_name: Option<String>,
    /// How the target cards of a source card are ordered, as a JSON document the API checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Value>,
}

/// Changes to a relation definition. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelationChanges {
    /// New display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New description. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New labels, replacing the current ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// New match. Only while the status is [`RelationStatus::Active`]; the links are built
    /// again.
    #[serde(rename = "match", default, skip_serializing_if = "Option::is_none")]
    pub matching: Option<RelationMatch>,
    /// New label on the source side. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_display_name: Option<String>,
    /// New label on the target side. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_display_name: Option<String>,
    /// New order of the target cards of a source card, as a JSON document the API checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Value>,
}

/// Which relation definitions to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationFilter {
    /// Keep relation definitions whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Keep relation definitions whose source is this card definition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_card_id: Option<String>,
    /// Keep relation definitions whose target is this card definition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_card_id: Option<String>,
    /// Keep relation definitions with this status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RelationStatus>,
}

impl Client {
    /// Lists the relation definitions that match `filter`, at most `max` of them.
    pub async fn list_relation_definitions(
        &self,
        filter: &RelationFilter,
        max: usize,
    ) -> Result<Vec<RelationDefinition>, Error> {
        self.pages(&["v1", "relation-definitions"], filter, max)
            .await
    }

    /// Reads one relation definition.
    pub async fn relation_definition(&self, id: &str) -> Result<RelationDefinition, Error> {
        self.json(self.request(Method::GET, &["v1", "relation-definitions", id]))
            .await
    }

    /// Creates a relation definition. The links between cards are built in the background: the
    /// status is [`RelationStatus::Initializing`] until that is done.
    pub async fn create_relation_definition(
        &self,
        relation: &NewRelationDefinition,
    ) -> Result<RelationDefinition, Error> {
        self.json(
            self.request(Method::POST, &["v1", "relation-definitions"])
                .json(relation),
        )
        .await
    }

    /// Changes a relation definition. A new match builds the links between cards again.
    pub async fn update_relation_definition(
        &self,
        id: &str,
        changes: &RelationChanges,
    ) -> Result<RelationDefinition, Error> {
        self.json(
            self.request(Method::PATCH, &["v1", "relation-definitions", id])
                .json(changes),
        )
        .await
    }

    /// Deletes a relation definition for good. Fails with status 409 while a destination
    /// endpoint or a segment uses it.
    pub async fn delete_relation_definition(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "relation-definitions", id]))
            .await
            .map(|_| ())
    }
}
