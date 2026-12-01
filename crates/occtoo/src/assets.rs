use std::collections::BTreeMap;

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::sources::EntryValue;
use crate::{Client, Error};

/// A file to put behind an entry of a media source.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAsset {
    /// Key of the entry: letters, digits, `_` and `-`, unique in the source ignoring case.
    pub entry_key: String,
    /// Name of the file, as it will appear in its public address.
    pub filename: String,
    /// Values to set on the entry when registering: a value of `null` clears a property, and a
    /// property left out keeps its value. The source has to have every property named here.
    /// Leave empty when confirming an upload.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<EntryValue>,
}

/// Where to send the bytes of one asset. The address is signed: whoever has it can upload.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadLink {
    /// The address to upload to, with [`Client::upload`].
    pub upload_url: String,
    /// When the address stops working, as an RFC 3339 timestamp.
    pub expires_at: String,
}

/// The answer to registering assets: an upload link per entry key that was accepted.
#[derive(Deserialize)]
pub struct AssetLinks {
    /// Upload link by entry key.
    pub initialized: BTreeMap<String, UploadLink>,
    /// Why an entry key was refused, by entry key.
    pub failed: BTreeMap<String, String>,
}

/// How far an asset is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetStatus {
    /// Registered, and waiting for its file to be uploaded and confirmed.
    Initialized,
    /// The file is stored and has a public address.
    Completed,
    /// The file could not be processed.
    Failed,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// The state of one asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetState {
    /// How far the asset is.
    pub status: AssetStatus,
    /// Name of the stored file.
    pub filename: Option<String>,
    /// Media type of the stored file.
    pub mime_type: Option<String>,
    /// Size of the stored file in bytes.
    pub size: Option<u64>,
    /// Where the stored file can be fetched.
    pub public_url: Option<String>,
}

/// A file that was stored when its upload was confirmed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredFile {
    /// Name of the file.
    pub filename: String,
    /// Media type of the file.
    pub mime_type: String,
    /// Size in bytes.
    pub size: u64,
    /// Where the file can be fetched.
    pub public_url: String,
    /// Width in pixels, for an image.
    pub width: Option<u32>,
    /// Height in pixels, for an image.
    pub height: Option<u32>,
}

/// The answer to confirming uploads.
#[derive(Debug, Deserialize)]
pub struct CompletedAssets {
    /// The stored file by entry key.
    pub completed: BTreeMap<String, StoredFile>,
    /// Why an upload could not be confirmed, by entry key.
    pub failed: BTreeMap<String, String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Registration<'a> {
    folder_id: Option<&'a str>,
    assets: &'a [NewAsset],
}

#[derive(Serialize)]
struct Confirmation<'a> {
    assets: &'a [NewAsset],
}

impl Client {
    /// Registers assets in a media source and returns where to upload each file. An entry key
    /// that has no asset yet gets one, in `folder_id` or the root folder of the source. An entry
    /// key that has one loses its stored file and waits for the new one, in the folder it is in.
    /// At most 25 assets per call.
    ///
    /// Send each file with [`Client::upload`], then confirm with [`Client::complete_assets`].
    pub async fn replace_assets(
        &self,
        source_id: &str,
        folder_id: Option<&str>,
        assets: &[NewAsset],
    ) -> Result<AssetLinks, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "assets", source_id])
                .json(&Registration { folder_id, assets }),
        )
        .await
    }

    /// Confirms uploaded files, which stores them and gives them a public address. Each asset
    /// carries the filename it was registered under. At most 50 assets per call.
    ///
    /// Occtoo processes a confirmed file in the background: [`Client::asset_states`] reads
    /// [`AssetStatus::Initialized`] until it is done.
    pub async fn complete_assets(
        &self,
        source_id: &str,
        assets: &[NewAsset],
    ) -> Result<CompletedAssets, Error> {
        self.json(
            self.request(Method::POST, &["v1", "assets", source_id, "complete"])
                .json(&Confirmation { assets }),
        )
        .await
    }

    /// Reads the state of assets by entry key. A key that has no asset is left out of the
    /// answer. At most 50 keys per call.
    pub async fn asset_states(
        &self,
        source_id: &str,
        entry_keys: &[String],
    ) -> Result<BTreeMap<String, AssetState>, Error> {
        self.json(
            self.request(Method::GET, &["v1", "assets", source_id])
                .query(&keys(entry_keys)),
        )
        .await
    }

    /// Deletes assets and their stored files by entry key. At most 50 keys per call.
    pub async fn delete_assets(&self, source_id: &str, entry_keys: &[String]) -> Result<(), Error> {
        self.send(
            self.request(Method::DELETE, &["v1", "assets", source_id])
                .query(&keys(entry_keys)),
        )
        .await
        .map(|_| ())
    }
}

fn keys(entry_keys: &[String]) -> Vec<(&str, &str)> {
    entry_keys.iter().map(|key| ("key", key.as_str())).collect()
}
