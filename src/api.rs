use anyhow::{Context, Result, bail};
use reqwest::{Client, Method, RequestBuilder, Response};

use crate::auth::Credential;

/// HTTP client shared by every request the CLI makes.
pub fn http_client() -> Result<Client> {
    Client::builder()
        .user_agent(user_agent())
        .build()
        .context("could not set up the HTTP client")
}

fn user_agent() -> String {
    format!(
        "occtoo-cli/{} ({}; {})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// W3C trace context header value. One trace id per CLI run, one span id per request.
fn traceparent(trace_id: u128, span_id: u64) -> String {
    format!("00-{trace_id:032x}-{span_id:016x}-01")
}

/// Authenticated client for the Occtoo API.
pub struct Api {
    http: Client,
    base_url: String,
    credential: Credential,
    trace_id: u128,
}

impl Api {
    pub fn new(http: Client, base_url: String, credential: Credential) -> Self {
        Self {
            http,
            base_url,
            credential,
            trace_id: fastrand::u128(1..),
        }
    }

    /// Starts a request to `path` with credentials and trace context attached.
    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            .header(
                "traceparent",
                traceparent(self.trace_id, fastrand::u64(1..)),
            );
        match &self.credential {
            Credential::ApiKey(key) => request.header("x-api-key", key),
            Credential::Bearer(token) => request.bearer_auth(token),
        }
    }

    /// Sends a request and turns a non-success status into an error that carries the trace id.
    pub async fn send(&self, request: RequestBuilder) -> Result<Response> {
        let response = request
            .send()
            .await
            .context("could not reach the Occtoo API")?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let body = response.text().await.unwrap_or_default();
        bail!(
            "the Occtoo API returned {status} (trace id {:032x}): {body}",
            self.trace_id
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traceparent_small_ids_pads_to_w3c_widths() {
        assert_eq!(
            traceparent(0xabc, 0x1),
            "00-00000000000000000000000000000abc-0000000000000001-01"
        );
    }
}
