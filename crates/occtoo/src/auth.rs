use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::Error;

/// Address of the Occtoo sign-in service.
pub const AUTH_URL: &str = "https://auth.occtoo.com";

const SERVICE: &str = "the Occtoo sign-in service";
const AUDIENCE: &str = "https://api.occtoo.com";
const SCOPES: &str = "openid profile email offline";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const EXPIRY_MARGIN_SECONDS: u64 = 60;
const DEFAULT_POLL_SECONDS: u64 = 5;

/// What a request to the Occtoo API authenticates with.
pub enum Credential {
    /// An organization API key.
    ApiKey(String),
    /// An access token of a user or an application.
    Bearer(String),
}

/// Tokens issued by the sign-in service. Serializable so the caller can keep it between runs.
#[derive(Serialize, Deserialize)]
pub struct Session {
    /// Token to send to the API.
    pub access_token: String,
    /// Token that buys a new session once the access token expires. Applications get none.
    pub refresh_token: Option<String>,
    /// When the access token expires, in seconds since the Unix epoch.
    pub expires_at: u64,
}

impl Session {
    /// Whether the access token is still good at `now`, with a margin for the request to arrive.
    pub fn is_fresh(&self, now: SystemTime) -> bool {
        unix_seconds(now) + EXPIRY_MARGIN_SECONDS < self.expires_at
    }
}

/// A started device sign-in: the code a person confirms, and where they confirm it.
#[derive(Deserialize)]
pub struct DeviceCode {
    device_code: String,
    /// Code the person compares or types in the browser.
    pub user_code: String,
    /// Page where the code is entered.
    pub verification_uri: String,
    /// The same page with the code filled in, when the service provides it.
    pub verification_uri_complete: Option<String>,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TokenResponse {
    Granted {
        access_token: String,
        refresh_token: Option<String>,
        expires_in: u64,
    },
    Denied(Denial),
}

#[derive(Deserialize)]
struct Denial {
    error: String,
    error_description: Option<String>,
}

impl From<Denial> for Error {
    fn from(denial: Denial) -> Self {
        Error::Denied {
            code: denial.error,
            description: denial.error_description,
        }
    }
}

/// The Occtoo sign-in service (OAuth 2.0).
pub struct Authority {
    http: reqwest::Client,
    url: String,
}

impl Authority {
    /// Creates a handle to the sign-in service at `url`, normally [`AUTH_URL`].
    pub fn new(http: reqwest::Client, url: String) -> Self {
        Self { http, url }
    }

    /// Signs in an application with its client id and secret.
    pub async fn client_credentials(
        &self,
        client_id: &str,
        client_secret: &str,
    ) -> Result<Session, Error> {
        self.token(&[
            ("grant_type", "client_credentials"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("audience", AUDIENCE),
        ])
        .await
    }

    /// Starts a device sign-in: asks for a code that a person confirms in a browser.
    pub async fn start_device_login(&self, client_id: &str) -> Result<DeviceCode, Error> {
        let response = self
            .http
            .post(format!("{}/oauth2/device/auth", self.url))
            .form(&[
                ("client_id", client_id),
                ("scope", SCOPES),
                ("audience", AUDIENCE),
            ])
            .send()
            .await
            .map_err(not_reached)?;
        let granted = response.status().is_success();
        let body = response.text().await.map_err(not_reached)?;
        if granted {
            serde_json::from_str(&body).map_err(not_understood)
        } else {
            serde_json::from_str::<Denial>(&body)
                .map_err(not_understood)
                .and_then(|denial| Err(denial.into()))
        }
    }

    /// Waits until the person confirms `code`, then returns their session.
    ///
    /// Fails with [`Error::CodeExpired`] when the code is not confirmed in time and with
    /// [`Error::Denied`] when the sign-in is declined.
    pub async fn finish_device_login(
        &self,
        client_id: &str,
        code: &DeviceCode,
    ) -> Result<Session, Error> {
        let deadline = Instant::now() + Duration::from_secs(code.expires_in);
        let mut interval = Duration::from_secs(code.interval.unwrap_or(DEFAULT_POLL_SECONDS));
        loop {
            tokio::time::sleep(interval).await;
            if Instant::now() >= deadline {
                return Err(Error::CodeExpired);
            }
            let form = [
                ("grant_type", DEVICE_GRANT),
                ("client_id", client_id),
                ("device_code", code.device_code.as_str()),
            ];
            match self.token(&form).await {
                Err(Error::Denied { code, .. }) if code == "authorization_pending" => {}
                Err(Error::Denied { code, .. }) if code == "slow_down" => {
                    interval += Duration::from_secs(DEFAULT_POLL_SECONDS);
                }
                outcome => return outcome,
            }
        }
    }

    /// Trades a refresh token for a new session.
    ///
    /// Fails with [`Error::Denied`] when the refresh token is no longer accepted, which means the
    /// person has to sign in again.
    pub async fn refresh(&self, client_id: &str, refresh_token: &str) -> Result<Session, Error> {
        self.token(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
        ])
        .await
        .map(|session| Session {
            refresh_token: session
                .refresh_token
                .or_else(|| Some(refresh_token.to_owned())),
            ..session
        })
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<Session, Error> {
        let body = self
            .http
            .post(format!("{}/oauth2/token", self.url))
            .form(form)
            .send()
            .await
            .map_err(not_reached)?
            .text()
            .await
            .map_err(not_reached)?;
        match serde_json::from_str(&body).map_err(not_understood)? {
            TokenResponse::Granted {
                access_token,
                refresh_token,
                expires_in,
            } => Ok(Session {
                access_token,
                refresh_token,
                expires_at: unix_seconds(SystemTime::now()) + expires_in,
            }),
            TokenResponse::Denied(denial) => Err(denial.into()),
        }
    }
}

fn not_reached(source: reqwest::Error) -> Error {
    Error::Unreachable {
        service: SERVICE,
        source,
    }
}

fn not_understood(source: serde_json::Error) -> Error {
    Error::UnexpectedResponse {
        service: SERVICE,
        source,
    }
}

fn unix_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_fresh_inside_expiry_margin_is_false() {
        let session = Session {
            access_token: String::new(),
            refresh_token: None,
            expires_at: 1_000,
        };
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        assert!(session.is_fresh(at(900)));
        assert!(!session.is_fresh(at(950)));
    }
}
