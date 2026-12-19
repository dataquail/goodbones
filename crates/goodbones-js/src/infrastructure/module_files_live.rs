//! The disk, through the `ModuleFiles` port.

use std::fs::File;
use std::io::{ErrorKind, Read as _};

use goodbones_core::ports::decode_text;

use crate::ports::{ModuleFileError, ModuleFiles, Stamp};

pub struct ModuleFilesLive;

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
