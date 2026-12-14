//! Resolve ordered actions for describe and future execution commands.

use std::path::{Path, PathBuf};

use crate::config::{Action, Conflict};
use crate::context::{resolve_source, resolve_target};
use crate::link::{LinkPlan, inspect};
use crate::recipe::LoadedRecipe;

#[derive(Debug)]
pub enum ResolvedAction<'a> {
    Link {
        id: &'a str,
        source: PathBuf,
        /// The declared path before canonicalization, used to detect a symlink at the bundle root.
        bundle_path: PathBuf,
        target: PathBuf,
        conflict: &'a Conflict,
    },
}

impl ResolvedAction<'_> {
    /// Inspect the resolved link action without creating directories, links, or backups.
    pub fn inspect_link(&self) -> Result<LinkPlan, String> {
        let Self::Link {
            id,
            source,
            bundle_path,
            target,
            conflict,
        } = self;
        inspect(bundle_path, source, target, conflict)
            .map_err(|error| format!("action {id:?}: {error}"))
    }
}

pub fn resolve_actions<'a>(
    loaded: &'a LoadedRecipe,
    home: Option<&Path>,
) -> Result<Vec<ResolvedAction<'a>>, String> {
    loaded
        .recipe
        .actions
        .iter()
        .map(|action| match action {
            Action::Link {
                id,
                source,
                target,
                conflict,
            } => {
                let context =
                    |error| format!("recipe {}, action {id:?}: {error}", loaded.path.display());
                Ok(ResolvedAction::Link {
                    id,
                    source: resolve_source(&loaded.repository, Path::new(source))
                        .map_err(context)?,
                    bundle_path: loaded
                        .repository
                        .join(Path::new(source).components().collect::<PathBuf>()),
                    target: resolve_target(Path::new(target), home).map_err(context)?,
                    conflict,
                })
            }
        })
        .collect()
}
