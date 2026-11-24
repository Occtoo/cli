use anyhow::{Context, Result, bail};
use comfy_table::Table;
use occtoo::{Client, NewFolder, SourceFolder};

use super::FoldersCommand;
use crate::Endpoints;
use crate::commands::auth;
use crate::input::confirmed;
use crate::output::{Output, print_json, short_time, table};
use crate::upload;

/// The most folders of a source that are read to find one by its path.
const FOLDER_LIMIT: usize = 5000;

pub(super) async fn run(command: FoldersCommand, endpoints: &Endpoints) -> Result<()> {
    let client = auth::client(endpoints).await?;
    match command {
        FoldersCommand::List {
            source,
            parent,
            limit,
            output,
        } => {
            let folders = client
                .list_source_folders(&source, parent.as_deref(), limit as usize)
                .await?;
            print_folders(&folders, output)
        }
        FoldersCommand::Create {
            source,
            path,
            name,
            parents,
            output,
        } => {
            let names = upload::path_names(&path);
            let folders = all(&client, &source).await?;
            let (_, missing) = upload::reach(&folders, &names)
                .with_context(|| format!("source `{source}` has no top folder"))?;
            match missing {
                [] => bail!("source `{source}` already has the folder `{path}`"),
                [_] => {}
                [above, ..] if !parents => bail!(
                    "source `{source}` has no folder `{above}` to create `{path}` in; pass \
                     --parents to create it too"
                ),
                _ => {}
            }
            let created = create_path(&client, &source, &folders, &names, name.as_deref()).await?;
            eprintln!("Created {} folder(s)", created.len());
            print_folders(&created, output)
        }
        FoldersCommand::Rename {
            source,
            path,
            name,
            output,
        } => {
            let folder = found(&all(&client, &source).await?, &source, &path)?;
            let renamed = client
                .rename_source_folder(&source, &folder.id, &name)
                .await?;
            eprintln!(
                "Renamed `{path}` to {name}. Its path stays {}",
                renamed.path
            );
            print_folders(&[renamed], output)
        }
        FoldersCommand::Move {
            source,
            path,
            into,
            output,
        } => {
            let folders = all(&client, &source).await?;
            let folder = found(&folders, &source, &path)?;
            let parent = found(&folders, &source, &into)?;
            let moved = client
                .move_source_folder(&source, &folder.id, &parent.id)
                .await?;
            eprintln!(
                "Moved `{path}` to {}. The entries in it get their new paths in the background.",
                moved.path
            );
            print_folders(&[moved], output)
        }
        FoldersCommand::Delete { source, path, yes } => {
            let folder = found(&all(&client, &source).await?, &source, &path)?;
            if folder.parent_id.is_none() {
                bail!(
                    "`{path}` is the top folder of `{source}`, which cannot be deleted; \
                     `occtoo sources purge {source}` removes every entry"
                );
            }
            let question = format!(
                "Delete folder `{path}` of source `{source}` with the folders in it and their entries?"
            );
            if !confirmed(&question, yes)? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client.delete_source_folder(&source, &folder.id).await?;
            eprintln!("Deleted folder {path}. Its entries are removed in the background.");
            Ok(())
        }
    }
}

/// Every folder of a source.
async fn all(client: &Client, source_id: &str) -> Result<Vec<SourceFolder>> {
    Ok(client
        .list_source_folders(source_id, None, FOLDER_LIMIT)
        .await?)
}

/// The folder at `path`, counted from the top of the source. `/` is the top folder itself.
fn found(folders: &[SourceFolder], source_id: &str, path: &str) -> Result<SourceFolder> {
    upload::folder(folders, &upload::path_names(path))
        .cloned()
        .with_context(|| {
            format!(
                "source `{source_id}` has no folder `{path}`; \
                 `occtoo sources folders list {source_id}` shows the folders"
            )
        })
}

/// Creates the folders along `names` that `folders` does not have yet, the upper ones first,
/// and gives the ones it created. `display_name` names the last one, when it differs from its
/// name in the path.
pub(in crate::commands) async fn create_path(
    client: &Client,
    source_id: &str,
    folders: &[SourceFolder],
    names: &[String],
    display_name: Option<&str>,
) -> Result<Vec<SourceFolder>> {
    let (reached, missing) = upload::reach(folders, names)
        .with_context(|| format!("source `{source_id}` has no top folder"))?;
    let mut parent_id = reached.id.clone();
    let mut created = Vec::with_capacity(missing.len());
    for (index, name) in missing.iter().enumerate() {
        let is_last = index + 1 == missing.len();
        let folder = NewFolder {
            parent_id,
            display_name: match (is_last, display_name) {
                (true, Some(display_name)) => display_name.to_owned(),
                _ => name.clone(),
            },
            safe_name: upload::safe_name(name).with_context(|| {
                format!("`{name}` has no letter or digit to make a folder path from")
            })?,
        };
        let folder = client
            .create_source_folder(source_id, &folder)
            .await
            .with_context(|| format!("could not create the folder `{name}`"))?;
        parent_id = folder.id.clone();
        created.push(folder);
    }
    Ok(created)
}

fn print_folders(folders: &[SourceFolder], output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(&folders),
        _ => {
            println!("{}", folders_table(folders));
            Ok(())
        }
    }
}

fn folders_table(folders: &[SourceFolder]) -> Table {
    let mut table = table(&["Path", "Name", "Id", "Updated (UTC)"]);
    table.add_rows(folders.iter().map(|folder| {
        vec![
            folder.path.clone(),
            folder.display_name.clone(),
            folder.id.clone(),
            short_time(&folder.updated_at),
        ]
    }));
    table
}
