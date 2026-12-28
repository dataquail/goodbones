//! The disk, and every path that was asked of it, there or not: what a host that reads it again
//! has to watch.

use std::cell::RefCell;
use std::collections::BTreeSet;

use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::ports::{FileSystem, ReadError};

pub(crate) struct FileSystemRecorded {
    disk: FileSystemLive,
    /// As they were asked for.
    asked: RefCell<BTreeSet<String>>,
    listed: RefCell<BTreeSet<String>>,
}

fn note(all: &RefCell<BTreeSet<String>>, path: &str) {
    let mut all = all.borrow_mut();
    if !all.contains(path) {
        all.insert(path.to_owned());
    }
}

impl FileSystemRecorded {
    pub(crate) fn new(repo_root: &str) -> Self {
        Self {
            disk: FileSystemLive::new(repo_root),
            asked: RefCell::default(),
            listed: RefCell::default(),
        }
    }

    pub(crate) fn asked(&self) -> BTreeSet<String> {
        self.asked.borrow().clone()
    }

    /// The folders whose names were asked for.
    pub(crate) fn listed(&self) -> BTreeSet<String> {
        self.listed.borrow().clone()
    }
}

impl FileSystem for FileSystemRecorded {
    fn exists(&self, path: &str) -> bool {
        note(&self.asked, path);
        self.disk.exists(path)
    }

    fn is_file(&self, path: &str) -> bool {
        note(&self.asked, path);
        self.disk.is_file(path)
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        note(&self.asked, path);
        self.disk.read_text(path)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        note(&self.listed, dir);
        self.disk.list(dir)
    }

    fn is_link(&self, path: &str) -> bool {
        note(&self.asked, path);
        self.disk.is_link(path)
    }

    fn real_path(&self, path: &str) -> String {
        note(&self.asked, path);
        self.disk.real_path(path)
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::ports::FileSystem;

    use super::FileSystemRecorded;

    #[test]
    fn it_answers_as_the_disk_does_and_keeps_what_was_asked() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "text").unwrap();
        let recorded = FileSystemRecorded::new(&dir.path().to_string_lossy());
        assert_eq!(recorded.read_text("a").as_deref(), Ok("text"));
        assert!(recorded.read_text("b").is_err());
        assert!(!recorded.exists("c"));
        assert!(!recorded.is_link("d"));
        assert_eq!(recorded.real_path("e"), "e");
        assert_eq!(recorded.list(""), ["a"]);
        assert_eq!(
            recorded.asked(),
            ["a", "b", "c", "d", "e"].map(str::to_owned).into()
        );
        assert_eq!(recorded.listed(), [String::new()].into());
    }
}
