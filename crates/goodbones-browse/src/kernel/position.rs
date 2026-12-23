//! Where in the manifest's files a value was written, as the page links to it.

use goodbones_core::kernel::manifest_path::{ManifestLocator, Segment};
use goodbones_core::kernel::paths::dirname;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Position {
    /// The manifest file it is in, repo-relative.
    pub file: String,
    /// 1-based, as editors count.
    pub line: usize,
    pub column: usize,
}

/// The manifest as it was read: its path, repo-relative, and what places a value in it. A module
/// manifest has no positions.
#[derive(Clone, Copy)]
pub struct WrittenManifest<'m> {
    pub path: &'m str,
    pub locate: Option<&'m ManifestLocator>,
}

impl WrittenManifest<'_> {
    pub fn position(&self, path: &[Segment]) -> Option<Position> {
        let found = self.locate?(path)?;
        let file = match found.file {
            None => self.path.to_owned(),
            // An included file is named from the root manifest's folder.
            Some(file) => match dirname(self.path).as_str() {
                "" | "." => file,
                folder => format!("{folder}/{file}"),
            },
        };
        Some(Position {
            file,
            line: found.line,
            column: found.column,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use goodbones_core::kernel::manifest_path::{ManifestLocator, ManifestPosition};
    use goodbones_core::manifest_path;

    use super::WrittenManifest;

    #[test]
    fn an_included_file_is_named_from_the_repository() {
        let locate: ManifestLocator = Rc::new(|path| {
            (!path.is_empty()).then(|| ManifestPosition {
                line: 3,
                column: 5,
                file: (path.len() > 1).then(|| "parts/src.yaml".to_owned()),
            })
        });
        let file_of = |path: &str, at: &[_]| {
            let written = WrittenManifest {
                path,
                locate: Some(&locate),
            };
            written.position(at).map(|one| one.file)
        };
        let root = manifest_path!["tree"];
        let included = manifest_path!["tree", "src/"];
        assert_eq!(file_of("a.yaml", &root).as_deref(), Some("a.yaml"));
        assert_eq!(
            file_of("a.yaml", &included).as_deref(),
            Some("parts/src.yaml")
        );
        assert_eq!(
            file_of("conf/a.yaml", &included).as_deref(),
            Some("conf/parts/src.yaml")
        );
        assert_eq!(file_of("a.yaml", &[]), None);
    }
}
