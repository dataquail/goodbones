use std::collections::{BTreeMap, BTreeSet};

use crate::ports::{FileSystem, ReadError};

/// The files that exist, and what some of them say. A file staged by name alone exists and
/// cannot be read (`PermissionDenied`); a path with staged files under it is a folder.
#[derive(Debug, Clone, Default)]
pub struct FileSystemFake {
    paths: BTreeSet<String>,
    contents: BTreeMap<String, String>,
}

impl FileSystemFake {
    pub fn new<P, S>(present: P, contents: &[(&str, &str)]) -> Self
    where
        P: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut paths: BTreeSet<String> = present.into_iter().map(Into::into).collect();
        let mut texts = BTreeMap::new();
        for (path, text) in contents {
            paths.insert((*path).to_owned());
            texts.insert((*path).to_owned(), (*text).to_owned());
        }
        Self {
            paths,
            contents: texts,
        }
    }

    /// Stages one more file.
    #[must_use]
    pub fn with(mut self, path: &str, text: &str) -> Self {
        self.paths.insert(path.to_owned());
        self.contents.insert(path.to_owned(), text.to_owned());
        self
    }
}

impl FileSystem for FileSystemFake {
    fn exists(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    fn is_file(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        if let Some(text) = self.contents.get(path) {
            return Ok(text.clone());
        }
        let folder = format!("{path}/");
        if self.paths.iter().any(|one| one.starts_with(&folder)) {
            return Err(ReadError::IsADirectory);
        }
        if self.paths.contains(path) {
            return Err(ReadError::PermissionDenied);
        }
        Err(ReadError::NotFound)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let names: BTreeSet<String> = self
            .paths
            .iter()
            .filter_map(|one| one.strip_prefix(&prefix))
            .filter_map(|rest| rest.split('/').next())
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        names.into_iter().collect()
    }
}
