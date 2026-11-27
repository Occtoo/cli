use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::{Client, Error};

/// The languages of the organization and its default language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Languages {
    /// Code of the default language, one of `items`. Card exports use it when no language is
    /// given. `None` when none is set.
    pub default_language: Option<String>,
    /// The languages, ordered by code.
    pub items: Vec<Language>,
}

/// One language of the organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    /// Language code as source entries carry it, for example `en`. Case matters.
    pub code: String,
    /// Readable name. `None` for a language that was added by itself from source entries.
    #[serde(default)]
    pub name: Option<String>,
}

impl Client {
    /// Reads the languages of the organization.
    pub async fn languages(&self) -> Result<Languages, Error> {
        self.json(self.request(Method::GET, &["v1", "languages"]))
            .await
    }

    /// Replaces the languages of the organization and its default language. A language left
    /// out is removed: data in it stays, and it comes back only when a source receives entries
    /// in it. Read the languages first, so that one added in the meantime is not lost.
    pub async fn replace_languages(&self, languages: &Languages) -> Result<Languages, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "languages"])
                .json(languages),
        )
        .await
    }
}
