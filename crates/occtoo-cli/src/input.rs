use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

/// Reads the JSON input of a command that writes: from `file`, else from piped stdin. `None` in a
/// terminal, where the caller asks instead.
pub fn json_input<T: DeserializeOwned>(file: Option<&Path>) -> Result<Option<T>> {
    let text = match file {
        Some(path) => std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?,
        None if std::io::stdin().is_terminal() => return Ok(None),
        None => std::io::read_to_string(std::io::stdin()).context("could not read stdin")?,
    };
    if text.trim().is_empty() {
        bail!("no input: pipe a JSON document to stdin or pass --file <PATH>");
    }
    serde_json::from_str(&text)
        .map(Some)
        .context("the JSON input does not fit this command; see --help for the expected fields")
}

/// Whether there is a person to ask.
pub fn can_prompt() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Reads a JSON field that tells "left out" from `null`: `None` when the field is absent,
/// `Some(None)` when it is `null`. Use with `#[serde(default, deserialize_with = "explicit")]`.
pub fn explicit<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

/// Whether to go ahead with deleting something: `yes` was passed, or the person agrees to
/// `question`. Without a terminal, `--yes` is the only way.
pub fn confirmed(question: &str, yes: bool) -> Result<bool> {
    match yes {
        true => Ok(true),
        false if can_prompt() => Ok(cliclack::confirm(question)
            .initial_value(false)
            .interact()?),
        false => bail!("{question} Pass --yes to confirm"),
    }
}
