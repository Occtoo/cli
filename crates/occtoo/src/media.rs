use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::client::NoFilter;
use crate::{Client, Error};

/// How an image is converted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionParameters {
    /// How the image is placed on the canvas.
    pub mode: ConversionMode,
    /// The longer side of the canvas in pixels, from 1 to 8000. `None` leaves the image at its
    /// own size. Required with [`ConversionMode::Crop`] and [`ConversionMode::Auto`].
    #[serde(default)]
    pub target_size: Option<u32>,
    /// The canvas as `width:height`, each a whole number from 1 to 100, for example `4:3`.
    /// Optional with [`ConversionMode::Fit`], where the API stores `1:1` when it's left out;
    /// required with the other modes.
    #[serde(default)]
    pub aspect_ratio: Option<String>,
    /// Padding on each side as a percentage of the image's longer side, from 0 to 100. Required
    /// with [`ConversionMode::FillBackground`], not allowed with the other modes.
    #[serde(default)]
    pub padding_percent: Option<u32>,
    /// The colour behind transparent areas and padding, as six hex digits without `#`.
    #[serde(default)]
    pub background: Option<String>,
    /// The file format of the result.
    pub output_format: ImageFormat,
    /// The quality of the result, from 1 to 100.
    pub quality: u32,
    /// Whether an image smaller than the canvas is scaled up. `true` needs `target_size`.
    /// Defaults to `false`.
    #[serde(default)]
    pub enlarge: bool,
    /// Whether edges that are fully transparent, or that exactly match the top-left pixel, are
    /// cut away. Defaults to `false`.
    #[serde(default)]
    pub trim: bool,
    /// The shorter side the result must at least have, in pixels, from 1 to 8000: the conversion
    /// fails when it would be smaller. `None` doesn't check the size.
    #[serde(default)]
    pub minimum_size: Option<u32>,
    /// Which metadata of the original the result keeps.
    #[serde(default)]
    pub metadata: ConversionMetadata,
    /// Which colour profile the result embeds. Its pixels are sRGB either way.
    #[serde(default)]
    pub color_profile: ColorProfile,
    /// Fields the API sent that this version doesn't know, sent back as they are.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

/// How an image is placed on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConversionMode {
    /// Scaled to fit inside the canvas, so one side can come out shorter.
    Fit,
    /// Fitted inside the canvas minus the padding, the rest filled with the background.
    FillBackground,
    /// Fills the canvas, cropped from the centre.
    Crop,
    /// Cropped when image and canvas have the same orientation, fitted otherwise.
    Auto,
    /// A mode this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// The file format of a converted image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageFormat {
    /// JPEG.
    Jpg,
    /// PNG.
    Png,
    /// WebP.
    Webp,
    /// A format this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Which metadata of the original a converted image keeps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConversionMetadata {
    /// Only the copyright and author fields. The default.
    #[default]
    Copyright,
    /// No metadata.
    None,
    /// A value this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Which colour profile a converted image embeds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorProfile {
    /// No profile; software that reads the image treats it as sRGB. The default.
    #[default]
    None,
    /// An sRGB profile.
    Srgb,
    /// A profile this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Conversion parameters stored under a name, to convert with by id.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionPreset {
    /// Identifier of the preset. Cannot be changed later.
    pub id: String,
    /// Display name.
    pub display_name: String,
    /// What the preset is for, as free text of at most 500 characters. `None` when it has none.
    #[serde(default)]
    pub description: Option<String>,
    /// Goes up by one every time the parameters change.
    pub version: u32,
    /// How the preset converts.
    pub parameters: ConversionParameters,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
}

/// A conversion preset to create.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewConversionPreset {
    /// Identifier: a lower-case letter, then lower-case letters, digits, `_` or `-`.
    pub id: String,
    /// Display name, 2 to 50 characters.
    pub display_name: String,
    /// What the preset is for, as free text of at most 500 characters. Optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How the preset converts.
    pub parameters: ConversionParameters,
}

/// The name, description and parameters of a conversion preset. Replaces what is there.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionPresetSettings {
    /// Display name, 2 to 50 characters.
    pub display_name: String,
    /// What the preset is for, as free text of at most 500 characters. Replaces the current
    /// one; `None` clears it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How the preset converts.
    pub parameters: ConversionParameters,
}

/// A started image conversion: where to upload the original. The address is signed.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageConversion {
    /// Identifier to convert the uploaded original by.
    pub id: String,
    /// The address to upload the original to, with [`Client::upload`].
    pub upload_url: String,
    /// When the address stops working, as an RFC 3339 timestamp.
    pub upload_expires_at: String,
    /// The original must be smaller than this many bytes.
    pub max_file_size: u64,
}

/// What to convert an uploaded original with.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Conversion {
    /// The current parameters of the preset with this id.
    Preset(String),
    /// These parameters.
    Parameters(ConversionParameters),
}

/// A queued conversion of an uploaded original. Read it with [`Client::conversion_job`] until it
/// is completed or failed.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageConversionJob {
    /// Identifier of the job.
    pub id: String,
    /// Where the job is.
    pub status: ConversionJobStatus,
    /// About how many queued jobs are ahead of this one, while it is queued. An estimate: 0 means
    /// it is next, 1000 means 1000 or more, and it can be missing.
    #[serde(default)]
    pub position: Option<u32>,
    /// When the job joined the queue, or joined it again to retry a failed attempt, as an RFC 3339
    /// timestamp.
    pub queued_at: String,
    /// The converted image, once the job is completed.
    #[serde(default)]
    pub result: Option<ConvertedImage>,
    /// Why the conversion failed, once the job has failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// Where a conversion job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConversionJobStatus {
    /// Waiting its turn behind other conversions.
    Queued,
    /// Being converted.
    Running,
    /// Finished: the converted image can be downloaded.
    Completed,
    /// Stopped with an error.
    Failed,
    /// A status this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// The converted image of a completed conversion job. The address is signed and stops working
/// after an hour; each read of the job signs a new one.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertedImage {
    /// The address to fetch the result from, with [`Client::download`].
    pub url: String,
    /// When the address stops working, as an RFC 3339 timestamp.
    pub expires_at: String,
    /// Name of the result: the name of the original with the extension of the output format.
    pub filename: String,
    /// Media type of the result.
    pub content_type: String,
    /// Size of the result in bytes.
    pub size: u64,
}

#[derive(Serialize)]
struct Original<'a> {
    filename: &'a str,
}

impl Client {
    /// Starts an image conversion for an original with this file name. Send the original with
    /// [`Client::upload`], then convert it with [`Client::convert_image`]. The original is kept
    /// for a day.
    pub async fn start_image_conversion(&self, filename: &str) -> Result<ImageConversion, Error> {
        self.json(
            self.request(Method::POST, &["v1", "image-conversions"])
                .json(&Original { filename }),
        )
        .await
    }

    /// Queues a conversion of an uploaded original and returns its job. Read the job with
    /// [`Client::conversion_job`] until it is completed or failed. One original can be converted
    /// any number of times.
    pub async fn convert_image(
        &self,
        id: &str,
        conversion: &Conversion,
    ) -> Result<ImageConversionJob, Error> {
        self.json(
            self.request(Method::POST, &["v1", "image-conversions", id, "convert"])
                .json(conversion),
        )
        .await
    }

    /// Reads a conversion job. Read it every one or two seconds until it is completed or failed.
    pub async fn conversion_job(&self, job_id: &str) -> Result<ImageConversionJob, Error> {
        self.json(self.request(Method::GET, &["v1", "image-conversions", "jobs", job_id]))
            .await
    }

    /// Lists the conversion presets, at most `max` of them.
    pub async fn list_conversion_presets(
        &self,
        max: usize,
    ) -> Result<Vec<ConversionPreset>, Error> {
        self.pages(&["v1", "conversion-presets"], &NoFilter {}, max)
            .await
    }

    /// Reads one conversion preset.
    pub async fn conversion_preset(&self, id: &str) -> Result<ConversionPreset, Error> {
        self.json(self.request(Method::GET, &["v1", "conversion-presets", id]))
            .await
    }

    /// Creates a conversion preset. Fails with status 409 when the id is taken.
    pub async fn create_conversion_preset(
        &self,
        preset: &NewConversionPreset,
    ) -> Result<ConversionPreset, Error> {
        self.json(
            self.request(Method::POST, &["v1", "conversion-presets"])
                .json(preset),
        )
        .await
    }

    /// Replaces the name, description and parameters of a conversion preset.
    pub async fn replace_conversion_preset(
        &self,
        id: &str,
        settings: &ConversionPresetSettings,
    ) -> Result<ConversionPreset, Error> {
        self.json(
            self.request(Method::PUT, &["v1", "conversion-presets", id])
                .json(settings),
        )
        .await
    }

    /// Deletes a conversion preset. Fails with status 409 while a card uses it.
    pub async fn delete_conversion_preset(&self, id: &str) -> Result<(), Error> {
        self.send(self.request(Method::DELETE, &["v1", "conversion-presets", id]))
            .await
            .map(|_| ())
    }
}
