use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use comfy_table::Table;
use occtoo::{Language, Languages};

use super::auth;
use crate::Endpoints;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, table};

#[derive(Subcommand)]
pub enum LanguagesCommand {
    /// List the languages of the organization
    List {
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Add a language, or change the name of one; --default makes it the default language
    #[command(
        after_help = "A language code is 1 to 10 letters, digits, `_` or `-`, and its case matters: it \
        has to be the code source entries carry.\n\n\
        Examples:\n  \
        occtoo languages set sv --name Swedish\n  \
        occtoo languages set en --default"
    )]
    Set {
        /// Language code, for example `en`
        code: String,
        /// Readable name of the language
        #[arg(long)]
        name: Option<String>,
        /// Make it the default language
        #[arg(long)]
        default: bool,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Remove languages
    ///
    /// The data in a removed language stays, and the language comes back by itself when a
    /// source receives entries in it.
    Remove {
        /// Language codes
        #[arg(required = true)]
        codes: Vec<String>,
        /// Remove without asking
        #[arg(long, short)]
        yes: bool,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
    /// Replace every language at once: JSON through --file or stdin
    #[command(
        after_help = "JSON input, in the shape `occtoo languages list --output json` prints. A language \
        left out is removed:\n  \
        {\"defaultLanguage\": \"en\", \"items\": [{\"code\": \"en\", \"name\": \"English\"}, {\"code\": \"sv\"}]}"
    )]
    Replace {
        /// Read the languages from this JSON file
        #[arg(long, short)]
        file: Option<PathBuf>,
        /// Remove languages that are left out without asking
        #[arg(long, short)]
        yes: bool,
        /// Output format
        #[arg(long, short, value_enum)]
        output: Option<Output>,
    },
}

pub async fn run(command: LanguagesCommand, endpoints: &Endpoints) -> Result<()> {
    match command {
        LanguagesCommand::List { output } => {
            print_languages(&auth::client(endpoints).await?.languages().await?, output)
        }
        LanguagesCommand::Set {
            code,
            name,
            default,
            output,
        } => {
            let client = auth::client(endpoints).await?;
            let changed = with_language(client.languages().await?, &code, name, default);
            let saved = client.replace_languages(&changed).await?;
            eprintln!("Saved language {code}");
            print_languages(&saved, output)
        }
        LanguagesCommand::Remove { codes, yes, output } => {
            let client = auth::client(endpoints).await?;
            let changed = without(client.languages().await?, &codes)?;
            if !confirmed(&format!("Remove the languages {}?", codes.join(", ")), yes)? {
                eprintln!("Nothing removed");
                return Ok(());
            }
            let saved = client.replace_languages(&changed).await?;
            eprintln!("Removed {}", codes.join(", "));
            print_languages(&saved, output)
        }
        LanguagesCommand::Replace { file, yes, output } => {
            let wanted: Languages = json_input(file.as_deref())?.context(
                "the languages come as JSON through --file or stdin; see --help for the shape",
            )?;
            let client = auth::client(endpoints).await?;
            let removed = removed(&client.languages().await?, &wanted);
            let question = format!("Remove the languages {}?", removed.join(", "));
            if !removed.is_empty() && !confirmed(&question, yes)? {
                eprintln!("Nothing changed");
                return Ok(());
            }
            let saved = client.replace_languages(&wanted).await?;
            eprintln!("Saved {} languages", saved.items.len());
            print_languages(&saved, output)
        }
    }
}

/// `languages` with the language `code` added, or renamed when `name` is given, and made the
/// default when `default` is set.
fn with_language(
    languages: Languages,
    code: &str,
    name: Option<String>,
    default: bool,
) -> Languages {
    let known = languages.items.iter().any(|language| language.code == code);
    let added = (!known).then(|| Language {
        code: code.to_owned(),
        name: name.clone(),
    });
    Languages {
        default_language: match default {
            true => Some(code.to_owned()),
            false => languages.default_language,
        },
        items: languages
            .items
            .into_iter()
            .map(|language| match (language.code == code, &name) {
                (true, Some(name)) => Language {
                    name: Some(name.clone()),
                    ..language
                },
                _ => language,
            })
            .chain(added)
            .collect(),
    }
}

/// `languages` without the languages `codes`. Fails for a code that is not there, and for
/// the default language, which another one has to replace first.
fn without(languages: Languages, codes: &[String]) -> Result<Languages> {
    if let Some(unknown) = codes.iter().find(|code| {
        !languages
            .items
            .iter()
            .any(|language| language.code == **code)
    }) {
        bail!("there is no language `{unknown}`; `occtoo languages list` shows them");
    }
    if let Some(default) = languages
        .default_language
        .as_ref()
        .filter(|default| codes.contains(default))
    {
        bail!(
            "`{default}` is the default language: make another one the default first with \
             `occtoo languages set <CODE> --default`"
        );
    }
    Ok(Languages {
        default_language: languages.default_language,
        items: languages
            .items
            .into_iter()
            .filter(|language| !codes.contains(&language.code))
            .collect(),
    })
}

/// The codes of the languages `current` has and `wanted` leaves out.
fn removed(current: &Languages, wanted: &Languages) -> Vec<String> {
    current
        .items
        .iter()
        .filter(|language| !wanted.items.iter().any(|kept| kept.code == language.code))
        .map(|language| language.code.clone())
        .collect()
}

fn print_languages(languages: &Languages, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(languages),
        _ => {
            println!("{}", languages_table(languages));
            Ok(())
        }
    }
}

fn languages_table(languages: &Languages) -> Table {
    let mut table = table(&["Code", "Name", "Default"]);
    table.add_rows(languages.items.iter().map(|language| {
        let default = languages.default_language.as_deref() == Some(language.code.as_str());
        vec![
            language.code.clone(),
            language.name.clone().unwrap_or_default(),
            match default {
                true => "yes".to_owned(),
                false => String::new(),
            },
        ]
    }));
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn languages() -> Languages {
        serde_json::from_value(serde_json::json!({
            "defaultLanguage": "en",
            "items": [{ "code": "en", "name": "English" }, { "code": "sv", "name": null }]
        }))
        .unwrap()
    }

    #[test]
    fn with_language_adds_a_new_one_and_renames_a_known_one() {
        let added = with_language(languages(), "de", Some("German".to_owned()), true);
        assert_eq!(added.default_language.as_deref(), Some("de"));
        assert_eq!(added.items.len(), 3);
        assert_eq!(added.items[2].name.as_deref(), Some("German"));

        let renamed = with_language(languages(), "sv", Some("Swedish".to_owned()), false);
        assert_eq!(renamed.default_language.as_deref(), Some("en"));
        assert_eq!(renamed.items.len(), 2);
        assert_eq!(renamed.items[1].name.as_deref(), Some("Swedish"));
    }

    #[test]
    fn with_language_known_code_without_name_keeps_its_name() {
        let unchanged = with_language(languages(), "en", None, false);
        assert_eq!(unchanged, languages());
    }

    #[test]
    fn without_refuses_the_default_language_and_unknown_codes() {
        assert_eq!(
            without(languages(), &["sv".to_owned()])
                .unwrap()
                .items
                .len(),
            1
        );
        let default = without(languages(), &["en".to_owned()])
            .unwrap_err()
            .to_string();
        assert!(default.contains("--default"), "{default}");
        assert!(without(languages(), &["de".to_owned()]).is_err());
    }

    #[test]
    fn removed_names_what_the_new_list_leaves_out() {
        let wanted = Languages {
            default_language: None,
            items: vec![Language {
                code: "sv".to_owned(),
                name: None,
            }],
        };
        assert_eq!(removed(&languages(), &wanted), ["en"]);
    }
}
