use reqwest::header::CONTENT_LENGTH;
use reqwest::{Body, Method, RequestBuilder, Response, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{Credential, Error};

/// Address of the Occtoo API.
pub const API_URL: &str = "https://api.occtoo.com";

const SERVICE: &str = "the Occtoo API";
const STORAGE: &str = "file storage";
const PAGE_SIZE: usize = 100;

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

/// The `If-Match` header value for an `etag` the API gave: a strong entity tag.
pub(crate) fn if_match(etag: u32) -> String {
    format!("\"{etag}\"")
}

/// Authenticated client for the Occtoo API.
pub struct Client {
    http: reqwest::Client,
    base_url: Url,
    credential: Credential,
    trace_id: u128,
}

/// A file that is being fetched from file storage. Created by [`Client::download`].
pub struct Download {
    response: Response,
}

impl Download {
    /// The size of the file in bytes, when file storage tells it.
    pub fn size(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// The next piece of the file. `None` when all of it was read.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, Error> {
        self.response
            .chunk()
            .await
            .map(|piece| piece.map(|bytes| bytes.to_vec()))
            .map_err(storage_not_reached)
    }
}

#[derive(Deserialize)]
struct Page<T> {
    items: Vec<T>,
    after: Option<String>,
}

/// Query of a collection that has no filter.
#[derive(Serialize)]
pub(crate) struct NoFilter {}

#[derive(Serialize)]
struct Paging<'a> {
    limit: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<&'a str>,
}

impl Client {
    /// Creates a client that sends `credential` with every request to `base_url`, normally
    /// [`API_URL`].
    pub fn new(
        http: reqwest::Client,
        base_url: &str,
        credential: Credential,
    ) -> Result<Self, Error> {
        let base_url = Url::parse(base_url)
            .ok()
            .filter(|url| !url.cannot_be_a_base())
            .ok_or_else(|| Error::InvalidUrl(base_url.to_owned()))?;
        Ok(Self {
            http,
            base_url,
            credential,
            trace_id: fastrand::u128(1..),
        })
    }

    /// Uploads `content`, which is `size` bytes long, to a signed address the API handed out,
    /// such as [`UploadLink::upload_url`](crate::UploadLink::upload_url). The bytes go straight
    /// to file storage, and the credential is not sent along.
    ///
    /// A [`Body`] made from an open file is read as it is sent, so the file never has to fit
    /// in memory. File storage asks for the size up front.
    pub async fn upload(&self, url: &str, content: Body, size: u64) -> Result<(), Error> {
        let request = self
            .http
            .put(url)
            .header("x-ms-blob-type", "BlockBlob")
            .header(CONTENT_LENGTH, size)
            .body(content);
        self.storage(request).await.map(|_| ())
    }

    /// Starts fetching the file behind a signed address the API handed out, such as
    /// [`ConvertedImage::url`](crate::ConvertedImage::url). The credential is not sent along.
    /// The file is read piece by piece with [`Download::next`], so it never has to fit in
    /// memory.
    pub async fn download(&self, url: &str) -> Result<Download, Error> {
        self.storage(self.http.get(url))
            .await
            .map(|response| Download { response })
    }

    async fn storage(&self, request: RequestBuilder) -> Result<Response, Error> {
        let response = request.send().await.map_err(storage_not_reached)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        Err(Error::Storage {
            status,
            body: response.text().await.unwrap_or_default(),
        })
    }

    /// Starts a request with credentials and trace context attached. Each of `segments` is one
    /// path segment and is percent-encoded, so an id can never change the path.
    pub(crate) fn request(&self, method: Method, segments: &[&str]) -> RequestBuilder {
        let mut url = self.base_url.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(segments);
        }
        let request = self.http.request(method, url).header(
            "traceparent",
            traceparent(self.trace_id, fastrand::u64(1..)),
        );
        match &self.credential {
            Credential::ApiKey(key) => request.header("x-api-key", key),
            Credential::Bearer(token) => request.bearer_auth(token),
        }
    }

    /// Sends a request. A non-success status becomes [`Error::Api`].
    pub(crate) async fn send(&self, request: RequestBuilder) -> Result<Response, Error> {
        let response = request.send().await.map_err(not_reached)?;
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

    /// Sends a request and reads the JSON answer.
    pub(crate) async fn json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, Error> {
        let body = self
            .send(request)
            .await?
            .text()
            .await
            .map_err(not_reached)?;
        serde_json::from_str(&body).map_err(|source| Error::UnexpectedResponse {
            service: SERVICE,
            source,
        })
    }

    /// Reads a cursor-paged collection until it ends or `max` items are collected.
    pub(crate) async fn pages<T: DeserializeOwned>(
        &self,
        segments: &[&str],
        filter: &impl Serialize,
        max: usize,
    ) -> Result<Vec<T>, Error> {
        let mut items: Vec<T> = Vec::new();
        let mut after: Option<String> = None;
        while items.len() < max {
            let paging = Paging {
                limit: (max - items.len()).min(PAGE_SIZE),
                after: after.as_deref(),
            };
            let request = self
                .request(Method::GET, segments)
                .query(filter)
                .query(&paging);
            let page: Page<T> = self.json(request).await?;
            items.extend(page.items);
            after = page.after;
            if after.is_none() {
                break;
            }
        }
        items.truncate(max);
        Ok(items)
    }
}

fn storage_not_reached(source: reqwest::Error) -> Error {
    Error::Unreachable {
        service: STORAGE,
        source,
    }
}

fn not_reached(source: reqwest::Error) -> Error {
    Error::Unreachable {
        service: SERVICE,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_match_etag_is_a_quoted_strong_entity_tag() {
        assert_eq!(if_match(7), "\"7\"");
    }

    #[test]
    fn traceparent_small_ids_pads_to_w3c_widths() {
        assert_eq!(
            traceparent(0xabc, 0x1),
            "00-00000000000000000000000000000abc-0000000000000001-01"
        );
    }

    #[test]
    fn request_id_with_slash_stays_one_path_segment() {
        let client = Client::new(
            reqwest::Client::new(),
            "https://api.example.test",
            Credential::ApiKey("key".to_owned()),
        )
        .unwrap();
        let request = client
            .request(Method::GET, &["v1", "sources", "a/../b?c"])
            .build()
            .unwrap();
        assert_eq!(request.url().path(), "/v1/sources/a%2F..%2Fb%3Fc");
    }
}
