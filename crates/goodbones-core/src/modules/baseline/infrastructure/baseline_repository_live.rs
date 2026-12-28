//! The baseline on disk: read through the core's `FileSystem` port, as the loader reads every
//! file, and written with `std::fs` beside the manifest, in the TypeScript engine's bytes.

use std::path::PathBuf;

use crate::kernel::paths::resolve;
use crate::modules::baseline::domain::baseline::Baseline;
use crate::modules::baseline::domain::ports::{
    BaselineRepository, BaselineUnreadable, BaselineWriteFailed,
};
use crate::ports::{FileSystem, ReadError};

pub struct BaselineRepositoryLive<'a> {
    file_system: &'a dyn FileSystem,
    repo_root: PathBuf,
}

impl<'a> BaselineRepositoryLive<'a> {
    /// `repo_root` is where a written baseline's relative path is resolved from; `file_system`
    /// reads with the same paths the loader does.
    pub fn new(file_system: &'a dyn FileSystem, repo_root: impl Into<PathBuf>) -> Self {
        Self {
            file_system,
            repo_root: repo_root.into(),
        }
    }
}

impl BaselineRepository for BaselineRepositoryLive<'_> {
    fn find_one(&self, path: &str) -> Result<Baseline, BaselineUnreadable> {
        let unreadable = |reason: String, invalid: bool| BaselineUnreadable {
            path: path.to_owned(),
            reason,
            invalid,
        };
        match self.file_system.read_text(path) {
            Ok(text) => Baseline::parse(&text).map_err(|why| unreadable(why.to_string(), true)),
            Err(ReadError::NotFound) => Ok(Baseline::default()),
            Err(error) => Err(unreadable(error.to_string(), false)),
        }
    }

    fn save(&self, path: &str, baseline: &Baseline) -> Result<(), BaselineWriteFailed> {
        let at = resolve(&self.repo_root.to_string_lossy(), path);
        std::fs::write(&at, baseline.serialize()).map_err(|error| BaselineWriteFailed {
            path: at.clone(),
            detail: error.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::BaselineRepositoryLive;
    use crate::modules::baseline::domain::baseline::Baseline;
    use crate::modules::baseline::domain::ports::BaselineRepository;
    use crate::ports::{FileSystem, ReadError};

    /// The disk under a root, as a host's live file system reads it.
    struct Disk(std::path::PathBuf);

    impl FileSystem for Disk {
        fn exists(&self, path: &str) -> bool {
            self.0.join(path).exists()
        }
        fn is_file(&self, path: &str) -> bool {
            self.0.join(path).is_file()
        }
        fn read_text(&self, path: &str) -> Result<String, ReadError> {
            std::fs::read_to_string(self.0.join(path)).map_err(|error| ReadError::of(&error))
        }
        fn list(&self, _dir: &str) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn a_saved_baseline_reads_back_and_is_the_oracles_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk(dir.path().to_path_buf());
        let repository = BaselineRepositoryLive::new(&disk, dir.path());
        assert_eq!(
            repository.find_one(".architecture-baseline.json"),
            Ok(Baseline::default())
        );

        let baseline = Baseline {
            version: 1,
            entries: vec!["graph|r|a.ts|a.ts ↔ b.ts".to_owned()],
        };
        repository
            .save(".architecture-baseline.json", &baseline)
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".architecture-baseline.json")).unwrap(),
            "{\n  \"version\": 1,\n  \"entries\": [\n    \"graph|r|a.ts|a.ts ↔ b.ts\"\n  ]\n}\n"
        );
        assert_eq!(
            repository.find_one(".architecture-baseline.json"),
            Ok(baseline.clone())
        );
        assert!(
            repository
                .save("missing/dir/baseline.json", &baseline)
                .is_err()
        );
    }

    /// Taken for empty by the host, but never in silence: the reason, in the oracle's words.
    #[cfg(unix)]
    #[test]
    fn a_baseline_that_is_there_and_cannot_be_read_says_why() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let disk = Disk(dir.path().to_path_buf());
        let repository = BaselineRepositoryLive::new(&disk, dir.path());
        let at = dir.path().join("baseline.json");
        let reason = |text: &str| {
            std::fs::write(&at, text).unwrap();
            repository.find_one("baseline.json").unwrap_err().reason
        };

        assert_eq!(reason("{"), "it is not JSON");
        assert_eq!(
            repository
                .find_one("baseline.json")
                .unwrap_err()
                .said_by_baseline(),
            "the baseline baseline.json cannot be read, so it is written anew from the tree: it is not JSON"
        );
        assert_eq!(
            reason("[]"),
            "it is not a baseline: it has no `entries` list"
        );

        std::fs::remove_file(&at).unwrap();
        std::fs::create_dir(&at).unwrap();
        assert_eq!(
            repository
                .find_one("baseline.json")
                .unwrap_err()
                .to_string(),
            "the baseline baseline.json cannot be read, so it carries nothing and every violation \
             reports: illegal operation on a directory"
        );
        let unreadable = repository.find_one("baseline.json").unwrap_err();
        assert_eq!(unreadable.said_by_baseline(), unreadable.to_string());
        std::fs::remove_dir(&at).unwrap();

        std::fs::write(&at, "{\"version\":1,\"entries\":[]}").unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o200)).unwrap();
        // Root reads a file whatever its mode says.
        if std::fs::read(&at).is_err() {
            assert_eq!(
                repository.find_one("baseline.json").unwrap_err().reason,
                "permission denied"
            );
        }
    }
}
