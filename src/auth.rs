use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};

const DEVICE_CLIENT_ID: &str = "42e8a36ed12b43ea9569f0fc8bb908ae";
const AUDIENCE: &str = "https://api.occtoo.com";
const SCOPES: &str = "openid profile email offline";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const KEYCHAIN_SERVICE: &str = "occtoo-cli";
const KEYCHAIN_ACCOUNT: &str = "session";
const EXPIRY_MARGIN_SECONDS: u64 = 60;
const DEFAULT_POLL_SECONDS: u64 = 5;

/// What a request to the Occtoo API authenticates with.
pub enum Credential {
    ApiKey(String),
    Bearer(String),
}

/// Where the credential comes from.
pub enum Source {
    Application {
        client_id: String,
        client_secret: String,
    },
    ApiKey(String),
    User,
}

/// Picks the credential source: application first, then API key, then the signed-in user.
pub fn source(
    client_id: Option<String>,
    client_secret: Option<String>,
    api_key: Option<String>,
) -> Result<Source> {
    match (client_id, client_secret, api_key) {
        (Some(client_id), Some(client_secret), _) => Ok(Source::Application {
            client_id,
            client_secret,
        }),
        (Some(_), None, _) => bail!("OCCTOO_CLIENT_ID is set but OCCTOO_CLIENT_SECRET is not"),
        (None, Some(_), _) => bail!("OCCTOO_CLIENT_SECRET is set but OCCTOO_CLIENT_ID is not"),
        (None, None, Some(api_key)) => Ok(Source::ApiKey(api_key)),
        (None, None, None) => Ok(Source::User),
    }
}

/// Tokens of a signed-in user, as stored in the OS keychain.
#[derive(Serialize, Deserialize)]
pub struct Session {
    pub access_token: String,
    refresh_token: Option<String>,
    expires_at: u64,
}

impl Session {
    fn is_fresh(&self, now: u64) -> bool {
        self.expires_at > now + EXPIRY_MARGIN_SECONDS
    }
}

/// A started device sign-in: what the user has to confirm, and where.
#[derive(Deserialize)]
pub struct DeviceCode {
    device_code: String,
    pub user_code: String,
    pub verification_uri: String,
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
    Denied {
        error: String,
        error_description: Option<String>,
    },
}

/// Resolves a credential without asking the user anything. `None` means nobody is signed in.
pub async fn credential(
    http: &Client,
    auth_url: &str,
    source: Source,
) -> Result<Option<Credential>> {
    match source {
        Source::Application {
            client_id,
            client_secret,
        } => application_token(http, auth_url, &client_id, &client_secret)
            .await
            .map(Credential::Bearer)
            .map(Some),
        Source::ApiKey(api_key) => Ok(Some(Credential::ApiKey(api_key))),
        Source::User => Ok(current_session(http, auth_url)
            .await?
            .map(|session| Credential::Bearer(session.access_token))),
    }
}

/// Asks the sign-in service for a code the user confirms in a browser.
pub async fn start_device_login(http: &Client, auth_url: &str) -> Result<DeviceCode> {
    let response = http
        .post(format!("{auth_url}/oauth2/device/auth"))
        .form(&[
            ("client_id", DEVICE_CLIENT_ID),
            ("scope", SCOPES),
            ("audience", AUDIENCE),
        ])
        .send()
        .await
        .context("could not reach the Occtoo sign-in service")?;
    let status = response.status();
    let body = response
        .text()
        .await
        .context("could not read the response of the Occtoo sign-in service")?;
    ensure!(
        status.is_success(),
        "the Occtoo sign-in service refused to start a sign-in ({status}): {body}"
    );
    serde_json::from_str(&body).context("unexpected response from the Occtoo sign-in service")
}

/// Waits until the user confirms the code, then stores and returns the session.
pub async fn finish_device_login(
    http: &Client,
    auth_url: &str,
    code: &DeviceCode,
) -> Result<Session> {
    let deadline = Instant::now() + Duration::from_secs(code.expires_in);
    let mut interval = Duration::from_secs(code.interval.unwrap_or(DEFAULT_POLL_SECONDS));
    loop {
        tokio::time::sleep(interval).await;
        ensure!(
            Instant::now() < deadline,
            "the sign-in code expired before it was confirmed"
        );
        let form = [
            ("grant_type", DEVICE_GRANT),
            ("client_id", DEVICE_CLIENT_ID),
            ("device_code", code.device_code.as_str()),
        ];
        match token_request(http, auth_url, &form).await? {
            TokenResponse::Granted {
                access_token,
                refresh_token,
                expires_in,
            } => {
                let session = Session {
                    access_token,
                    refresh_token,
                    expires_at: now() + expires_in,
                };
                save_session(&session)?;
                return Ok(session);
            }
            TokenResponse::Denied { error, .. } if error == "authorization_pending" => {}
            TokenResponse::Denied { error, .. } if error == "slow_down" => {
                interval += Duration::from_secs(DEFAULT_POLL_SECONDS);
            }
            TokenResponse::Denied {
                error,
                error_description,
            } => bail!(
                "sign-in was not completed: {}",
                denial(&error, error_description.as_deref())
            ),
        }
    }
}

/// Removes the stored session. Returns whether there was one.
pub fn delete_session() -> Result<bool> {
    match keychain_entry()?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(error) => Err(error).context("could not remove the session from the OS keychain"),
    }
}

// ponytail: one token request per CLI run. Cache per client id if token quota or latency matters.
async fn application_token(
    http: &Client,
    auth_url: &str,
    client_id: &str,
    client_secret: &str,
) -> Result<String> {
    let form = [
        ("grant_type", "client_credentials"),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("audience", AUDIENCE),
    ];
    match token_request(http, auth_url, &form).await? {
        TokenResponse::Granted { access_token, .. } => Ok(access_token),
        TokenResponse::Denied {
            error,
            error_description,
        } => bail!(
            "the application credentials were rejected: {}",
            denial(&error, error_description.as_deref())
        ),
    }
}

async fn current_session(http: &Client, auth_url: &str) -> Result<Option<Session>> {
    match load_session()? {
        Some(session) if session.is_fresh(now()) => Ok(Some(session)),
        Some(Session {
            refresh_token: Some(refresh_token),
            ..
        }) => refresh(http, auth_url, &refresh_token).await,
        _ => Ok(None),
    }
}

async fn refresh(http: &Client, auth_url: &str, refresh_token: &str) -> Result<Option<Session>> {
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", DEVICE_CLIENT_ID),
        ("refresh_token", refresh_token),
    ];
    match token_request(http, auth_url, &form).await? {
        TokenResponse::Granted {
            access_token,
            refresh_token: rotated,
            expires_in,
        } => {
            let session = Session {
                access_token,
                refresh_token: rotated.or_else(|| Some(refresh_token.to_owned())),
                expires_at: now() + expires_in,
            };
            save_session(&session)?;
            Ok(Some(session))
        }
        TokenResponse::Denied { .. } => Ok(None),
    }
}

async fn token_request(
    http: &Client,
    auth_url: &str,
    form: &[(&str, &str)],
) -> Result<TokenResponse> {
    http.post(format!("{auth_url}/oauth2/token"))
        .form(form)
        .send()
        .await
        .context("could not reach the Occtoo sign-in service")?
        .json()
        .await
        .context("unexpected response from the Occtoo sign-in service")
}

fn denial(error: &str, description: Option<&str>) -> String {
    description.map_or_else(
        || error.to_owned(),
        |description| format!("{error}: {description}"),
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn keychain_entry() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .context("the OS keychain is not available")
}

// ponytail: both tokens in one keychain item. Windows caps an item at 2560 bytes; split them if hit.
fn save_session(session: &Session) -> Result<()> {
    let json = serde_json::to_string(session).context("could not encode the session")?;
    keychain_entry()?
        .set_password(&json)
        .context("could not store the session in the OS keychain")
}

fn load_session() -> Result<Option<Session>> {
    match keychain_entry()?.get_password() {
        Ok(json) => serde_json::from_str(&json)
            .map(Some)
            .context("the stored session is unreadable; run `occtoo auth logout`"),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error).context("could not read the session from the OS keychain"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(value: &str) -> Option<String> {
        Some(value.to_owned())
    }

    #[test]
    fn source_application_and_api_key_prefers_application() {
        let source = source(some("id"), some("secret"), some("key")).unwrap();
        assert!(matches!(source, Source::Application { .. }));
    }

    #[test]
    fn source_client_id_without_secret_fails() {
        assert!(source(some("id"), None, some("key")).is_err());
    }

    #[test]
    fn source_nothing_set_falls_back_to_user() {
        assert!(matches!(source(None, None, None).unwrap(), Source::User));
    }

    #[test]
    fn is_fresh_inside_expiry_margin_is_false() {
        let session = Session {
            access_token: String::new(),
            refresh_token: None,
            expires_at: 1_000,
        };
        assert!(session.is_fresh(900));
        assert!(!session.is_fresh(950));
    }
}
