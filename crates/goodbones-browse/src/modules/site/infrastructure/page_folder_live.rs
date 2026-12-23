//! The page as `astro build` left it in a folder.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::modules::site::domain::ports::{Page, PageFile, SiteFailed};

pub struct PageFolderLive {
    root: PathBuf,
}

impl PageFolderLive {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn failed(&self, at: &Path, error: &std::io::Error) -> SiteFailed {
        SiteFailed(format!(
            "the page in {} cannot be read: {}: {error}",
            self.root.display(),
            at.display()
        ))
    }

    fn read(&self, folder: &Path, under: &str, out: &mut Vec<PageFile>) -> Result<(), SiteFailed> {
        let entries = std::fs::read_dir(folder).map_err(|error| self.failed(folder, &error))?;
        for entry in entries {
            let entry = entry.map_err(|error| self.failed(folder, &error))?;
            let at = entry.path();
            let path = format!("{under}{}", entry.file_name().to_string_lossy());
            // Through a link, as a copy of the folder would.
            let kind = std::fs::metadata(&at).map_err(|error| self.failed(&at, &error))?;
            if kind.is_dir() {
                self.read(&at, &format!("{path}/"), out)?;
            } else {
                let bytes = std::fs::read(&at).map_err(|error| self.failed(&at, &error))?;
                out.push(PageFile {
                    path,
                    bytes: Cow::Owned(bytes),
                });
            }
        }
        Ok(())
    }
}

impl Page for PageFolderLive {
    fn files(&self) -> Result<Vec<PageFile>, SiteFailed> {
        let mut out = Vec::new();
        self.read(&self.root, "", &mut out)?;
        out.sort_by(|a, b| a.path.cmp(&b.path));
        if out.iter().any(|one| one.path == "index.html") {
            Ok(out)
        } else {
            Err(SiteFailed(format!(
                "{} holds no built page: it has no index.html",
                self.root.display()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PageFolderLive;
    use crate::modules::site::domain::ports::Page;

    #[test]
    fn it_reads_every_file_under_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_astro")).unwrap();
        std::fs::write(dir.path().join("index.html"), "<html>").unwrap();
        std::fs::write(dir.path().join("_astro/a.js"), [0xff, 0x00]).unwrap();
        let files = PageFolderLive::new(dir.path()).files().unwrap();
        let paths: Vec<&str> = files.iter().map(|one| one.path.as_str()).collect();
        assert_eq!(paths, ["_astro/a.js", "index.html"]);
        assert_eq!(&*files[0].bytes, [0xff, 0x00]);
    }

    #[test]
    fn a_folder_with_no_page_is_refused_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let refused = |at: &std::path::Path| {
            let failed = PageFolderLive::new(at).files().unwrap_err();
            failed.to_string()
        };
        assert!(refused(dir.path()).ends_with("holds no built page: it has no index.html"));
        assert!(refused(&dir.path().join("gone")).contains("cannot be read"));
    }
}
