//! A tree read through the disk, watched for what it reads from outside itself: a manifest named
//! by an absolute path, an include, a file behind a link, the repository's own `node_modules`.
//! An answer that leaned on one is the tree's only for now.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use goodbones_core::kernel::paths::resolve;
use goodbones_core::ports::{FileSystem, ReadError};

pub struct WatchedTree<'f> {
    inner: &'f dyn FileSystem,
    root: String,
    real_root: Option<PathBuf>,
    strayed: Cell<bool>,
}

impl<'f> WatchedTree<'f> {
    pub fn new(inner: &'f dyn FileSystem, root: &str) -> Self {
        Self {
            inner,
            root: root.to_owned(),
            real_root: Path::new(root).canonicalize().ok(),
            strayed: Cell::new(false),
        }
    }

    /// Whether anything was asked for outside the tree.
    pub fn strayed(&self) -> bool {
        self.strayed.get()
    }

    /// Notes a path outside the tree, as it is written or as it is.
    fn watch(&self, path: &str) {
        if self.strayed.get() {
            return;
        }
        let at = PathBuf::from(resolve(&self.root, path));
        let inside = at.starts_with(&self.root)
            && match at.canonicalize() {
                Ok(real) => self
                    .real_root
                    .as_ref()
                    .is_some_and(|root| real.starts_with(root)),
                // What is not there was read from nowhere.
                Err(_) => true,
            };
        self.strayed.set(!inside);
    }
}

impl FileSystem for WatchedTree<'_> {
    fn exists(&self, path: &str) -> bool {
        self.watch(path);
        self.inner.exists(path)
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        self.watch(path);
        self.inner.read_text(path)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        self.watch(dir);
        self.inner.list(dir)
    }

    fn is_link(&self, path: &str) -> bool {
        self.inner.is_link(path)
    }

    fn real_path(&self, path: &str) -> String {
        self.inner.real_path(path)
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::infrastructure::FileSystemLive;
    use goodbones_core::ports::FileSystem as _;

    use super::WatchedTree;

    fn strayed(dir: &std::path::Path, ask: impl FnOnce(&WatchedTree<'_>)) -> bool {
        let root = dir.join("tree").to_string_lossy().into_owned();
        let live = FileSystemLive::new(&root);
        let watched = WatchedTree::new(&live, &root);
        ask(&watched);
        watched.strayed()
    }

    #[cfg(unix)]
    #[test]
    fn it_tells_a_path_outside_the_tree_however_it_is_reached() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(at.join("tree/src")).unwrap();
        std::fs::create_dir_all(at.join("tree-2")).unwrap();
        std::fs::write(at.join("tree/src/a"), "a").unwrap();
        std::fs::write(at.join("tree-2/b"), "b").unwrap();
        std::os::unix::fs::symlink(at.join("tree-2"), at.join("tree/link")).unwrap();

        assert!(!strayed(&at, |tree| {
            assert_eq!(tree.read_text("src/../src/a").as_deref(), Ok("a"));
            assert!(
                tree.read_text(&at.join("tree/src/a").to_string_lossy())
                    .is_ok()
            );
            assert!(!tree.exists("src/gone"));
            assert_eq!(tree.list("src"), ["a"]);
        }));
        for path in ["link/b", "../tree-2/b", "../gone"] {
            assert!(strayed(&at, |tree| drop(tree.read_text(path))), "{path}");
        }
        let absolute = at.join("tree-2/b").to_string_lossy().into_owned();
        assert!(strayed(&at, |tree| drop(tree.read_text(&absolute))));
    }
}
