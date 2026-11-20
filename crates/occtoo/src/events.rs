use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::{Method, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
