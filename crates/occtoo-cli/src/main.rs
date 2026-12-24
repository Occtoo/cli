mod commands {
    pub mod applications;
    pub mod auth;
    pub mod cards;
    pub mod demo;
    pub mod destinations;
    pub mod events;
    pub mod languages;
    pub mod lifecycles;
    pub mod managed_tags;
    pub mod media;
    pub mod relations;
    pub mod segments;
    pub mod selections;
    pub mod sources;
}
mod credentials;
mod identity;
mod import;
mod input;
mod output;
mod profiles;
mod rows;
mod upload;

use std::process::ExitCode;

use anyhow::Result;
use clap::{Args, CommandFactory, Parser, Subcommand};
use clap_complete::Shell;

#[derive(Parser)]
#[command(name = "occtoo", version, about)]
struct Cli {
    #[command(flatten)]
    endpoints: Endpoints,
    #[command(subcommand)]
    command: Command,
}

/// Service addresses. Overridable so tests can point the CLI at a local server.
#[derive(Args)]
pub struct Endpoints {
    #[arg(
        long,
        env = "OCCTOO_API_URL",
        default_value = occtoo::API_URL,
        global = true,
        hide = true
    )]
    pub api_url: String,
    #[arg(
        long,
        env = "OCCTOO_AUTH_URL",
        default_value = occtoo::AUTH_URL,
        global = true,
        hide = true
    )]
    pub auth_url: String,
}

#[derive(Subcommand)]
enum Command {
    /// Manage the applications (client id and secret) that call Occtoo
    #[command(subcommand, visible_alias = "apps")]
    Applications(commands::applications::ApplicationsCommand),
    /// Sign in, sign out and check credentials
    #[command(subcommand)]
    Auth(commands::auth::AuthCommand),
    /// Manage card definitions and search the entries of a card
    #[command(subcommand)]
    Cards(commands::cards::CardsCommand),
    /// Fill an organization with realistic demo data
    #[command(subcommand)]
    Demo(commands::demo::DemoCommand),
    /// Manage destinations: the APIs that publish card entries, their versions and endpoints
    #[command(subcommand)]
    Destinations(commands::destinations::DestinationsCommand),
    /// Watch and read what happens in the organization
    #[command(subcommand)]
    Events(commands::events::EventsCommand),
    /// Manage the languages of the organization
    #[command(subcommand)]
    Languages(commands::languages::LanguagesCommand),
    /// Manage the lifecycles of a card: steps and rules that tell how far an entry has come
    #[command(subcommand)]
    Lifecycles(commands::lifecycles::LifecyclesCommand),
    /// Manage managed tags and their values
    #[command(subcommand, visible_alias = "tags")]
    ManagedTags(commands::managed_tags::ManagedTagsCommand),
    /// Upload files to media sources and convert images
    #[command(subcommand)]
    Media(commands::media::MediaCommand),
    /// Manage relations: the links between the cards of two card definitions
    #[command(subcommand)]
    Relations(commands::relations::RelationsCommand),
    /// Manage the segments of a card: named selections of its entries
    #[command(subcommand)]
    Segments(commands::segments::SegmentsCommand),
    /// Manage selections: saved descriptions of cards, their properties and related cards
    #[command(subcommand)]
    Selections(commands::selections::SelectionsCommand),
    /// Create, change and look at sources
    #[command(subcommand)]
    Sources(commands::sources::SourcesCommand),
    /// Show who the CLI is signed in as: user, organization and roles
    Whoami {
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<output::Output>,
    },
    /// Print a shell completion script
    Completions { shell: Shell },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if is_cancelled(&error) => ExitCode::from(130),
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Applications(command) => {
            commands::applications::run(command, &cli.endpoints).await
        }
        Command::Auth(command) => commands::auth::run(command, &cli.endpoints).await,
        Command::Cards(command) => commands::cards::run(command, &cli.endpoints).await,
        Command::Demo(command) => commands::demo::run(command, &cli.endpoints).await,
        Command::Destinations(command) => {
            commands::destinations::run(command, &cli.endpoints).await
        }
        Command::Events(command) => commands::events::run(command, &cli.endpoints).await,
        Command::Languages(command) => commands::languages::run(command, &cli.endpoints).await,
        Command::Lifecycles(command) => commands::lifecycles::run(command, &cli.endpoints).await,
        Command::ManagedTags(command) => commands::managed_tags::run(command, &cli.endpoints).await,
        Command::Media(command) => commands::media::run(command, &cli.endpoints).await,
        Command::Relations(command) => commands::relations::run(command, &cli.endpoints).await,
        Command::Segments(command) => commands::segments::run(command, &cli.endpoints).await,
        Command::Selections(command) => commands::selections::run(command, &cli.endpoints).await,
        Command::Sources(command) => commands::sources::run(command, &cli.endpoints).await,
        Command::Whoami { output } => commands::auth::whoami(&cli.endpoints, output).await,
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "occtoo", &mut std::io::stdout());
            Ok(())
        }
    }
}

/// Whether the user backed out of a prompt with Esc or Ctrl-C.
fn is_cancelled(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::Interrupted)
}
