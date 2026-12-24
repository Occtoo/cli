use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::client::if_match;
use crate::{Client, Error};

/// A selection: a saved description of content that starts from the cards of one card definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    /// Identifier, unique in the organization.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Counts the changes of the content: 1 when created. A new name leaves it as it is.
    pub revision: i32,
    /// What it selects.
    pub content: SelectionContent,
    /// Version of the selection. Replacing or deleting it takes the value from the latest read,
    /// so a change someone else made in between is never overwritten.
    pub etag: u32,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// What a selection selects: the cards of one card definition, some of their properties, and the
/// related cards that come with them.
///
/// A replaced selection takes the whole content, so a field this version of the library does not
/// know is an error rather than something that gets lost on the way back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectionContent {
    /// The card definition. It has to be active.
    pub card_definition_id: String,
    /// The card properties to include. The id of a card is always included and not listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<Vec<String>>,
    /// Limits the cards by segments of the card definition. Every card when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<SelectionSegments>,
    /// The related cards that come with each card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related: Option<Vec<SelectionRelated>>,
}

/// Limits cards by the segments of their card definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionSegments {
    /// Keep the cards that are in at least one of these segments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include: Option<Vec<String>>,
    /// Leave out the cards that are in any of these segments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude: Option<Vec<String>>,
}

/// The cards related to a card through one relation definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectionRelated {
    /// The relation definition to follow.
    pub relation_id: String,
    /// Which way to follow it.
    #[serde(default)]
    pub direction: SelectionDirection,
    /// The name the related cards go under. The id of the relation definition when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether to take only the first related card.
    #[serde(default)]
    pub single: bool,
    /// The properties of the related cards to include.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<Vec<String>>,
    /// How the related cards are ordered. The order of the relation definition when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<SelectionOrder>,
    /// Limits the related cards by segments of their card definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<SelectionSegments>,
    /// The cards related to the related cards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related: Option<Vec<SelectionRelated>>,
}

/// Which way a relation definition is followed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionDirection {
    /// From its source card definition to its target.
    #[default]
    Outbound,
    /// From its target card definition back to its source.
    Inbound,
}

/// How related cards are ordered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionOrder {
    /// The property of the related card to order by, or `id`.
    pub by: String,
    /// Which way to order.
    pub direction: SelectionOrderDirection,
}

/// Which way related cards are ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionOrderDirection {
    /// Smallest first.
    Asc,
    /// Largest first.
    Desc,
}

/// A selection to create.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewSelection {
    /// Identifier: a lowercase letter, then letters and digits. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub name: String,
    /// What it selects.
    pub content: SelectionContent,
}

/// The name and content a selection is replaced with.
#[derive(Debug, Clone, Serialize)]
pub struct SelectionSettings {
    /// Display name.
    pub name: String,
    /// What it selects.
    pub content: SelectionContent,
}

/// Which selections to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
pub struct SelectionFilter {
    /// Keep selections whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Client {
    /// Lists the selections that match `filter`, at most `max` of them.
    pub async fn list_selections(
        &self,
        filter: &SelectionFilter,
        max: usize,
    ) -> Result<Vec<Selection>, Error> {
        self.pages(&["v1", "selections"], filter, max).await
    }

    /// Reads one selection.
    pub async fn selection(&self, id: &str) -> Result<Selection, Error> {
        self.json(self.request(Method::GET, &["v1", "selections", id]))
            .await
    }

    /// Creates a selection. Fails with status 409 when the id is taken.
    pub async fn create_selection(&self, selection: &NewSelection) -> Result<Selection, Error> {
        self.json(
            self.request(Method::POST, &["v1", "selections"])
                .json(selection),
        )
        .await
    }

    /// Replaces the name and the whole content of a selection. `etag` comes from the latest read
    /// of the selection; fails with status 412 when it has changed since.
    pub async fn replace_selection(
        &self,
        id: &str,
        etag: u32,
        settings: &SelectionSettings,
    ) -> Result<Selection, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "selections", id])
                .header("If-Match", if_match(etag))
                .json(settings),
        )
        .await
    }

    /// Deletes a selection for good. `etag` comes from the latest read of the selection; fails
    /// with status 412 when it has changed since.
    pub async fn delete_selection(&self, id: &str, etag: u32) -> Result<(), Error> {
        self.send(
            self.request(Method::DELETE, &["v1", "selections", id])
                .header("If-Match", if_match(etag)),
        )
        .await
        .map(|_| ())
    }
}
