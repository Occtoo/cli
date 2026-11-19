use anyhow::{Result, bail};
use clap::Subcommand;
use occtoo::{Authority, Client};

use crate::Endpoints;
use crate::credentials::{self, CLIENT_ID, Source};

const PRODUCT: &str = concat!("occtoo-cli/", env!("CARGO_PKG_VERSION"));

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

async fn login(endpoints: &Endpoints) -> Result<()> {
    let authority = Authority::new(occtoo::http_client(PRODUCT)?, endpoints.auth_url.clone());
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
            Ok(())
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
    let source = credentials::source(
        env("OCCTOO_CLIENT_ID"),
        env("OCCTOO_CLIENT_SECRET"),
        env("OCCTOO_API_KEY"),
    )?;
    let description = describe(&source);
    let Some(credential) = credentials::resolve(&authority, source).await? else {
        bail!(
            "not signed in: run `occtoo auth login`, or set OCCTOO_API_KEY, \
             or set OCCTOO_CLIENT_ID and OCCTOO_CLIENT_SECRET"
        );
    };
    Client::new(http, endpoints.api_url.clone(), credential)
        .get("/v1/sources?limit=1")
        .await?;
    println!("Authenticated {description}");
    Ok(())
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
