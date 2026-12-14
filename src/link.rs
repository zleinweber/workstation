//! Inspect one bundle and describe the work needed to mirror it.

use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::config::Conflict;

/// A snapshot of one link action. Entries are ordered with parents before children.
#[derive(Debug, PartialEq, Eq)]
pub struct LinkPlan {
    pub entries: Vec<LinkOperation>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LinkOperation {
    CreateDirectory(PathBuf),
    Link {
        source: PathBuf,
        destination: PathBuf,
        disposition: LinkDisposition,
    },
    /// A blocked directory also blocks inspection of its target subtree.
    BlockedDirectory(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkDisposition {
    Create,
    Unchanged,
    BackupAndReplace,
    Conflict,
}

pub(crate) fn inspect(
    bundle_path: &Path,
    source: &Path,
    target: &Path,
    conflict: &Conflict,
) -> Result<LinkPlan, String> {
    let bundle = read_bundle(bundle_path, source)?;
    if !target.is_absolute() || target.components().any(|part| part == Component::ParentDir) {
        return Err(format!(
            "link target must be absolute and contain no '..': {}",
            target.display()
        ));
    }

    // Trailing slashes can cause symlink_metadata to follow a directory link.
    let target = target.components().collect::<PathBuf>();
    let mut plan = LinkPlan {
        entries: Vec::new(),
    };
    let ancestors: Vec<_> = target.ancestors().collect();
    for path in ancestors.into_iter().rev() {
        if !inspect_directory(path, source, &mut plan)? {
            return Ok(plan);
        }
    }

    inspect_entries(&bundle, &target, source, conflict, &mut plan)?;
    Ok(plan)
}

struct BundleEntry {
    path: PathBuf,
    children: Option<Vec<BundleEntry>>,
}

fn read_bundle(bundle_path: &Path, source: &Path) -> Result<Vec<BundleEntry>, String> {
    if !fs::symlink_metadata(bundle_path)
        .map_err(|error| path_error(bundle_path, error))?
        .is_dir()
    {
        return Err(format!(
            "bundle must be a real directory: {}",
            bundle_path.display()
        ));
    }
    let current_source =
        fs::canonicalize(bundle_path).map_err(|error| path_error(bundle_path, error))?;
    if current_source != source {
        return Err(format!(
            "bundle path changed since resolution: {}",
            bundle_path.display()
        ));
    }
    read_entries(source)
}

fn read_entries(directory: &Path) -> Result<Vec<BundleEntry>, String> {
    let mut children = fs::read_dir(directory)
        .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
        .map_err(|error| path_error(directory, error))?;
    children.sort_unstable_by_key(|entry| entry.file_name());
    children
        .into_iter()
        .map(|entry| {
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| path_error(&path, error))?;
            let children = if kind.is_dir() {
                Some(read_entries(&path)?)
            } else if kind.is_file() {
                None
            } else {
                return Err(format!(
                    "bundle entry must be a regular file or real directory: {}",
                    path.display()
                ));
            };
            Ok(BundleEntry { path, children })
        })
        .collect()
}

fn inspect_entries(
    entries: &[BundleEntry],
    target: &Path,
    bundle: &Path,
    conflict: &Conflict,
    plan: &mut LinkPlan,
) -> Result<(), String> {
    for entry in entries {
        let destination = target.join(entry.path.file_name().expect("directory entry has a name"));
        if let Some(children) = &entry.children {
            if inspect_directory(&destination, bundle, plan)? {
                inspect_entries(children, &destination, bundle, conflict, plan)?;
            }
        } else {
            ensure_outside_bundle(&destination, bundle)?;
            let disposition = match metadata(&destination)? {
                None => LinkDisposition::Create,
                Some(entry_type)
                    if entry_type.is_symlink()
                        && fs::canonicalize(&destination).as_deref().ok()
                            == Some(entry.path.as_path()) =>
                {
                    LinkDisposition::Unchanged
                }
                // Moving this entry would also move the bundle.
                Some(_) if bundle.starts_with(&destination) => LinkDisposition::Conflict,
                Some(_) => match conflict {
                    Conflict::Error => LinkDisposition::Conflict,
                    Conflict::Backup => LinkDisposition::BackupAndReplace,
                },
            };
            plan.entries.push(LinkOperation::Link {
                source: entry.path.clone(),
                destination,
                disposition,
            });
        }
    }
    Ok(())
}

fn inspect_directory(path: &Path, bundle: &Path, plan: &mut LinkPlan) -> Result<bool, String> {
    ensure_outside_bundle(path, bundle)?;
    match metadata(path)? {
        None => plan
            .entries
            .push(LinkOperation::CreateDirectory(path.to_owned())),
        Some(entry) if entry.is_dir() => {}
        Some(_) => {
            plan.entries
                .push(LinkOperation::BlockedDirectory(path.to_owned()));
            return Ok(false);
        }
    }
    Ok(true)
}

fn ensure_outside_bundle(path: &Path, bundle: &Path) -> Result<(), String> {
    if path.starts_with(bundle) {
        return Err(format!(
            "link destination overlaps the source bundle: {}",
            path.display()
        ));
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(path_error(path, error)),
    }
}

fn path_error(path: &Path, error: io::Error) -> String {
    format!("cannot inspect {}: {error}", path.display())
}
