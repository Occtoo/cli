use reqwest::StatusCode;

/// Everything that can go wrong when talking to Occtoo.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The HTTP client could not be created.
    #[error("could not set up the HTTP client")]
    HttpClient(#[source] reqwest::Error),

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

    /// The API answered with a non-success status.
    #[error("the Occtoo API returned {status} (trace id {trace_id}): {body}")]
    Api {
        /// HTTP status of the answer.
        status: StatusCode,
        /// Trace id sent with the request, to find it in backend telemetry.
        trace_id: String,
        /// Response body as text.
        body: String,
    },
}

fn denial(code: &str, description: Option<&str>) -> String {
    description.map_or_else(
        || code.to_owned(),
        |description| format!("{code}: {description}"),
    )
}
