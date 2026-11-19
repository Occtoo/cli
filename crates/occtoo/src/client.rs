use reqwest::{Method, RequestBuilder, Response};

use crate::{Credential, Error};

/// Address of the Occtoo API.
pub const API_URL: &str = "https://api.occtoo.com";

const SERVICE: &str = "the Occtoo API";

/// Creates the HTTP client that every request goes through.
///
/// `product` identifies the caller in the `User-Agent` header, for example `occtoo-cli/0.1.0`.
pub fn http_client(product: &str) -> Result<reqwest::Client, Error> {
    reqwest::Client::builder()
        .user_agent(user_agent(product))
        .build()
        .map_err(Error::HttpClient)
}

fn user_agent(product: &str) -> String {
    format!(
        "{product} ({}; {})",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// W3C trace context header value. One trace id per client, one span id per request.
fn traceparent(trace_id: u128, span_id: u64) -> String {
    format!("00-{trace_id:032x}-{span_id:016x}-01")
}

/// Authenticated client for the Occtoo API.
pub struct Client {
    http: reqwest::Client,
    base_url: String,
    credential: Credential,
    trace_id: u128,
}

impl Client {
    /// Creates a client that sends `credential` with every request to `base_url`.
    pub fn new(http: reqwest::Client, base_url: String, credential: Credential) -> Self {
        Self {
            http,
            base_url,
            credential,
            trace_id: fastrand::u128(1..),
        }
    }

    /// Sends a `GET` request to `path`, which starts with `/` and may carry a query string.
    pub async fn get(&self, path: &str) -> Result<Response, Error> {
        self.send(self.request(Method::GET, path)).await
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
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

    async fn send(&self, request: RequestBuilder) -> Result<Response, Error> {
        let response = request.send().await.map_err(|source| Error::Unreachable {
            service: SERVICE,
            source,
        })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        Err(Error::Api {
            status,
            trace_id: format!("{:032x}", self.trace_id),
            body: response.text().await.unwrap_or_default(),
        })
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
