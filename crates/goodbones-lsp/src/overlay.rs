//! The repository's files as the packs and the families read them: the disk, with the text of an
//! open document in place of its file's. What exists, and what a folder holds, is the disk's: a
//! document not yet saved is no file of the tree.

use std::cell::RefCell;
use std::collections::HashMap;

use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::paths;
use goodbones_core::ports::{FileSystem, ReadError};

pub(crate) struct Overlay {
    repo_root: String,
    /// It remembers what exists, so it is replaced before each evaluation.
    disk: RefCell<FileSystemLive>,
    open: RefCell<HashMap<String, String>>,
}

impl Overlay {
    pub(crate) fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            disk: RefCell::new(FileSystemLive::new(repo_root)),
            open: RefCell::new(HashMap::new()),
        }
    }

    /// Forgets what the disk answered.
    pub(crate) fn refresh(&self) {
        *self.disk.borrow_mut() = FileSystemLive::new(&self.repo_root);
    }

    /// Answers a repo-relative file with this text until it is closed.
    pub(crate) fn open(&self, file: &str, text: &str) {
        self.open
            .borrow_mut()
            .insert(file.to_owned(), text.to_owned());
    }

    pub(crate) fn close(&self, file: &str) {
        self.open.borrow_mut().remove(file);
    }
}

impl FileSystem for Overlay {
    fn exists(&self, path: &str) -> bool {
        self.disk.borrow().exists(path)
    }

    fn is_file(&self, path: &str) -> bool {
        self.disk.borrow().is_file(path)
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        let open = self.open.borrow();
        if !open.is_empty()
            && let Some(text) = open.get(path).or_else(|| open.get(&paths::normalize(path)))
        {
            return Ok(text.clone());
        }
        self.disk.borrow().read_text(path)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        self.disk.borrow().list(dir)
    }

    fn is_link(&self, path: &str) -> bool {
        self.disk.borrow().is_link(path)
    }

    fn real_path(&self, path: &str) -> String {
        self.disk.borrow().real_path(path)
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::ports::{FileSystem, ReadError};

    use super::Overlay;

    #[test]
    fn an_open_documents_text_wins_and_the_disk_says_what_there_is() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "disk").unwrap();
        let overlay = Overlay::new(&dir.path().to_string_lossy());
        overlay.open("a.rs", "typed");
        overlay.open("new.rs", "unsaved");
        assert_eq!(overlay.read_text("./a.rs").as_deref(), Ok("typed"));
        assert!(!overlay.exists("new.rs"));
        assert_eq!(overlay.list(""), ["a.rs"]);
        overlay.close("a.rs");
        assert_eq!(overlay.read_text("a.rs").as_deref(), Ok("disk"));

        std::fs::write(dir.path().join("new.rs"), "").unwrap();
        assert!(!overlay.exists("new.rs"));
        overlay.refresh();
        assert!(overlay.exists("new.rs"));
        assert_eq!(overlay.read_text("gone.rs"), Err(ReadError::NotFound));
    }
}
