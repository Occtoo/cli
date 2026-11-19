use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use occtoo::{Authority, Credential, Session};

/// OAuth client id of the CLI itself, used for the browser sign-in.
pub const CLIENT_ID: &str = "42e8a36ed12b43ea9569f0fc8bb908ae";

const KEYCHAIN_SERVICE: &str = "occtoo-cli";
const KEYCHAIN_ACCOUNT: &str = "session";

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

/// Resolves a credential without asking the user anything. `None` means nobody is signed in.
pub async fn resolve(authority: &Authority, source: Source) -> Result<Option<Credential>> {
    match source {
        // ponytail: one token request per CLI run. Cache per client id if quota or latency matters.
        Source::Application {
            client_id,
            client_secret,
        } => Ok(Some(Credential::Bearer(
            authority
                .client_credentials(&client_id, &client_secret)
                .await?
                .access_token,
        ))),
        Source::ApiKey(api_key) => Ok(Some(Credential::ApiKey(api_key))),
        Source::User => Ok(current_session(authority)
            .await?
            .map(|session| Credential::Bearer(session.access_token))),
    }
}

// ponytail: both tokens in one keychain item. Windows caps an item at 2560 bytes; split them if hit.
pub fn save_session(session: &Session) -> Result<()> {
    let json = serde_json::to_string(session).context("could not encode the session")?;
    keychain_entry()?
        .set_password(&json)
        .context("could not store the session in the OS keychain")
}

/// Removes the stored session. Returns whether there was one.
pub fn delete_session() -> Result<bool> {
    match keychain_entry()?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(error) => Err(error).context("could not remove the session from the OS keychain"),
    }
}

async fn current_session(authority: &Authority) -> Result<Option<Session>> {
    match load_session()? {
        Some(session) if session.is_fresh(SystemTime::now()) => Ok(Some(session)),
        Some(Session {
            refresh_token: Some(refresh_token),
            ..
        }) => match authority.refresh(CLIENT_ID, &refresh_token).await {
            Ok(session) => save_session(&session).map(|()| Some(session)),
            Err(occtoo::Error::Denied { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        },
        _ => Ok(None),
    }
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

fn keychain_entry() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .context("the OS keychain is not available")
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
}
