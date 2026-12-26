//! A git that answers what it was given.

use std::collections::HashMap;

use goodbones_core::ports::FileSystem;
use goodbones_core::ports::file_system::ReadError;

use crate::kernel::stamps::sorted_unique;
use crate::modules::ledgers::domain::git::{Commit, Diff};
use crate::modules::ledgers::domain::ports::clients::{GitClient, GitFailed, MaterializedTree};

struct Files<'f>(&'f HashMap<String, String>);

impl FileSystem for Files<'_> {
    fn exists(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    fn is_file(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        self.0.get(path).cloned().ok_or(ReadError::NotFound)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let inside = self.0.keys().filter_map(|path| {
            let rest = path.strip_prefix(dir)?.strip_prefix('/')?;
            rest.split('/').next().map(ToOwned::to_owned)
        });
        sorted_unique(inside)
    }
}

/// The one commit it knows is `HEAD`, whose sha is `head`.
#[derive(Default)]
pub struct GitFake {
    pub diff: Diff,
    /// The files at `head`.
    pub files: HashMap<String, String>,
    pub commits: Vec<Commit>,
}

impl GitClient for GitFake {
    fn commit_of(&self, named: &str) -> Result<String, GitFailed> {
        match named {
            "HEAD" | "head" => Ok("head".to_owned()),
            _ => Err(GitFailed::NoCommit(named.to_owned())),
        }
    }

    fn diff(&self, base: Option<&str>) -> Result<Diff, GitFailed> {
        Ok(Diff {
            base: base.map(ToOwned::to_owned),
            against: self.commit_of(base.unwrap_or("HEAD"))?,
            ..self.diff.clone()
        })
    }

    fn tree_at<'g>(&'g self, _: &'g str) -> Box<dyn FileSystem + 'g> {
        Box::new(Files(&self.files))
    }

    fn materialize(&self, commit: &str) -> Result<MaterializedTree, GitFailed> {
        Ok(MaterializedTree {
            root: format!("/{commit}"),
            kept: Box::new(()),
        })
    }

    fn commits_touching(&self, _: &[String], _: Option<&str>) -> Result<Vec<Commit>, GitFailed> {
        Ok(self.commits.clone())
    }

    fn state_files(&self) -> Vec<String> {
        Vec::new()
    }
}
