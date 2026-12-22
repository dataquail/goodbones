//! The disk, through the `ModuleFiles` port.

use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};

use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::kernel::paths;

use crate::ports::{ModuleFileError, ModuleFiles, Stamp};

pub struct ModuleFilesLive;

/// How many symlinks a path may go through, as the system bounds it.
const LINKS: usize = 40;

/// The path with the first symlink in it replaced by where that leads.
fn followed_once(path: &str) -> Option<String> {
    let mut at = PathBuf::new();
    let mut parts = Path::new(path).components();
    while let Some(part) = parts.next() {
        let folder = at.clone();
        at.push(part);
        if let Ok(target) = std::fs::read_link(&at) {
            let rest = parts.as_path().to_str()?;
            let target = paths::resolve(folder.to_str()?, target.to_str()?);
            return Some(paths::resolve(&target, rest));
        }
    }
    None
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "`io::ErrorKind` is `#[non_exhaustive]`, so a match on it cannot list every kind"
)]
fn failed(error: &std::io::Error) -> ModuleFileError {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => ModuleFileError::NotFound,
        _ => ModuleFileError::Other(error.to_string()),
    }
}

impl ModuleFiles for ModuleFilesLive {
    fn real_path(&self, path: &str) -> Result<String, ModuleFileError> {
        let real = std::fs::canonicalize(path).map_err(|error| failed(&error))?;
        real.into_os_string()
            .into_string()
            .map_err(|_| ModuleFileError::Other("its path is not UTF-8".to_owned()))
    }

    fn names_of(&self, path: &str) -> Vec<String> {
        std::iter::successors(Some(path.to_owned()), |one| followed_once(one))
            .take(LINKS)
            .collect()
    }

    fn read(&self, real: &str, limit: u64) -> Result<String, ModuleFileError> {
        // Looked at before it is opened: opening a pipe waits for a writer.
        let found = std::fs::metadata(real).map_err(|error| failed(&error))?;
        if !found.is_file() {
            return Err(ModuleFileError::NotAFile);
        }
        let mut bytes = Vec::new();
        File::open(real)
            .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
            .map_err(|error| failed(&error))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
            return Err(ModuleFileError::TooLarge(limit / (1024 * 1024)));
        }
        Ok(decode_text(&bytes))
    }

    fn stamp(&self, real: &str) -> Option<Stamp> {
        let found = std::fs::metadata(real).ok()?;
        Some(Stamp {
            modified: found.modified().ok(),
            size: found.len(),
        })
    }
}
