use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Client, Error};

/// How a segment gets its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentType {
    /// Selects entries by a filter and keeps following them as they change.
    Query,
    /// Holds the entries that are listed by id.
    Fixed,
    /// A type this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Where a segment stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentStatus {
    /// Its entries are being tagged in the background.
    Initializing,
    /// In use.
    Active,
    /// Waiting for its start time.
    Scheduled,
    /// Taken out of use.
    Archived,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// A segment: a named selection of the entries of a card.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    /// Identifier, unique in the card.
    pub id: String,
    /// The group the segment is in. A `segment` search predicate names it next to the id.
    pub segment_definition_id: String,
    /// The card the segment belongs to.
    pub card_id: String,
    /// How it gets its entries.
    #[serde(rename = "type")]
    pub kind: SegmentType,
    /// Where it stands.
    pub status: SegmentStatus,
    /// Display name.
    pub name: String,
    /// Free-text description.
    pub description: Option<String>,
    /// The language its filter compares localized values in.
    pub language: String,
    /// Address of an image for the segment.
    pub image: Option<String>,
    /// Labels to find the segment by.
    pub tags: Vec<String>,
    /// The entries it selects, as a search predicate. It can differ in form from what was
    /// sent, never in meaning.
    #[serde(rename = "where")]
    pub filter: Option<Value>,
    /// When it comes into use, as an RFC 3339 timestamp.
    pub start_time: Option<String>,
    /// When it goes out of use, as an RFC 3339 timestamp.
    pub end_time: Option<String>,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// A segment to create.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewSegment {
    /// Identifier: a lowercase letter, then letters and digits. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The language its filter compares localized values in.
    pub language: String,
    /// The entries it selects, as a search predicate the API checks. A segment takes only a
    /// part of what card entry search does.
    #[serde(rename = "where")]
    pub filter: Value,
    /// How it gets its entries. The API uses `Query` when this is left out.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SegmentType>,
    /// Free-text description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Address of an image for the segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Labels to find the segment by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// When it comes into use: in the future, on the hour, as an RFC 3339 timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    /// When it goes out of use: after the start, on the hour, as an RFC 3339 timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
}

/// Changes to a segment. A field left as `None` stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SegmentChanges {
    /// New display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New language. Changing it tags the entries again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// New filter. Changing it tags the entries again.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    /// New description. An empty string clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New image address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// New labels, replacing the current ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// New start time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    /// New end time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
}

/// Which segments of a card to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
pub struct SegmentFilter {
    /// Keep segments whose name contains this text, ignoring case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Keep segments of this type.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<SegmentType>,
    /// Keep segments with this status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<SegmentStatus>,
}

impl Client {
    /// Lists the segments of a card that match `filter`, at most `max` of them.
    pub async fn list_segments(
        &self,
        card_id: &str,
        filter: &SegmentFilter,
        max: usize,
    ) -> Result<Vec<Segment>, Error> {
        self.pages(
            &["v1", "card-definitions", card_id, "segments"],
            filter,
            max,
        )
        .await
    }

    /// Reads one segment of a card.
    pub async fn segment(&self, card_id: &str, id: &str) -> Result<Segment, Error> {
        let segments = ["v1", "card-definitions", card_id, "segments", id];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Creates a segment in a card. Its entries are tagged in the background: the status is
    /// [`SegmentStatus::Initializing`] until that is done. Fails with status 409 when the card
    /// has a segment with the id.
    pub async fn create_segment(
        &self,
        card_id: &str,
        segment: &NewSegment,
    ) -> Result<Segment, Error> {
        let segments = ["v1", "card-definitions", card_id, "segments"];
        self.json(self.request(Method::POST, &segments).json(segment))
            .await
    }

    /// Changes a segment.
    pub async fn update_segment(
        &self,
        card_id: &str,
        id: &str,
        changes: &SegmentChanges,
    ) -> Result<Segment, Error> {
        let segments = ["v1", "card-definitions", card_id, "segments", id];
        self.json(self.request(Method::PATCH, &segments).json(changes))
            .await
    }

    /// Deletes a segment. Fails with status 409 while endpoint changes for it are pending.
    pub async fn delete_segment(&self, card_id: &str, id: &str) -> Result<(), Error> {
        let segments = ["v1", "card-definitions", card_id, "segments", id];
        self.send(self.request(Method::DELETE, &segments))
            .await
            .map(|_| ())
    }
}
