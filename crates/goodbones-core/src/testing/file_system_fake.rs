use std::collections::{BTreeMap, BTreeSet};

use crate::ports::FileSystem;

/// The files that exist, and what some of them say. A file staged by name alone exists and
/// reads as nothing.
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

    fn read_text(&self, path: &str) -> Option<String> {
        self.contents.get(path).cloned()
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
