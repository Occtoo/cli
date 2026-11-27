use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::{Method, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::NoFilter;
use crate::{Client, Error};

const SERVICE: &str = "the Occtoo event stream";
/// The server sends a heartbeat every 15 seconds; three missed ones mean the connection is dead.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);

/// Something that happened in the organization, as a structured CloudEvent 1.0 document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    /// CloudEvents version, `1.0`.
    pub specversion: String,
    /// Identifier of the event.
    pub id: String,
    /// What happened, for example `source.updated`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The service that produced the event.
    pub source: String,
    /// What the event is about.
    pub subject: String,
    /// When it happened, as an RFC 3339 timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// Media type of `data`.
    pub datacontenttype: String,
    /// URL of the JSON Schema that `data` follows.
    pub dataschema: String,
    /// Position of the event in the organization's stream. Later events sort higher.
    pub sequence: String,
    /// The organization the event belongs to.
    pub tenantid: String,
    /// The payload. Its shape depends on `kind`.
    pub data: Value,
    /// Any other attributes the event carries.
    #[serde(flatten)]
    pub extensions: BTreeMap<String, Value>,
}

/// A live subscription to events. Created by [`Client::events`].
///
/// The stream remembers the last event it handed out, so after a failure the next call to
/// [`EventStream::next`] reconnects and continues right after that event.
pub struct EventStream<'a> {
    client: &'a Client,
    filter: Option<String>,
    after: Option<String>,
    last_sequence: Option<String>,
    response: Option<Response>,
    buffer: Vec<u8>,
    retry_delay: Option<Duration>,
}

/// One page of the events that were kept, oldest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventPage {
    /// The events.
    pub items: Vec<Event>,
    /// Cursor to read the next page from.
    pub after: String,
    /// Whether more events were there when the page was read.
    pub has_more: bool,
    /// How many events match after the cursor, when the count was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

/// What is kept of the events: where they start and end, and how many there are.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventsMetadata {
    /// The oldest event. `None` when there is none.
    pub first: Option<EventPosition>,
    /// The newest event. `None` when there is none.
    pub latest: Option<EventPosition>,
    /// Cursor of the newest event: reading after it gives only what comes later.
    pub after: Option<String>,
    /// The number of events.
    pub total: u64,
}

/// A place in the stream of events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventPosition {
    /// [`Event::sequence`] of the event there.
    pub sequence: String,
    /// When that event happened, as an RFC 3339 timestamp, if it says.
    pub time: Option<String>,
}

/// A kind of event Occtoo sends.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventType {
    /// The [`Event::kind`] of these events, for example `source.updated`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Current version of the payload schema, as `major.minor`.
    pub version: String,
    /// What the event means.
    pub description: String,
    /// Where the JSON Schema of the payload is.
    pub schema_url: String,
    /// The names a filter can compare for this type.
    pub filterable_properties: Vec<String>,
    /// The JSON Schema of the payload.
    pub schema: Value,
}

/// Events handed to one worker of a durable destination, to acknowledge when they are handled.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventBatch {
    /// Identifies the handout. Sent back to acknowledge it.
    pub lease_id: String,
    /// Sent back together with `lease_id`.
    pub generation: i32,
    /// How many times these events were handed out, this one included.
    pub attempt: i32,
    /// The events, as CloudEvent documents.
    pub events: Vec<Value>,
}

/// The answer to an acknowledgement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acknowledged {
    /// `ok` or `failed` as sent, or `stale` when the handout had expired and nothing changed.
    pub status: String,
    /// How far the destination has come.
    pub committed: String,
}

/// How events reach an event destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventDestinationType {
    /// Posted to an HTTPS address.
    Webhook,
    /// Put on an Azure Storage queue.
    AzureStorageQueue,
    /// Sent to an Azure Service Bus queue or topic.
    AzureServiceBus,
    /// Kept for the organization's own workers to take, with
    /// [`Client::pull_destination_events`].
    DurableConsumer,
    /// A type this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Where an event destination stands. Only an active one receives events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventDestinationStatus {
    /// A webhook that waits for [`Client::verify_event_destination`].
    PendingVerification,
    /// Receives events.
    Active,
    /// Paused by a person.
    Paused,
    /// Switched off.
    Disabled,
    /// Deleted.
    Deleted,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// A channel that receives the events of the organization that match its filter.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDestination {
    /// Identifier of the destination.
    pub id: String,
    /// Display name.
    pub name: String,
    /// How events reach it.
    #[serde(rename = "type")]
    pub kind: EventDestinationType,
    /// Where it stands.
    pub status: EventDestinationStatus,
    /// The filter events have to match, as it is stored.
    pub filter: String,
    /// The address events are pushed to, without credentials. `None` for a durable consumer.
    pub target: Option<String>,
    /// Only events after this sequence are delivered.
    pub starts_after_sequence: Option<String>,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// The settings of an event destination: only the fields of its type. A connection string is
/// a secret.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventDestinationSettings {
    /// Webhook: the HTTPS address events are posted to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Azure Storage Queue and Azure Service Bus: the connection string. It is never returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_string: Option<String>,
    /// Azure Storage Queue: name of the queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_name: Option<String>,
    /// Azure Service Bus: name of the queue or topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_name: Option<String>,
}

/// An event destination to create.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewEventDestination {
    /// Display name, 1 to 200 characters.
    pub name: String,
    /// How events reach it. Cannot be changed later.
    #[serde(rename = "type")]
    pub kind: EventDestinationType,
    /// The filter events have to match. Every branch of it names a `type`.
    pub filter: String,
    /// The settings of the type. A durable consumer takes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<EventDestinationSettings>,
}

/// Changes to an event destination. A field left as `None` stays as it is.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventDestinationChanges {
    /// New display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// New settings of the type of the destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<EventDestinationSettings>,
}

/// A new event destination together with the secret of a webhook, which is returned this once
/// only.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedEventDestination {
    /// The destination.
    pub event_destination: EventDestination,
    /// Webhook only: the secret that signs each request.
    pub signing_secret: Option<String>,
}

/// How far the delivery of one event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventDeliveryStatus {
    /// Attempts remain.
    Pending,
    /// The target accepted the event.
    Delivered,
    /// Every attempt failed.
    DeadLettered,
    /// Cancelled, for example because the destination was paused.
    Cancelled,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// One event sent to one destination that events are pushed to.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDelivery {
    /// Identifier of the delivery, the same across retries.
    pub id: String,
    /// [`Event::source`] of the event.
    pub event_source: String,
    /// [`Event::kind`] of the event.
    pub event_type: String,
    /// [`Event::id`] of the event.
    pub event_id: String,
    /// [`Event::sequence`] of the event.
    pub sequence: String,
    /// How far the delivery is.
    pub status: EventDeliveryStatus,
    /// The number of attempts so far.
    pub attempt_count: u32,
    /// HTTP status of the last attempt, when the target answered with one.
    pub last_response_status: Option<u16>,
    /// Error of the last failed attempt.
    pub last_error: Option<String>,
    /// When the delivery was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When the target accepted the event, as an RFC 3339 timestamp.
    pub delivered_at: Option<String>,
}

#[derive(Serialize)]
struct EventsQuery<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    total: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PullQuery<'a> {
    limit: u32,
    visibility: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    worker_id: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Acknowledgement<'a> {
    lease_id: &'a str,
    generation: i32,
    status: &'static str,
}

#[derive(Serialize)]
struct StreamQuery<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<&'a str>,
}

impl Client {
    /// Subscribes to events as they happen. Nothing is sent until the first
    /// [`EventStream::next`].
    ///
    /// `filter` keeps only matching events, for example `type eq "source.updated"`. `after` is a
    /// cursor or an event sequence to start from; without it the stream starts at the present.
    pub fn events(&self, filter: Option<&str>, after: Option<&str>) -> EventStream<'_> {
        EventStream {
            client: self,
            filter: filter.map(str::to_owned),
            after: after.map(str::to_owned),
            last_sequence: None,
            response: None,
            buffer: Vec::new(),
            retry_delay: None,
        }
    }
}

impl Client {
    /// Reads one page of the events that were kept, oldest first, at most `limit` (up to 1000).
    ///
    /// `after` is the [`EventPage::after`] of the page before, or the [`Event::sequence`] of the
    /// last event handled; without it the page starts at the oldest event. `count` also counts
    /// every matching event after the cursor, which takes longer.
    pub async fn list_events(
        &self,
        filter: Option<&str>,
        after: Option<&str>,
        limit: usize,
        count: bool,
    ) -> Result<EventPage, Error> {
        let query = EventsQuery {
            filter,
            after,
            limit: Some(limit),
            total: count,
        };
        self.json(self.request(Method::GET, &["v1", "events"]).query(&query))
            .await
    }

    /// Reads where the kept events that match `filter` start and end, and how many there are.
    pub async fn events_metadata(&self, filter: Option<&str>) -> Result<EventsMetadata, Error> {
        let query = EventsQuery {
            filter,
            after: None,
            limit: None,
            total: false,
        };
        let request = self.request(Method::GET, &["v1", "events", "metadata"]);
        self.json(request.query(&query)).await
    }

    /// Lists the kinds of event Occtoo sends, each with its current payload schema.
    pub async fn event_types(&self) -> Result<Vec<EventType>, Error> {
        self.json(self.request(Method::GET, &["v1", "event-types"]))
            .await
    }

    /// Reads the JSON Schema of one version of the payload of an event type.
    pub async fn event_schema(&self, kind: &str, version: &str) -> Result<Value, Error> {
        let segments = ["v1", "events", "schemas", kind, version];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Lists the event destinations by name, at most `max` of them.
    pub async fn list_event_destinations(
        &self,
        max: usize,
    ) -> Result<Vec<EventDestination>, Error> {
        self.pages(&["v1", "event-destinations"], &NoFilter {}, max)
            .await
    }

    /// Reads one event destination. Secrets are never returned.
    pub async fn event_destination(&self, id: &str) -> Result<EventDestination, Error> {
        self.json(self.request(Method::GET, &["v1", "event-destinations", id]))
            .await
    }

    /// Creates an event destination. Only events that happen after it is active are delivered.
    /// A webhook delivers nothing until [`Client::verify_event_destination`] succeeds, and its
    /// signing secret is in the answer, which cannot be read again.
    pub async fn create_event_destination(
        &self,
        destination: &NewEventDestination,
    ) -> Result<CreatedEventDestination, Error> {
        self.json(
            self.request(Method::POST, &["v1", "event-destinations"])
                .json(destination),
        )
        .await
    }

    /// Changes the name, filter or settings of an event destination. A new webhook address
    /// has to be verified again.
    pub async fn update_event_destination(
        &self,
        id: &str,
        changes: &EventDestinationChanges,
    ) -> Result<EventDestination, Error> {
        self.json(
            self.request(Method::PATCH, &["v1", "event-destinations", id])
                .json(changes),
        )
        .await
    }

    /// Deletes an event destination and cancels its pending deliveries.
    pub async fn delete_event_destination(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "event-destinations", id]))
            .await
            .map(|_| ())
    }

    /// Lists the recent deliveries of a destination that events are pushed to, newest first,
    /// at most `max`. Delivered ones are kept for an hour, failed ones for seven days.
    pub async fn list_event_deliveries(
        &self,
        destination_id: &str,
        max: usize,
    ) -> Result<Vec<EventDelivery>, Error> {
        let segments = ["v1", "event-destinations", destination_id, "deliveries"];
        self.pages(&segments, &NoFilter {}, max).await
    }

    /// Asks the address of a webhook whether it accepts events from Occtoo, and makes the
    /// webhook active when it does.
    pub async fn verify_event_destination(&self, id: &str) -> Result<EventDestination, Error> {
        self.json(self.request(Method::POST, &["v1", "event-destinations", id, "verify"]))
            .await
    }

    /// Stops delivery to an active event destination. Pending deliveries are cancelled.
    pub async fn pause_event_destination(&self, id: &str) -> Result<EventDestination, Error> {
        self.json(self.request(Method::POST, &["v1", "event-destinations", id, "pause"]))
            .await
    }

    /// Starts delivery to a paused event destination again. A destination that events are
    /// pushed to skips what happened while it was paused.
    pub async fn resume_event_destination(&self, id: &str) -> Result<EventDestination, Error> {
        self.json(self.request(Method::POST, &["v1", "event-destinations", id, "resume"]))
            .await
    }

    /// Takes the next events of a durable destination for one worker, at most `limit`. `None`
    /// when there are no new ones.
    ///
    /// The events are this worker's for `visibility_seconds`; acknowledge them in that time
    /// with [`Client::acknowledge_events`], or they are handed out again. `worker_id` tells
    /// workers apart: workers without one share a single identity.
    pub async fn pull_destination_events(
        &self,
        destination_id: &str,
        limit: u32,
        visibility_seconds: u32,
        worker_id: Option<&str>,
    ) -> Result<Option<EventBatch>, Error> {
        let query = PullQuery {
            limit,
            visibility: visibility_seconds,
            worker_id,
        };
        let segments = ["v1", "event-destinations", destination_id, "pull"];
        let response = self
            .send(self.request(Method::POST, &segments).query(&query))
            .await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let body = response.text().await.map_err(|source| Error::Unreachable {
            service: SERVICE,
            source,
        })?;
        serde_json::from_str(&body)
            .map(Some)
            .map_err(|source| Error::UnexpectedResponse {
                service: SERVICE,
                source,
            })
    }

    /// Tells a durable destination that the events handed out as `lease_id` are handled, or
    /// with `handled: false` that they are not, which hands them out again. `generation` is
    /// the [`EventBatch::generation`] that came with them.
    pub async fn acknowledge_events(
        &self,
        destination_id: &str,
        lease_id: &str,
        generation: i32,
        handled: bool,
    ) -> Result<Acknowledged, Error> {
        let acknowledgement = Acknowledgement {
            lease_id,
            generation,
            status: match handled {
                true => "ok",
                false => "failed",
            },
        };
        let segments = ["v1", "event-destinations", destination_id, "acknowledge"];
        self.json(self.request(Method::POST, &segments).json(&acknowledgement))
            .await
    }
}

impl EventStream<'_> {
    /// Waits for the next event.
    ///
    /// An error does not end the stream. When [`Error::is_retryable`] is true, call `next` again:
    /// it waits a moment (1 second, doubling up to 30) and reconnects where it left off.
    // ponytail: reconnects with the credential the client was created with. A stream that
    // outlives its access token fails with 401; refresh inside the client if that matters.
    pub async fn next(&mut self) -> Result<Event, Error> {
        loop {
            if let Some((frame, rest)) = split_frame(&self.buffer) {
                let data = frame_data(&String::from_utf8_lossy(frame));
                self.buffer = rest.to_vec();
                if let Some(data) = data {
                    let event: Event = serde_json::from_str(&data).map_err(|source| {
                        Error::UnexpectedResponse {
                            service: SERVICE,
                            source,
                        }
                    })?;
                    self.last_sequence = Some(event.sequence.clone());
                    return Ok(event);
                }
                continue;
            }
            if self.response.is_none() {
                self.connect().await?;
            }
            let Some(response) = self.response.as_mut() else {
                continue;
            };
            match tokio::time::timeout(IDLE_TIMEOUT, response.chunk()).await {
                Ok(Ok(Some(bytes))) => {
                    self.retry_delay = None;
                    self.buffer.extend_from_slice(&bytes);
                }
                Ok(Ok(None)) => return Err(self.interrupted("the server closed the connection")),
                Ok(Err(_)) => return Err(self.interrupted("the connection was lost")),
                Err(_) => return Err(self.interrupted("the server went quiet")),
            }
        }
    }

    async fn connect(&mut self) -> Result<(), Error> {
        if let Some(delay) = self.retry_delay {
            tokio::time::sleep(delay).await;
        }
        let request = self
            .client
            .request(Method::GET, &["v1", "events", "stream"])
            .header("Accept", "text/event-stream")
            .query(&StreamQuery {
                filter: self.filter.as_deref(),
                after: self.after.as_deref(),
            });
        let request = match &self.last_sequence {
            Some(sequence) => request.header("Last-Event-ID", sequence),
            None => request,
        };
        match self.client.send(request).await {
            Ok(response) => {
                self.response = Some(response);
                Ok(())
            }
            Err(error) => {
                self.retry_delay = Some(next_delay(self.retry_delay));
                Err(error)
            }
        }
    }

    fn interrupted(&mut self, reason: &'static str) -> Error {
        self.response = None;
        self.buffer.clear();
        self.retry_delay = Some(next_delay(self.retry_delay));
        Error::StreamInterrupted(reason)
    }
}

fn next_delay(previous: Option<Duration>) -> Duration {
    previous.map_or(FIRST_RETRY_DELAY, |delay| (delay * 2).min(MAX_RETRY_DELAY))
}

/// Splits the first complete server-sent event off `buffer`: the frame, and what follows it.
/// A frame ends at a blank line.
fn split_frame(buffer: &[u8]) -> Option<(&[u8], &[u8])> {
    let blank_line = |separator: &[u8]| {
        buffer
            .windows(separator.len())
            .position(|window| window == separator)
            .map(|start| (start, start + separator.len()))
    };
    let (start, end) = [blank_line(b"\n\n"), blank_line(b"\r\n\r\n")]
        .into_iter()
        .flatten()
        .min_by_key(|(start, _)| *start)?;
    Some((buffer.get(..start)?, buffer.get(end..)?))
}

/// The payload of a frame: its `data:` lines joined. `None` for a heartbeat or a comment.
fn frame_data(frame: &str) -> Option<String> {
    let data: Vec<&str> = frame
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|value| value.strip_prefix(' ').unwrap_or(value))
        .collect();
    (!data.is_empty()).then(|| data.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_frame_incomplete_frame_waits_for_more() {
        assert!(split_frame(b"id: 1\ndata: {").is_none());
    }

    #[test]
    fn split_frame_takes_the_first_frame_with_either_line_ending() {
        let (frame, rest) = split_frame(b"data: a\n\ndata: b\r\n\r\n").unwrap();
        assert_eq!((frame, rest), (&b"data: a"[..], &b"data: b\r\n\r\n"[..]));
        let (frame, rest) = split_frame(rest).unwrap();
        assert_eq!((frame, rest), (&b"data: b"[..], &b""[..]));
    }

    #[test]
    fn frame_data_heartbeat_comment_has_none() {
        assert_eq!(frame_data(": heartbeat"), None);
    }

    #[test]
    fn frame_data_joins_data_lines_and_ignores_other_fields() {
        let frame = "id: 7\r\nevent: source.updated\r\ndata: {\"a\":\r\ndata:1}";
        assert_eq!(frame_data(frame).as_deref(), Some("{\"a\":\n1}"));
    }

    #[test]
    fn next_delay_doubles_up_to_the_cap() {
        assert_eq!(next_delay(None), Duration::from_secs(1));
        assert_eq!(
            next_delay(Some(Duration::from_secs(1))),
            Duration::from_secs(2)
        );
        assert_eq!(
            next_delay(Some(Duration::from_secs(20))),
            Duration::from_secs(30)
        );
    }
}
