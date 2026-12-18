//! The modules that ran out of time, kept by a host for as long as it lives.
//!
//! A module stuck in a built-in that never looks at the interrupt keeps its thread busy until the
//! built-in returns, and nothing can stop it. A host that loads the policy again on every edit
//! would start one more such thread each time. So a module that timed out is not run again, by
//! any engine sharing the quarantine, until a file it was loaded from changes: the module, one it
//! imports, or the manifest that names it.

use std::cell::RefCell;
use std::rc::Rc;

use crate::error::JsError;
use crate::ports::{ModuleFiles, Stamp};

struct Held {
    entry: String,
    files: Vec<(String, Option<Stamp>)>,
    error: JsError,
}

/// Cheap to clone: every clone is the same quarantine.
#[derive(Clone, Default)]
pub struct Quarantine(Rc<RefCell<Vec<Held>>>);

impl Quarantine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Holds a module, with the stamps its files had when they were loaded.
    pub(crate) fn hold(&self, entry: &str, files: Vec<(String, Option<Stamp>)>, error: JsError) {
        let mut all = self.0.borrow_mut();
        all.retain(|one| one.entry != entry);
        all.push(Held {
            entry: entry.to_owned(),
            files,
            error,
        });
    }

    /// Why a module is not run, when it timed out and nothing it was loaded from has changed.
    pub(crate) fn holds(&self, entry: &str, files: &dyn ModuleFiles) -> Option<JsError> {
        let mut all = self.0.borrow_mut();
        all.retain(|one| {
            one.files
                .iter()
                .all(|(file, stamp)| files.stamp(file) == *stamp)
        });
        all.iter()
            .find(|one| one.entry == entry)
            .map(|one| one.error.clone())
    }
}
