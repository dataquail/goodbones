//! The disk, through the `FileSystem` port (`makeFileSystemLive`). A relative path is resolved
//! against the repository; an absolute one, which the manifest reader hands in, is read as it is.

#![expect(
    clippy::disallowed_methods,
    reason = "this is the adapter that reads the disk"
)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::kernel::js_text::decode_text;
use crate::kernel::paths::resolve;
use crate::ports::FileSystem;
use crate::ports::file_system::ReadError;

/// One run asks about the same sibling many times, so `exists` is memoised for the life of the
/// value, as the TypeScript one is for the life of the run.
pub struct FileSystemLive {
    repo_root: PathBuf,
    exists: RefCell<HashMap<String, bool>>,
    files: RefCell<HashMap<String, bool>>,
    /// The names in each folder that `is_file` looked in.
    names: RefCell<HashMap<String, HashSet<String>>>,
}

impl FileSystemLive {
    pub fn new(repo_root: impl Into<PathBuf>) -> Self {
        Self {
            repo_root: repo_root.into(),
            exists: RefCell::default(),
            files: RefCell::default(),
            names: RefCell::default(),
        }
    }

    fn holds(&self, folder: &str, name: &str) -> bool {
        if let Some(names) = self.names.borrow().get(folder) {
            return names.contains(name);
        }
        let names: HashSet<String> = self.list(folder).into_iter().collect();
        let holds = names.contains(name);
        self.names.borrow_mut().insert(folder.to_owned(), names);
        holds
    }

    /// Whether each name on the way to a path is in its folder as it is written.
    fn is_spelled(&self, path: &str) -> bool {
        let mut folder = String::new();
        path.split('/').all(|name| {
            let holds = self.holds(&folder, name);
            if !folder.is_empty() {
                folder.push('/');
            }
            folder.push_str(name);
            holds
        })
    }

    /// Where a path is read, `.` and `..` taken out of it as written (`path.resolve`): what a
    /// writer resolves the same way, it writes where this reads, whichever folders are there.
    fn at(&self, path: &str) -> PathBuf {
        let path = resolve(&self.repo_root.to_string_lossy(), path);
        PathBuf::from(path)
    }

    /// A path as it was written: taking `..` out of one would take the link before it out too.
    fn unresolved(&self, path: &str) -> PathBuf {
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

    fn is_file(&self, path: &str) -> bool {
        if let Some(known) = self.files.borrow().get(path) {
            return *known;
        }
        let answer = self.at(path).is_file() && self.is_spelled(path);
        self.files.borrow_mut().insert(path.to_owned(), answer);
        answer
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        std::fs::read(self.at(path))
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| ReadError::of(&error))
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.at(dir)).map_or_default(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        });
        names.sort_by(|left, right| crate::kernel::ordering::compare_utf16(left, right));
        names
    }

    fn is_link(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.unresolved(path)).is_ok_and(|found| found.is_symlink())
    }

    fn real_path(&self, path: &str) -> String {
        let real = self.unresolved(path).canonicalize().ok();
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
    fn a_file_has_its_own_name_and_a_folder_is_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Docs/deep.md")).unwrap();
        std::fs::write(dir.path().join("Docs/a.md"), "").unwrap();
        let fs = FileSystemLive::new(dir.path());
        assert!(fs.is_file("Docs/a.md"));
        for one in [
            "Docs/A.md",
            "docs/a.md",
            "Docs/deep.md",
            "Docs",
            "Docs/b.md",
            "no/a.md",
        ] {
            assert!(!fs.is_file(one), "{one}");
        }
    }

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
        // Node's words, as the TypeScript bin gives them.
        let not_a_directory = fs.read_text("src/a.ts/x").unwrap_err();
        assert_eq!(not_a_directory.to_string(), "not a directory");
        assert_eq!(
            not_a_directory.node_message("src/a.ts/x"),
            "Error: ENOTDIR: not a directory, open 'src/a.ts/x'"
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("loop", dir.path().join("loop")).unwrap();
            assert_eq!(
                fs.read_text("loop").unwrap_err().to_string(),
                "too many symbolic links encountered"
            );
        }
        assert_eq!(fs.list("src"), ["a.ts", "b.ts"]);
        assert!(fs.list("nowhere").is_empty());
        let absolute = dir.path().join("src/a.ts");
        assert_eq!(
            fs.read_text(&absolute.to_string_lossy()).as_deref(),
            Ok("a")
        );
    }

    #[test]
    fn a_path_is_resolved_as_written_whichever_folders_are_there() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("b")).unwrap();
        std::fs::write(dir.path().join("b/x"), "x").unwrap();
        let fs = FileSystemLive::new(dir.path());
        for at in ["a/../b", "./b", "b/../a/../b"] {
            assert_eq!(fs.read_text(&format!("{at}/x")).as_deref(), Ok("x"), "{at}");
            assert!(fs.exists(&format!("{at}/x")), "{at}");
            assert_eq!(fs.list(at), ["x"], "{at}");
        }
        let absolute = format!("{}/a/../b/x", dir.path().to_string_lossy());
        assert_eq!(fs.read_text(&absolute).as_deref(), Ok("x"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_before_the_folder_above_it_is_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("real/in")).unwrap();
        std::fs::write(dir.path().join("real/a"), "").unwrap();
        std::os::unix::fs::symlink("real/in", dir.path().join("link")).unwrap();
        std::os::unix::fs::symlink("in", dir.path().join("real/other")).unwrap();
        let fs = FileSystemLive::new(dir.path());
        assert_eq!(fs.real_path("link/../a"), "real/a");
        assert!(fs.is_link("link/../other"));
        // Read, the same path is `a`, which is not there: as Node reads it.
        assert_eq!(fs.read_text("link/../a"), Err(ReadError::NotFound));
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
