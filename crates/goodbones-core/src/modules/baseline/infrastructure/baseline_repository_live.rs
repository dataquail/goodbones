//! The baseline on disk: read through the core's `FileSystem` port, as the loader reads every
//! file, and written with `std::fs` beside the manifest, in the TypeScript engine's bytes.

use std::path::PathBuf;

use crate::kernel::paths::resolve;
use crate::modules::baseline::domain::baseline::Baseline;
use crate::modules::baseline::domain::ports::{BaselineRepository, BaselineWriteFailed};
use crate::ports::FileSystem;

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
    fn find_one(&self, path: &str) -> Baseline {
        self.file_system
            .read_text(path)
            .map_or_else(|_| Baseline::default(), |text| Baseline::decode(&text))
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
            Baseline::default()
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
        assert_eq!(repository.find_one(".architecture-baseline.json"), baseline);
        assert!(
            repository
                .save("missing/dir/baseline.json", &baseline)
                .is_err()
        );
    }
}
