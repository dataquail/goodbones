//! A tree with files planted over it, in memory: what `test` judges as if they were written.

use std::collections::{BTreeMap, BTreeSet};

use crate::kernel::ordering::compare_utf16;
use crate::kernel::paths;
use crate::ports::FileSystem;
use crate::ports::file_system::ReadError;

/// A tree of nothing, which an empty repository is.
pub struct FileSystemEmpty;

impl FileSystem for FileSystemEmpty {
    fn exists(&self, _: &str) -> bool {
        false
    }

    fn is_file(&self, _: &str) -> bool {
        false
    }

    fn read_text(&self, _: &str) -> Result<String, ReadError> {
        Err(ReadError::NotFound)
    }

    fn list(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

/// `tree` with some of its files written over, and some taken away.
pub struct FileSystemPlanted<'t> {
    repo_root: String,
    tree: &'t dyn FileSystem,
    /// By repo-relative path: the text, or `None` for a file that is not there.
    files: &'t BTreeMap<String, Option<String>>,
    /// Every name on the way to one: a path that ends in none of them is the tree's own.
    names: BTreeSet<&'t str>,
}

impl<'t> FileSystemPlanted<'t> {
    pub fn new(
        repo_root: &str,
        tree: &'t dyn FileSystem,
        files: &'t BTreeMap<String, Option<String>>,
    ) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            tree,
            files,
            names: files.keys().flat_map(|one| one.split('/')).collect(),
        }
    }

    /// A path from the root, `""` at it. Outside of it, as it is.
    fn relative(&self, path: &str) -> String {
        let absolute = paths::resolve(&self.repo_root, path);
        match absolute.strip_prefix(&self.repo_root) {
            Some("") => String::new(),
            Some(rest) => rest.strip_prefix('/').unwrap_or(&absolute).to_owned(),
            None => absolute,
        }
    }

    fn holds_beneath(&self, folder: &str) -> bool {
        let beneath = format!("{folder}/");
        self.files
            .range(beneath.clone()..)
            .take_while(|(path, _)| path.starts_with(&beneath))
            .any(|(_, text)| text.is_some())
    }

    /// Where a path was planted, or a file beneath it, when one was: also when the path goes to it
    /// through a link of the tree.
    fn planted_at(&self, path: &str) -> Option<String> {
        let path = self.relative(path);
        let name = path.rsplit('/').next().unwrap_or_default();
        if !self.names.contains(name) {
            return None;
        }
        let is_planted = |one: &str| self.files.contains_key(one) || self.holds_beneath(one);
        if is_planted(&path) {
            return Some(path);
        }
        // The nearest folder that the tree has, wherever it leads, and the rest as written.
        let mut folder = path.as_str();
        while let Some((above, _)) = folder.rsplit_once('/') {
            folder = above;
            if self.tree.exists(folder) {
                let real = self.tree.real_path(folder);
                let rest = path.strip_prefix(folder).unwrap_or_default();
                let real = format!("{real}{rest}");
                return is_planted(&real).then_some(real);
            }
        }
        None
    }
}

impl FileSystem for FileSystemPlanted<'_> {
    fn exists(&self, path: &str) -> bool {
        match self.planted_at(path) {
            Some(at) => match self.files.get(&at) {
                Some(text) => text.is_some(),
                None => true,
            },
            None => self.tree.exists(path),
        }
    }

    fn is_file(&self, path: &str) -> bool {
        match self.planted_at(path) {
            Some(at) => self.files.get(&at).is_some_and(Option::is_some),
            None => self.tree.is_file(path),
        }
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        match self.planted_at(path) {
            Some(at) => match self.files.get(&at) {
                Some(text) => text.clone().ok_or(ReadError::NotFound),
                None => Err(ReadError::IsADirectory),
            },
            None => self.tree.read_text(path),
        }
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let mut names = self.tree.list(dir);
        let at = self.planted_at(dir).unwrap_or_else(|| self.relative(dir));
        let beneath = if at.is_empty() { at } else { format!("{at}/") };
        let before = names.len();
        for (path, text) in self.files.range(beneath.clone()..) {
            let Some(rest) = path.strip_prefix(&beneath) else {
                break;
            };
            let name = rest.split('/').next().unwrap_or(rest);
            if text.is_none() {
                if name == rest {
                    names.retain(|one| one != name);
                }
            } else if !names.iter().any(|one| one == name) {
                names.push(name.to_owned());
            }
        }
        if names.len() != before {
            names.sort_by(|left, right| compare_utf16(left, right));
        }
        names
    }

    fn is_link(&self, path: &str) -> bool {
        self.tree.is_link(path)
    }

    fn real_path(&self, path: &str) -> String {
        self.planted_at(path)
            .unwrap_or_else(|| self.tree.real_path(path))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{FileSystemEmpty, FileSystemPlanted};
    use crate::infrastructure::FileSystemLive;
    use crate::ports::FileSystem;
    use crate::ports::file_system::ReadError;

    fn files(all: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        all.iter()
            .map(|(path, text)| ((*path).to_owned(), text.map(ToOwned::to_owned)))
            .collect()
    }

    #[test]
    fn it_answers_as_the_disk_would_were_the_files_written() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/deep")).unwrap();
        for (path, text) in [("src/a.ts", "a"), ("src/b.ts", "b"), ("src/deep/c.ts", "c")] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let disk = FileSystemLive::new(dir.path());
        let planted = files(&[
            ("new/one/d.ts", Some("d")),
            ("src/a.ts", Some("A")),
            ("src/b.ts", None),
            ("src/deep/c.ts", None),
        ]);
        let root = dir.path().to_string_lossy().into_owned();
        let fs = FileSystemPlanted::new(&root, &disk, &planted);

        assert_eq!(fs.read_text("src/a.ts").as_deref(), Ok("A"));
        assert_eq!(
            fs.read_text(&format!("{root}/src/a.ts")).as_deref(),
            Ok("A")
        );
        assert_eq!(fs.read_text("src/b.ts"), Err(ReadError::NotFound));
        assert_eq!(fs.read_text("new/one"), Err(ReadError::IsADirectory));
        assert!(fs.exists("new") && fs.exists("new/one/d.ts") && fs.exists("src"));
        assert!(!fs.exists("src/b.ts") && !fs.exists("new/two"));
        assert!(fs.is_file("new/one/d.ts") && fs.is_file("src/a.ts"));
        for one in [
            "new",
            "new/one",
            "src/deep",
            "src/b.ts",
            "new/one/D.ts",
            "src/A.ts",
        ] {
            assert!(!fs.is_file(one), "{one}");
        }
        assert_eq!(fs.list(""), ["new", "src"]);
        assert_eq!(fs.list("src"), ["a.ts", "deep"]);
        assert_eq!(fs.list("new/one"), ["d.ts"]);
        assert!(fs.list("src/deep").is_empty());
        assert_eq!(disk.read_text("src/a.ts").as_deref(), Ok("a"));
        assert!(!dir.path().join("new").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_leads_to_what_is_planted_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("packages/a")).unwrap();
        std::os::unix::fs::symlink("packages", dir.path().join("linked")).unwrap();
        let disk = FileSystemLive::new(dir.path());
        let planted = files(&[("packages/a/src/x.ts", Some("x"))]);
        let fs = FileSystemPlanted::new(&dir.path().to_string_lossy(), &disk, &planted);
        assert_eq!(fs.read_text("linked/a/src/x.ts").as_deref(), Ok("x"));
        assert_eq!(fs.real_path("linked/a/src/x.ts"), "packages/a/src/x.ts");
        assert!(fs.is_link("linked"));
    }

    #[test]
    fn over_nothing_there_is_only_what_is_planted() {
        let planted = files(&[("a.ts", Some("a"))]);
        let fs = FileSystemPlanted::new("/nowhere", &FileSystemEmpty, &planted);
        assert_eq!(fs.list("."), ["a.ts"]);
        assert!(!fs.exists("b.ts"));
    }
}
