mod api;
mod auth;
mod commands {
    pub mod auth;
}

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
        default_value = "https://api.occtoo.com",
        global = true,
        hide = true
    )]
    pub api_url: String,
    #[arg(
        long,
        env = "OCCTOO_AUTH_URL",
        default_value = "https://auth.occtoo.com",
        global = true,
        hide = true
    )]
    pub auth_url: String,
}

#[derive(Subcommand)]
enum Command {
    /// Sign in, sign out and check credentials
    #[command(subcommand)]
    Auth(commands::auth::AuthCommand),
    /// Print a shell completion script
    Completions { shell: Shell },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Auth(command) => commands::auth::run(command, &cli.endpoints).await,
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "occtoo", &mut std::io::stdout());
            Ok(())
        }
    }
}
