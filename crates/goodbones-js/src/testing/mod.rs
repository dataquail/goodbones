//! A fake per port, for the tests of this crate and its hosts.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::ports::{Console, ModuleFileError, ModuleFiles, Stamp};

/// What a module printed.
#[derive(Default)]
pub struct ConsoleFake(Mutex<Vec<String>>);

impl ConsoleFake {
    pub fn printed(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Console for ConsoleFake {
    fn print(&self, text: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text.to_owned());
    }
}

/// Modules held in memory, each at its real path. Writing one gives it a new stamp.
#[derive(Default)]
pub struct ModuleFilesFake(Mutex<BTreeMap<String, (String, u64)>>);

impl ModuleFilesFake {
    pub fn new(files: &[(&str, &str)]) -> Self {
        let fake = Self::default();
        for (path, text) in files {
            fake.write(path, text);
        }
        fake
    }

    pub fn write(&self, path: &str, text: &str) {
        let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let version = files.get(path).map_or(0, |(_, version)| version + 1);
        files.insert(path.to_owned(), (text.to_owned(), version));
    }

    fn get<T>(
        &self,
        path: &str,
        ask: impl FnOnce(&(String, u64)) -> T,
    ) -> Result<T, ModuleFileError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .map(ask)
            .ok_or(ModuleFileError::NotFound)
    }
}

impl ModuleFiles for ModuleFilesFake {
    fn real_path(&self, path: &str) -> Result<String, ModuleFileError> {
        // The root of the files is a folder, and exists.
        let folder = format!("{path}/");
        let files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if files.contains_key(path) || files.keys().any(|one| one.starts_with(&folder)) {
            return Ok(path.to_owned());
        }
        Err(ModuleFileError::NotFound)
    }

    fn read(&self, real: &str, _limit: u64) -> Result<String, ModuleFileError> {
        self.get(real, |(text, _)| text.clone())
    }

    fn stamp(&self, real: &str) -> Option<Stamp> {
        self.get(real, |(text, version)| Stamp {
            modified: SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(*version)),
            size: text.len() as u64,
        })
        .ok()
    }
}
