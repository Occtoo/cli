use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::ValueEnum;
use occtoo::{AssetState, AssetStatus, EntryValue, PropertyType, SourceFolder, SourceProperty};
use serde_json::Value;

use crate::import::{self, Column, Row};

/// Properties the system keeps about a file, such as its size. They cannot be set.
const SYSTEM_PREFIX: &str = "occtoosys";

/// A file on this machine that is to be uploaded.
#[derive(Debug, Clone)]
pub struct LocalFile {
    pub path: PathBuf,
    /// The folders the file goes into, below the destination: `["photos", "spring"]`.
    pub folders: Vec<String>,
    pub size: u64,
}

/// A local file with the entry key and file name it gets in the source.
#[derive(Debug, Clone)]
pub struct Upload {
    pub file: LocalFile,
    pub key: String,
    pub filename: String,
    /// The row of the metadata file that is about this file.
    pub metadata: Option<MetadataRow>,
}

/// What a metadata file says: the properties its columns stand for, and one row per file.
#[derive(Debug, Default)]
pub struct Metadata {
    pub columns: Vec<Column>,
    pub rows: Vec<MetadataRow>,
}

/// One row of a metadata file.
#[derive(Debug, Clone)]
pub struct MetadataRow {
    /// Where the row is in the file, counted from 1.
    pub number: u64,
    /// The file the row is about: its name, or as much of its path as tells it apart.
    pub file: String,
    /// The entry key the file gets, when the row names one.
    pub key: Option<String>,
    pub cells: Vec<Value>,
}

/// What the entry key of a file is made from.
#[derive(Clone, Copy, ValueEnum)]
pub enum KeyFrom {
    /// The file name without its extension: `photos/shoes/front.jpg` gets `front`
    Name,
    /// The folders and the file name: `photos/shoes/front.jpg` gets `photos-shoes-front`
    Path,
}

/// What uploading a file does to the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// There is no asset with this key yet.
    New,
    /// There is one, and its file differs.
    Replace,
    /// There is one with a file of the same name and size.
    Skip,
}

/// Splits `<SOURCE>[/<FOLDER>...]` into the source id and the folder names.
pub fn destination(to: &str) -> Option<(&str, Vec<String>)> {
    let mut parts = to.split('/').filter(|part| !part.is_empty());
    let source = parts.next()?;
    Some((source, parts.map(str::to_owned).collect()))
}

/// Reads a metadata file from its rows, the header row first. Column `file` names the file a
/// row is about and column `key`, when there is one, its entry key; every other column is a
/// property, named as in an import file.
pub fn metadata(rows: Vec<Row>) -> Result<Metadata> {
    let mut rows = rows.into_iter();
    let header = rows.next().context("the metadata file is empty")?;
    let named = |name: &str| {
        header
            .cells
            .iter()
            .position(|cell| import::text(cell).eq_ignore_ascii_case(name))
    };
    let file = named("file").context(
        "the metadata file needs a column named `file` that tells which file a row is about",
    )?;
    let key = named("key");
    // The key is not a property: without its cell a row is read like one of an import file.
    let without_key = |cells: Vec<Value>| -> Vec<Value> {
        cells
            .into_iter()
            .enumerate()
            .map(|(index, cell)| match Some(index) == key {
                true => Value::Null,
                false => cell,
            })
            .collect()
    };
    let cell = |row: &Row, index: usize| row.cells.get(index).map(import::text).unwrap_or_default();
    let columns = import::columns(&without_key(header.cells.clone()), file).map_err(|errors| {
        anyhow!(
            "the header of the metadata file cannot be used:\n  {}",
            errors.join("\n  ")
        )
    })?;
    let rows = rows
        .map(|row| {
            let name = cell(&row, file);
            if name.is_empty() {
                bail!("row {} of the metadata file names no file", row.number);
            }
            Ok(MetadataRow {
                number: row.number,
                file: name,
                key: key.map(|key| cell(&row, key)).filter(|key| !key.is_empty()),
                cells: without_key(row.cells),
            })
        })
        .collect::<Result<_>>()?;
    Ok(Metadata { columns, rows })
}

/// The row that is about each file, in the order of `files`. A row fits the file whose path
/// ends with what the row names, so `front.jpg` and `shoes/front.jpg` both find
/// `photos/shoes/front.jpg`.
fn rows_of<'a>(
    files: &[LocalFile],
    rows: &'a [MetadataRow],
) -> Result<Vec<Option<&'a MetadataRow>>> {
    let fits = |file: &LocalFile, row: &MetadataRow| {
        file.path
            .ends_with(Path::new(row.file.trim_start_matches("./")))
    };
    let problems: Vec<String> = rows
        .iter()
        .filter_map(|row| {
            let found: Vec<String> = files
                .iter()
                .filter(|file| fits(file, row))
                .map(|file| file.path.display().to_string())
                .collect();
            match found.len() {
                1 => None,
                0 => Some(format!(
                    "row {}: `{}` is not among the files to upload",
                    row.number, row.file
                )),
                _ => Some(format!(
                    "row {}: `{}` fits several files ({}); write more of the path",
                    row.number,
                    row.file,
                    found.join(", ")
                )),
            }
        })
        .chain(files.iter().filter_map(|file| {
            let about: Vec<String> = rows
                .iter()
                .filter(|row| fits(file, row))
                .map(|row| row.number.to_string())
                .collect();
            (about.len() > 1).then(|| {
                format!(
                    "rows {} are all about `{}`",
                    about.join(", "),
                    file.path.display()
                )
            })
        }))
        .collect();
    if !problems.is_empty() {
        bail!(
            "the metadata file does not fit the files, nothing was uploaded:\n  {}",
            problems.join("\n  ")
        );
    }
    Ok(files
        .iter()
        .map(|file| rows.iter().find(|row| fits(file, row)))
        .collect())
}

/// Gives every file its entry key and the row of the metadata file that is about it. Nothing
/// is uploaded when a key cannot be made or two files would share one, because the second
/// would silently replace the first.
pub fn planned(
    files: Vec<LocalFile>,
    key_from: KeyFrom,
    key: Option<&str>,
    metadata: Option<&Metadata>,
) -> Result<Vec<Upload>> {
    if key.is_some() && files.len() > 1 {
        bail!("--key names one entry, but there are {} files", files.len());
    }
    let rows = rows_of(&files, metadata.map_or(&[], |metadata| &metadata.rows))?;
    let uploads = files
        .into_iter()
        .zip(rows)
        .map(|(file, row)| {
            let filename = file
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .with_context(|| format!("`{}` has no usable file name", file.path.display()))?
                .to_owned();
            let key = match row.and_then(|row| row.key.as_deref()).or(key) {
                Some(key) => key.to_owned(),
                None => entry_key(&file, key_from).with_context(|| {
                    format!("could not make an entry key for `{}`", file.path.display())
                })?,
            };
            Ok(Upload {
                file,
                key,
                filename,
                metadata: row.cloned(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let clash = uploads.iter().enumerate().find_map(|(index, upload)| {
        uploads
            .iter()
            .take(index)
            .find(|earlier| earlier.key.eq_ignore_ascii_case(&upload.key))
            .map(|earlier| (earlier, upload))
    });
    if let Some((first, second)) = clash {
        bail!(
            "`{}` and `{}` would both get the entry key `{}`; pass --key-from path, rename one, \
             or give them keys in a metadata file",
            first.file.path.display(),
            second.file.path.display(),
            second.key
        );
    }
    Ok(uploads)
}

/// An entry key allows letters, digits, `_` and `-`; everything else becomes `-`.
fn entry_key(file: &LocalFile, key_from: KeyFrom) -> Option<String> {
    let stem = file.path.file_stem()?.to_str()?;
    let folders = match key_from {
        KeyFrom::Name => &[][..],
        KeyFrom::Path => &file.folders[..],
    };
    let key: String = folders
        .iter()
        .map(String::as_str)
        .chain([stem])
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .map(|character| match character {
            character if character.is_ascii_alphanumeric() => character,
            '_' | '-' => character,
            _ => '-',
        })
        .collect();
    key.chars()
        .any(|character| character.is_ascii_alphanumeric())
        .then_some(key)
}

/// The values to set on the entry of every upload that gets any, by entry key: what `set`
/// gives every file (`property=value`, an empty value clears the property), then what the
/// upload's own row of the metadata file says. An empty cell of that row leaves a value as it
/// is. Fails with everything that is wrong, so that nothing is uploaded half described.
pub fn properties(
    uploads: &[Upload],
    columns: &[Column],
    set: &[String],
    source_properties: &[SourceProperty],
) -> Result<BTreeMap<String, Vec<EntryValue>>> {
    let known: BTreeMap<String, &SourceProperty> = source_properties
        .iter()
        .map(|property| (property.id.to_lowercase(), property))
        .collect();
    let split: Vec<Option<(&str, &str)>> = set.iter().map(|set| set.split_once('=')).collect();
    let malformed = set
        .iter()
        .zip(&split)
        .filter(|(_, split)| split.is_none())
        .map(|(set, _)| format!("--set takes <PROPERTY>=<VALUE>, not `{set}`"));
    // `--set` is read like a row of a file: its names as the header, its values as the cells.
    let (names, values): (Vec<Value>, Vec<Value>) = [("file", "")]
        .into_iter()
        .chain(split.iter().flatten().copied())
        .map(|(name, value)| (Value::from(name), Value::from(value)))
        .unzip();
    let set_columns = import::columns(&names, 0);
    let unknown = columns
        .iter()
        .chain(set_columns.iter().flatten())
        .filter(|column| !known.contains_key(&column.property.to_lowercase()))
        .map(|column| column.property.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|property| {
            format!(
                "the source has no property `{property}`; add it with \
                 `occtoo sources properties set`"
            )
        });
    let defaults = set_columns
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|set_columns| import::row_values(&values, set_columns, &known));
    let own: Vec<Result<Vec<EntryValue>, Vec<String>>> = uploads
        .iter()
        .map(|upload| match &upload.metadata {
            None => Ok(Vec::new()),
            Some(row) => import::row_values(&row.cells, columns, &known)
                .map(|values| {
                    values
                        .into_iter()
                        .filter(|value| !value.value.is_null())
                        .collect()
                })
                .map_err(|errors| {
                    errors
                        .into_iter()
                        .map(|error| format!("row {}: {error}", row.number))
                        .collect()
                }),
        })
        .collect();
    let problems: Vec<String> = malformed
        .chain(unknown)
        .chain(defaults.as_ref().err().into_iter().flatten().cloned())
        .chain(
            own.iter()
                .filter_map(|values| values.as_ref().err())
                .flatten()
                .cloned(),
        )
        .collect();
    if !problems.is_empty() {
        bail!(
            "the properties cannot be set, nothing was uploaded:\n  {}",
            problems.join("\n  ")
        );
    }
    let defaults = defaults.unwrap_or_default();
    Ok(uploads
        .iter()
        .zip(own)
        .map(|(upload, own)| {
            let own = own.unwrap_or_default();
            let same = |one: &EntryValue, other: &EntryValue| {
                one.id.eq_ignore_ascii_case(&other.id) && one.language == other.language
            };
            let values: Vec<EntryValue> = defaults
                .iter()
                .filter(|default| !own.iter().any(|value| same(default, value)))
                .cloned()
                .chain(own.iter().cloned())
                .collect();
            (upload.key.clone(), values)
        })
        .filter(|(_, values)| !values.is_empty())
        .collect())
}

/// The header of a metadata file to fill for a source: `file`, `key` and a column for every
/// property that can be set, one per language for a localized one. Also names the localized
/// properties that were left out because no language was given.
pub fn metadata_header(
    source_properties: &[SourceProperty],
    languages: &[String],
) -> (Vec<String>, Vec<String>) {
    let settable = || {
        source_properties
            .iter()
            .filter(|property| !property.id.to_lowercase().starts_with(SYSTEM_PREFIX))
    };
    let localized = |property: &SourceProperty| {
        matches!(
            property.kind,
            Some(PropertyType::LocalizedText | PropertyType::LocalizedList)
        )
    };
    let columns = settable().flat_map(|property| match localized(property) {
        true => languages
            .iter()
            .map(|language| format!("{}({language})", property.id))
            .collect(),
        false => vec![property.id.clone()],
    });
    let left_out = settable()
        .filter(|property| localized(property) && languages.is_empty())
        .map(|property| property.id.clone())
        .collect();
    let header = ["file".to_owned(), "key".to_owned()]
        .into_iter()
        .chain(columns)
        .collect();
    (header, left_out)
}

/// What uploading does, given the asset that is there now. `force` replaces a file even when
/// one of the same name and size is already stored.
pub fn action(upload: &Upload, current: Option<&AssetState>, force: bool) -> Action {
    match current {
        None => Action::New,
        Some(state)
            if !force
                && state.status == AssetStatus::Completed
                && state.filename.as_deref() == Some(upload.filename.as_str())
                && state.size == Some(upload.file.size) =>
        {
            Action::Skip
        }
        Some(_) => Action::Replace,
    }
}

/// The folder reached from the root of the source by going down `names`. A name matches the
/// display name or the name in paths, ignoring case.
pub fn folder<'a>(folders: &'a [SourceFolder], names: &[String]) -> Option<&'a SourceFolder> {
    let root = folders.iter().find(|folder| folder.parent_id.is_none())?;
    names.iter().try_fold(root, |parent, name| {
        folders.iter().find(|folder| {
            folder.parent_id.as_deref() == Some(parent.id.as_str())
                && (folder.display_name.eq_ignore_ascii_case(name)
                    || folder.safe_name.eq_ignore_ascii_case(name))
        })
    })
}

/// How far `names` leads from the root of the source: the folder that is reached, and the
/// names after it that have no folder yet.
pub fn reach<'a, 'b>(
    folders: &'a [SourceFolder],
    names: &'b [String],
) -> Option<(&'a SourceFolder, &'b [String])> {
    (0..=names.len())
        .rev()
        .find_map(|found| Some((folder(folders, names.get(..found)?)?, names.get(found..)?)))
}

/// The folder names in a path: `campaigns/spring` and `/campaigns/spring/` both name two.
pub fn path_names(path: &str) -> Vec<String> {
    path.split('/')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A folder name as it appears in paths: its letters and digits. `None` when it has none.
pub fn safe_name(name: &str) -> Option<String> {
    let safe: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    (!safe.is_empty()).then_some(safe)
}

/// The names that lead from the root of the source down to `folder`.
pub fn names(folders: &[SourceFolder], folder: &SourceFolder) -> Vec<String> {
    let parent = folder
        .parent_id
        .as_deref()
        .and_then(|id| folders.iter().find(|candidate| candidate.id == id));
    match parent {
        None => Vec::new(),
        Some(parent) => [names(folders, parent), vec![folder.display_name.clone()]].concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, folders: &[&str]) -> LocalFile {
        LocalFile {
            path: PathBuf::from(path),
            folders: folders.iter().map(|folder| (*folder).to_owned()).collect(),
            size: 10,
        }
    }

    fn source_folder(id: &str, parent: Option<&str>, name: &str) -> SourceFolder {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "parentId": parent,
            "displayName": name,
            "safeName": name.to_lowercase(),
            "path": "",
            "isSystem": parent.is_none(),
            "createdAt": "2026-11-19T20:58:35Z",
            "updatedAt": "2026-11-19T20:58:35Z"
        }))
        .unwrap()
    }

    fn state(filename: &str, size: u64) -> AssetState {
        AssetState {
            status: AssetStatus::Completed,
            filename: Some(filename.to_owned()),
            mime_type: None,
            size: Some(size),
            public_url: None,
        }
    }

    fn rows(lines: &[&[&str]]) -> Vec<Row> {
        lines
            .iter()
            .zip(1u64..)
            .map(|(cells, number)| Row {
                number,
                cells: cells.iter().map(|cell| Value::from(*cell)).collect(),
                done: number,
            })
            .collect()
    }

    fn property(id: &str, kind: PropertyType, delimiter: Option<&str>) -> SourceProperty {
        SourceProperty {
            id: id.to_owned(),
            display_name: id.to_owned(),
            description: None,
            kind: Some(kind),
            delimiter: delimiter.map(str::to_owned),
            state: "Active".to_owned(),
        }
    }

    #[test]
    fn planned_metadata_row_finds_its_file_by_the_end_of_the_path_and_sets_the_key() {
        let described = metadata(rows(&[
            &["title(en)", "Key", "File"],
            &["Front", "sku-1-front", "./shoes/front.jpg"],
        ]))
        .unwrap();
        let files = vec![
            file("photos/shoes/front.jpg", &["photos", "shoes"]),
            file("photos/hero.jpg", &["photos"]),
        ];

        let uploads = planned(files, KeyFrom::Name, None, Some(&described)).unwrap();

        assert_eq!(uploads[0].key, "sku-1-front");
        assert_eq!(uploads[0].metadata.as_ref().unwrap().number, 2);
        assert_eq!(uploads[1].key, "hero");
        assert!(uploads[1].metadata.is_none());
        assert_eq!(described.columns.len(), 1);
    }

    #[test]
    fn planned_metadata_row_without_one_file_is_rejected() {
        let described = metadata(rows(&[
            &["file"],
            &["front.jpg"],
            &["gone.jpg"],
            &["shoes/front.jpg"],
        ]))
        .unwrap();
        let files = vec![
            file("a/shoes/front.jpg", &["a", "shoes"]),
            file("a/boots/front.jpg", &["a", "boots"]),
        ];

        let error = planned(files, KeyFrom::Path, None, Some(&described))
            .unwrap_err()
            .to_string();

        assert!(
            error.contains("row 2: `front.jpg` fits several files"),
            "{error}"
        );
        assert!(
            error.contains("row 3: `gone.jpg` is not among the files"),
            "{error}"
        );
        assert!(
            error.contains("rows 2, 4 are all about `a/shoes/front.jpg`"),
            "{error}"
        );
    }

    #[test]
    fn metadata_without_a_file_column_is_rejected() {
        let error = metadata(rows(&[&["name", "title"]]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("`file`"), "{error}");
    }

    #[test]
    fn properties_row_wins_over_set_and_an_empty_cell_leaves_the_value() {
        let described = metadata(rows(&[
            &["file", "title(en)", "tags", "photographer"],
            &["a.jpg", "Front", "x|y", ""],
            &["b.jpg", "", "", "Bo"],
        ]))
        .unwrap();
        let files = vec![file("a.jpg", &[]), file("b.jpg", &[]), file("c.jpg", &[])];
        let uploads = planned(files, KeyFrom::Name, None, Some(&described)).unwrap();
        let source = [
            property("title", PropertyType::LocalizedText, None),
            property("tags", PropertyType::List, Some("|")),
            property("photographer", PropertyType::Text, None),
            property("license", PropertyType::Text, None),
        ];
        let set = ["photographer=Ann".to_owned(), "license=".to_owned()];

        let values = properties(&uploads, &described.columns, &set, &source).unwrap();

        assert_eq!(
            serde_json::to_value(&values).unwrap(),
            serde_json::json!({
                "a": [
                    { "id": "photographer", "value": "Ann" },
                    { "id": "license", "value": null },
                    { "id": "title", "value": "Front", "language": "en" },
                    { "id": "tags", "value": ["x", "y"] }
                ],
                "b": [
                    { "id": "license", "value": null },
                    { "id": "photographer", "value": "Bo" }
                ],
                "c": [
                    { "id": "photographer", "value": "Ann" },
                    { "id": "license", "value": null }
                ]
            })
        );
    }

    #[test]
    fn properties_lists_everything_that_is_wrong() {
        let described = metadata(rows(&[
            &["file", "width", "colour"],
            &["a.jpg", "wide", "red"],
        ]))
        .unwrap();
        let uploads = planned(
            vec![file("a.jpg", &[])],
            KeyFrom::Name,
            None,
            Some(&described),
        )
        .unwrap();
        let source = [property("width", PropertyType::Integer, None)];
        let set = ["nonsense".to_owned()];

        let error = properties(&uploads, &described.columns, &set, &source)
            .unwrap_err()
            .to_string();

        assert!(error.contains("not `nonsense`"), "{error}");
        assert!(error.contains("no property `colour`"), "{error}");
        assert!(
            error.contains("row 2: width: `wide` is not a whole number"),
            "{error}"
        );
    }

    #[test]
    fn metadata_header_has_a_column_per_language_and_no_system_properties() {
        let source = [
            property("occtoosysfilename", PropertyType::Text, None),
            property("title", PropertyType::LocalizedText, None),
            property("tags", PropertyType::List, None),
        ];
        let languages = ["en".to_owned(), "sv".to_owned()];

        assert_eq!(
            metadata_header(&source, &languages).0,
            ["file", "key", "title(en)", "title(sv)", "tags"]
        );
        assert_eq!(
            metadata_header(&source, &[]),
            (
                vec!["file".to_owned(), "key".to_owned(), "tags".to_owned()],
                vec!["title".to_owned()]
            )
        );
    }

    #[test]
    fn destination_splits_source_and_folders() {
        assert_eq!(
            destination("images/campaigns/spring"),
            Some(("images", vec!["campaigns".to_owned(), "spring".to_owned()]))
        );
        assert_eq!(destination("images"), Some(("images", vec![])));
        assert_eq!(destination("/"), None);
    }

    #[test]
    fn planned_key_is_the_file_name_without_extension() {
        let uploads = planned(
            vec![file("photos/sku 123.jpg", &["photos"])],
            KeyFrom::Name,
            None,
            None,
        );
        let upload = &uploads.unwrap()[0];
        assert_eq!(upload.key, "sku-123");
        assert_eq!(upload.filename, "sku 123.jpg");
    }

    #[test]
    fn planned_key_from_path_includes_the_folders() {
        let files = vec![file("photos/shoes/front.jpg", &["photos", "shoes"])];
        let uploads = planned(files, KeyFrom::Path, None, None).unwrap();
        assert_eq!(uploads[0].key, "photos-shoes-front");
    }

    #[test]
    fn planned_two_files_with_one_key_are_rejected() {
        let files = vec![file("a/Front.jpg", &["a"]), file("b/front.png", &["b"])];
        let error = planned(files, KeyFrom::Name, None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("--key-from path"), "{error}");
    }

    #[test]
    fn planned_key_for_several_files_is_rejected() {
        let files = vec![file("a.jpg", &[]), file("b.jpg", &[])];
        assert!(planned(files, KeyFrom::Name, Some("hero"), None).is_err());
    }

    #[test]
    fn action_same_name_and_size_is_skipped_unless_forced() {
        let upload = &planned(vec![file("a.jpg", &[])], KeyFrom::Name, None, None).unwrap()[0];
        assert_eq!(action(upload, None, false), Action::New);
        assert_eq!(
            action(upload, Some(&state("a.jpg", 10)), false),
            Action::Skip
        );
        assert_eq!(
            action(upload, Some(&state("a.jpg", 11)), false),
            Action::Replace
        );
        assert_eq!(
            action(upload, Some(&state("a.jpg", 10)), true),
            Action::Replace
        );
    }

    #[test]
    fn folder_goes_down_by_name_ignoring_case() {
        let folders = [
            source_folder("root", None, "Images"),
            source_folder("f1", Some("root"), "Campaigns"),
            source_folder("f2", Some("f1"), "Spring"),
        ];
        let path = ["campaigns".to_owned(), "SPRING".to_owned()];
        assert_eq!(
            folder(&folders, &path).map(|folder| folder.id.as_str()),
            Some("f2")
        );
        assert_eq!(
            folder(&folders, &[]).map(|folder| folder.id.as_str()),
            Some("root")
        );
        assert!(folder(&folders, &["missing".to_owned()]).is_none());
        assert_eq!(names(&folders, &folders[2]), ["Campaigns", "Spring"]);
    }
}
