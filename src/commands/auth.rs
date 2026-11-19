use anyhow::{Result, bail};
use clap::Subcommand;
use reqwest::{Client, Method};

use crate::Endpoints;
use crate::api::{self, Api};
use crate::auth::{self, Source};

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
    let http = api::http_client()?;
    match command {
        AuthCommand::Login => login(&http, &endpoints.auth_url).await,
        AuthCommand::Logout => logout(),
        AuthCommand::Status => status(http, endpoints).await,
    }
}

async fn login(http: &Client, auth_url: &str) -> Result<()> {
    cliclack::intro("Sign in to Occtoo")?;
    let code = auth::start_device_login(http, auth_url).await?;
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
    match auth::finish_device_login(http, auth_url, &code).await {
        Ok(_) => {
            spinner.stop("Confirmed");
            cliclack::outro("Signed in")?;
            Ok(())
        }
        Err(error) => {
            spinner.error("Sign-in failed");
            Err(error)
        }
    }
}

fn logout() -> Result<()> {
    let message = if auth::delete_session()? {
        "Signed out"
    } else {
        "No stored session"
    };
    eprintln!("{message}");
    Ok(())
}

async fn status(http: Client, endpoints: &Endpoints) -> Result<()> {
    let source = auth::source(
        env("OCCTOO_CLIENT_ID"),
        env("OCCTOO_CLIENT_SECRET"),
        env("OCCTOO_API_KEY"),
    )?;
    let description = describe(&source);
    let Some(credential) = auth::credential(&http, &endpoints.auth_url, source).await? else {
        bail!(
            "not signed in: run `occtoo auth login`, or set OCCTOO_API_KEY, \
             or set OCCTOO_CLIENT_ID and OCCTOO_CLIENT_SECRET"
        );
    };
    let api = Api::new(http, endpoints.api_url.clone(), credential);
    api.send(api.request(Method::GET, "/v1/sources?limit=1"))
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
