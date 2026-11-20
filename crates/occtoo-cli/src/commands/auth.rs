use std::io::IsTerminal;

use anyhow::{Result, bail};
use clap::Subcommand;
use occtoo::{Authority, Client, Credential, Session, SourceFilter};

use crate::Endpoints;
use crate::credentials::{self, CLIENT_ID, Source};
use crate::identity::{self, Method};
use crate::output::{Output, print_json};

const PRODUCT: &str = concat!("occtoo-cli/", env!("CARGO_PKG_VERSION"));
const NOT_SIGNED_IN: &str = "not signed in: run `occtoo auth login`, or set OCCTOO_API_KEY, \
                             or set OCCTOO_CLIENT_ID and OCCTOO_CLIENT_SECRET";

#[derive(Subcommand)]
pub enum AuthCommand {
    /// Sign in through the browser
    Login,
    /// Remove the stored session
    Logout,
    /// Show which credentials are in use and check them against the API
    Status,
}

pub async fn run(command: AuthCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        AuthCommand::Login => login(endpoints).await,
        AuthCommand::Logout => logout(),
        AuthCommand::Status => status(endpoints).await,
    }
}

/// Builds the API client every other command uses. Signs the user in through the browser when
/// no credential is configured and there is a terminal to do it in.
pub async fn client(endpoints: &Endpoints) -> Result<Client> {
    let http = occtoo::http_client(PRODUCT)?;
    let authority = Authority::new(http.clone(), endpoints.auth_url.clone());
    let credential = match credentials::resolve(&authority, source_from_env()?).await? {
        Some(credential) => credential,
        None if std::io::stdin().is_terminal() => {
            Credential::Bearer(sign_in(&authority).await?.access_token)
        }
        None => bail!(NOT_SIGNED_IN),
    };
    Ok(Client::new(http, &endpoints.api_url, credential)?)
}

async fn login(endpoints: &Endpoints) -> Result<()> {
    let authority = Authority::new(occtoo::http_client(PRODUCT)?, endpoints.auth_url.clone());
    sign_in(&authority).await.map(|_| ())
}

async fn sign_in(authority: &Authority) -> Result<Session> {
    cliclack::intro("Sign in to Occtoo")?;
    let code = authority.start_device_login(CLIENT_ID).await?;
    let url = code
        .verification_uri_complete
        .as_deref()
        .unwrap_or(&code.verification_uri);
    cliclack::note(
        "Confirm this code in your browser",
        format!("{}\n{url}", code.user_code),
    )?;
    // Best effort: the URL is printed above for when no browser can be opened.
    let _ = open::that_detached(url);
    let spinner = cliclack::spinner();
    spinner.start("Waiting for confirmation");
    match authority.finish_device_login(CLIENT_ID, &code).await {
        Ok(session) => {
            spinner.stop("Confirmed");
            credentials::save_session(&session)?;
            cliclack::outro("Signed in")?;
            Ok(session)
        }
        Err(error) => {
            spinner.error("Sign-in failed");
            Err(error.into())
        }
    }
}

fn logout() -> Result<()> {
    let message = if credentials::delete_session()? {
        "Signed out"
    } else {
        "No stored session"
    };
    eprintln!("{message}");
    Ok(())
}

async fn status(endpoints: &Endpoints) -> Result<()> {
    let http = occtoo::http_client(PRODUCT)?;
    let authority = Authority::new(http.clone(), endpoints.auth_url.clone());
    let source = source_from_env()?;
    let description = describe(&source);
    let Some(credential) = credentials::resolve(&authority, source).await? else {
        bail!(NOT_SIGNED_IN);
    };
    Client::new(http, &endpoints.api_url, credential)?
        .list_sources(&SourceFilter::default(), 1)
        .await?;
    println!("Authenticated {description}");
    Ok(())
}

/// Prints who the CLI is signed in as, read from the access token. Calls no Occtoo API.
pub async fn whoami(endpoints: &Endpoints, output: Option<Output>) -> Result<()> {
    let authority = Authority::new(occtoo::http_client(PRODUCT)?, endpoints.auth_url.clone());
    let source = source_from_env()?;
    let method = match &source {
        Source::Application { .. } => Method::Application,
        Source::ApiKey(_) => Method::ApiKey,
        Source::User => Method::User,
    };
    let Some(credential) = credentials::resolve(&authority, source).await? else {
        bail!(NOT_SIGNED_IN);
    };
    let claims = match &credential {
        Credential::Bearer(token) => identity::claims(token),
        Credential::ApiKey(_) => None,
    };
    let identity = identity::identity(method, claims);
    match output {
        Some(Output::Json) => print_json(&identity),
        _ => {
            println!("{}", identity::identity_table(&identity));
            Ok(())
        }
    }
}

fn source_from_env() -> Result<Source> {
    credentials::source(
        env("OCCTOO_CLIENT_ID"),
        env("OCCTOO_CLIENT_SECRET"),
        env("OCCTOO_API_KEY"),
    )
}

fn describe(source: &Source) -> String {
    match source {
        Source::Application { client_id, .. } => format!("as application {client_id}"),
        Source::ApiKey(_) => "with an API key".to_owned(),
        Source::User => "as the signed-in user".to_owned(),
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}
