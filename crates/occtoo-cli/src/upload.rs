use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use occtoo::{AssetState, AssetStatus, SourceFolder};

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

/// Gives every file its entry key. Nothing is uploaded when a key cannot be made or two files
/// would share one, because the second would silently replace the first.
pub fn planned(files: Vec<LocalFile>, key_from: KeyFrom, key: Option<&str>) -> Result<Vec<Upload>> {
    if key.is_some() && files.len() > 1 {
        bail!("--key names one entry, but there are {} files", files.len());
    }
    let uploads = files
        .into_iter()
        .map(|file| {
            let filename = file
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .with_context(|| format!("`{}` has no usable file name", file.path.display()))?
                .to_owned();
            let key = match key {
                Some(key) => key.to_owned(),
                None => entry_key(&file, key_from).with_context(|| {
                    format!("could not make an entry key for `{}`", file.path.display())
                })?,
            };
            Ok(Upload {
                file,
                key,
                filename,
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
            "`{}` and `{}` would both get the entry key `{}`; pass --key-from path, or rename one",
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
        );
        let upload = &uploads.unwrap()[0];
        assert_eq!(upload.key, "sku-123");
        assert_eq!(upload.filename, "sku 123.jpg");
    }

    #[test]
    fn planned_key_from_path_includes_the_folders() {
        let files = vec![file("photos/shoes/front.jpg", &["photos", "shoes"])];
        let uploads = planned(files, KeyFrom::Path, None).unwrap();
        assert_eq!(uploads[0].key, "photos-shoes-front");
    }

    #[test]
    fn planned_two_files_with_one_key_are_rejected() {
        let files = vec![file("a/Front.jpg", &["a"]), file("b/front.png", &["b"])];
        let error = planned(files, KeyFrom::Name, None).unwrap_err().to_string();
        assert!(error.contains("--key-from path"), "{error}");
    }

    #[test]
    fn planned_key_for_several_files_is_rejected() {
        let files = vec![file("a.jpg", &[]), file("b.jpg", &[])];
        assert!(planned(files, KeyFrom::Name, Some("hero")).is_err());
    }

    #[test]
    fn action_same_name_and_size_is_skipped_unless_forced() {
        let upload = &planned(vec![file("a.jpg", &[])], KeyFrom::Name, None).unwrap()[0];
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
