use std::collections::BTreeMap;

use reqwest::StatusCode;
use serde::Deserialize;

/// Everything that can go wrong when talking to Occtoo.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The HTTP client could not be created.
    #[error("could not set up the HTTP client")]
    HttpClient(#[source] reqwest::Error),

    /// The address of a service is not a usable URL.
    #[error("`{0}` is not a valid service address")]
    InvalidUrl(String),

    /// The request got no answer.
    #[error("could not reach {service}")]
    Unreachable {
        /// The service that was called.
        service: &'static str,
        /// The underlying transport failure.
        source: reqwest::Error,
    },

    /// The answer was not in the expected shape.
    #[error("unexpected response from {service}")]
    UnexpectedResponse {
        /// The service that was called.
        service: &'static str,
        /// Why the answer could not be read.
        source: serde_json::Error,
    },

    /// The sign-in service refused: wrong credentials, a declined or pending sign-in, a revoked
    /// session.
    #[error("the Occtoo sign-in service refused the request: {}", denial(.code, .description.as_deref()))]
    Denied {
        /// OAuth 2.0 error code, for example `access_denied` or `authorization_pending`.
        code: String,
        /// Human-readable detail, when the service gives one.
        description: Option<String>,
    },

    /// The device sign-in code was not confirmed in time.
    #[error("the sign-in code expired before it was confirmed")]
    CodeExpired,

    /// The live event stream stopped. Reading from it again reconnects.
    #[error("the event stream was interrupted: {0}")]
    StreamInterrupted(&'static str),

    /// The API answered with a non-success status.
    #[error("the Occtoo API returned {status} (trace id {trace_id}): {}", problem(.body))]
    Api {
        /// HTTP status of the answer.
        status: StatusCode,
        /// Trace id sent with the request, to find it in backend telemetry.
        trace_id: String,
        /// Response body as text, normally a problem details JSON document.
        body: String,
    },

    /// File storage refused an upload or a download through a signed address.
    #[error("file storage returned {status}: {}", .body.trim())]
    Storage {
        /// HTTP status of the answer.
        status: StatusCode,
        /// Response body as text.
        body: String,
    },
}

impl Error {
    /// Whether trying again can succeed: the network failed, the server had a problem or asked
    /// to slow down. `false` for a mistake in the request, which fails the same way every time.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Unreachable { .. } | Error::StreamInterrupted(_) => true,
            Error::Api { status, .. } | Error::Storage { status, .. } => {
                status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS
            }
            _ => false,
        }
    }

    /// The validation messages of a refused request, keyed by the place in the request each is
    /// about, for example `entries[3].properties[0].value`. Empty for every other error.
    pub fn field_errors(&self) -> BTreeMap<String, Vec<String>> {
        match self {
            Error::Api { body, .. } => serde_json::from_str::<Problem>(body)
                .map(|problem| problem.errors)
                .unwrap_or_default(),
            _ => BTreeMap::new(),
        }
    }
}

fn denial(code: &str, description: Option<&str>) -> String {
    description.map_or_else(
        || code.to_owned(),
        |description| format!("{code}: {description}"),
    )
}

#[derive(Deserialize)]
struct Problem {
    title: Option<String>,
    detail: Option<String>,
    message: Option<String>,
    #[serde(default)]
    errors: BTreeMap<String, Vec<String>>,
}

/// Turns an error body (problem details, or `{"message": ...}`) into one readable line.
/// Anything else is returned as it is.
fn problem(body: &str) -> String {
    serde_json::from_str::<Problem>(body)
        .ok()
        .map(|problem| {
            problem
                .detail
                .or(problem.title)
                .or(problem.message)
                .into_iter()
                .chain(
                    problem
                        .errors
                        .into_iter()
                        .map(|(field, messages)| format!("{field}: {}", messages.join(" "))),
                )
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|summary| !summary.is_empty())
        .unwrap_or_else(|| body.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problem_validation_body_lists_detail_and_field_errors() {
        let body = r#"{"title":"Bad request","detail":"Validation failed","errors":{"id":["Must be lowercase."]}}"#;
        assert_eq!(problem(body), "Validation failed; id: Must be lowercase.");
    }

    #[test]
    fn problem_message_body_prints_the_message() {
        assert_eq!(
            problem(r#"{"message":"Invalid filter."}"#),
            "Invalid filter."
        );
    }

    #[test]
    fn field_errors_validation_body_is_keyed_by_place() {
        let error = Error::Api {
            status: StatusCode::BAD_REQUEST,
            trace_id: String::new(),
            body: r#"{"errors":{"entries[1].id":["Entry id is required."]}}"#.to_owned(),
        };
        assert_eq!(
            error.field_errors()["entries[1].id"],
            ["Entry id is required."]
        );
    }

    #[test]
    fn problem_plain_text_body_is_kept() {
        assert_eq!(problem("unauthorized"), "unauthorized");
    }
}
