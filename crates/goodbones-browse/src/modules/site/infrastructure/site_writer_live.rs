//! A site written to a folder on disk.

use std::path::PathBuf;

use crate::modules::site::domain::ports::{SiteFailed, SiteWriter};

pub struct SiteWriterLive {
    root: PathBuf,
}

impl SiteWriterLive {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl SiteWriter for SiteWriterLive {
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), SiteFailed> {
        let at = self.root.join(path);
        let written = match at.parent() {
            Some(folder) => std::fs::create_dir_all(folder),
            None => Ok(()),
        }
        .and_then(|()| std::fs::write(&at, bytes));
        written.map_err(|error| SiteFailed(format!("could not write {}: {error}", at.display())))
    }
}

#[cfg(test)]
mod tests {
    use super::SiteWriterLive;
    use crate::modules::site::domain::ports::SiteWriter;

    #[test]
    fn it_makes_the_folders_and_writes_over_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let writer = SiteWriterLive::new(dir.path().join("out"));
        writer.write("a/b.json", b"one").unwrap();
        writer.write("a/b.json", b"two").unwrap();
        let text = std::fs::read_to_string(dir.path().join("out/a/b.json")).unwrap();
        assert_eq!(text, "two");
    }

    #[test]
    fn a_failure_names_the_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("out"), "a file").unwrap();
        let failed = SiteWriterLive::new(dir.path().join("out")).write("a.json", b"x");
        assert!(failed.unwrap_err().to_string().contains("a.json"));
    }
}
