//! A baseline repository in memory: what `find_one` answers, and every `save`.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::modules::baseline::domain::baseline::Baseline;
use crate::modules::baseline::domain::ports::{BaselineRepository, BaselineWriteFailed};

#[derive(Debug, Default)]
pub struct BaselineRepositoryFake {
    files: RefCell<BTreeMap<String, String>>,
}

impl BaselineRepositoryFake {
    /// A repository holding these files' texts, by path.
    pub fn new(files: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            files: RefCell::new(files.into_iter().collect()),
        }
    }

    /// The bytes `save` wrote at `path`, if it wrote any.
    pub fn text_at(&self, path: &str) -> Option<String> {
        self.files.borrow().get(path).cloned()
    }
}

impl BaselineRepository for BaselineRepositoryFake {
    fn find_one(&self, path: &str) -> Baseline {
        self.files
            .borrow()
            .get(path)
            .map_or_else(Baseline::default, |text| Baseline::decode(text))
    }

    fn save(&self, path: &str, baseline: &Baseline) -> Result<(), BaselineWriteFailed> {
        self.files
            .borrow_mut()
            .insert(path.to_owned(), baseline.serialize());
        Ok(())
    }
}
