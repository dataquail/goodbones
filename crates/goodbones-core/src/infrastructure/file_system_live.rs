//! The disk, through the `FileSystem` port (`makeFileSystemLive`). A relative path is resolved
//! against the repository; an absolute one, which the manifest reader hands in, is read as it is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::ports::FileSystem;
use crate::ports::file_system::{ReadError, decode_text};

/// One run asks about the same sibling many times, so `exists` is memoised for the life of the
/// value, as the TypeScript one is for the life of the run.
pub struct FileSystemLive {
    repo_root: PathBuf,
    exists: RefCell<HashMap<String, bool>>,
}

impl FileSystemLive {
    pub fn new(repo_root: impl Into<PathBuf>) -> Self {
        Self {
            repo_root: repo_root.into(),
            exists: RefCell::new(HashMap::new()),
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        if Path::new(path).is_absolute() {
            PathBuf::from(path)
        } else {
            self.repo_root.join(path)
        }
    }
}

impl FileSystem for FileSystemLive {
    fn exists(&self, path: &str) -> bool {
        if let Some(known) = self.exists.borrow().get(path) {
            return *known;
        }
        let answer = self.at(path).exists();
        self.exists.borrow_mut().insert(path.to_owned(), answer);
        answer
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        std::fs::read(self.at(path))
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| ReadError::of(&error))
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.at(dir))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort_by(|left, right| crate::kernel::ordering::compare_utf16(left, right));
        names
    }

    fn is_link(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.at(path)).is_ok_and(|found| found.is_symlink())
    }

    fn real_path(&self, path: &str) -> String {
        let real = self.at(path).canonicalize().ok();
        let root = self.repo_root.canonicalize().ok();
        real.zip(root)
            .and_then(|(real, root)| {
                let inside = real.strip_prefix(root).ok()?;
                Some(inside.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| path.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::FileSystemLive;
    use crate::ports::FileSystem;
    use crate::ports::file_system::ReadError;

    #[test]
    fn it_reads_lists_and_answers_existence_under_the_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/b.ts"), "b").unwrap();
        std::fs::write(dir.path().join("src/a.ts"), "a").unwrap();
        let fs = FileSystemLive::new(dir.path());

        assert!(fs.exists("src/a.ts"));
        assert!(!fs.exists("src/c.ts"));
        assert_eq!(fs.read_text("src/b.ts").as_deref(), Ok("b"));
        assert_eq!(fs.read_text("src/c.ts"), Err(ReadError::NotFound));
        assert_eq!(fs.read_text("src"), Err(ReadError::IsADirectory));
        assert_eq!(fs.list("src"), ["a.ts", "b.ts"]);
        assert!(fs.list("nowhere").is_empty());
        let absolute = dir.path().join("src/a.ts");
        assert_eq!(
            fs.read_text(&absolute.to_string_lossy()).as_deref(),
            Ok("a")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_told_from_the_folder_it_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("real")).unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("real/up")).unwrap();
        let fs = FileSystemLive::new(dir.path());
        assert!(fs.is_link("real/up"));
        assert!(!fs.is_link("real"));
        assert!(!fs.is_link("nowhere"));
        std::fs::write(dir.path().join("real/a"), "").unwrap();
        assert_eq!(fs.real_path("real/up/real/a"), "real/a");
        assert_eq!(fs.real_path("nowhere/a"), "nowhere/a");
    }

    #[test]
    fn existence_is_memoised_for_the_life_of_the_value() {
        let dir = tempfile::tempdir().unwrap();
        let fs = FileSystemLive::new(dir.path());
        assert!(!fs.exists("late.ts"));
        std::fs::write(dir.path().join("late.ts"), "").unwrap();
        assert!(!fs.exists("late.ts"));
        assert!(FileSystemLive::new(dir.path()).exists("late.ts"));
    }
}
