//! The modules that ran out of time, kept by a host for as long as it lives.
//!
//! A module stuck in a built-in that never looks at the interrupt keeps its thread busy until the
//! built-in returns, and nothing can stop it. A host that loads the policy again on every edit
//! would start one more such thread each time. So a module that timed out is not run again, by
//! any engine sharing the quarantine, until a file it was loaded from changes — the module, one it
//! imports, or the manifest that names it — or the host lifts the quarantine, which it may once
//! the thread left behind has ended. However they come about, only so many may be left running:
//! past [`STUCK_THREADS`], no module is run until one ends.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Weak;

use crate::bounds::STUCK_THREADS;
use crate::error::JsError;
use crate::ports::{ModuleFiles, Stamp};

/// Whether a thread still runs: it holds the other end until it returns.
pub(crate) type Alive = Weak<()>;

struct Held {
    entry: String,
    files: Vec<(String, Option<Stamp>)>,
    error: JsError,
}

#[derive(Default)]
struct State {
    held: Vec<Held>,
    /// The threads left behind, of modules held or since let go.
    left: Vec<Alive>,
    timeouts: u64,
}

impl State {
    fn running(&mut self) -> usize {
        self.left.retain(|one| one.strong_count() > 0);
        self.left.len()
    }
}

/// Cheap to clone: every clone is the same quarantine.
#[derive(Clone, Default)]
pub struct Quarantine(Rc<RefCell<State>>);

impl Quarantine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a module is kept from running: it timed out, or too many that did still run.
    pub fn is_holding(&self) -> bool {
        let mut state = self.0.borrow_mut();
        !state.held.is_empty() || state.running() >= STUCK_THREADS
    }

    /// How many times a module has run out of time.
    pub fn timeouts(&self) -> u64 {
        self.0.borrow().timeouts
    }

    /// Lets every module run again. `false`, with nothing let go, while a thread one was left on
    /// still runs.
    pub fn lift(&self) -> bool {
        let mut state = self.0.borrow_mut();
        if state.running() > 0 {
            return false;
        }
        state.held.clear();
        true
    }

    /// Refuses another thread while as many as may be are stuck.
    pub(crate) fn admits(&self) -> Result<(), JsError> {
        match self.0.borrow_mut().running() {
            running if running >= STUCK_THREADS => Err(JsError::Crowded { running }),
            _ => Ok(()),
        }
    }

    /// Holds a module, with the stamps its files had when they were loaded, and the thread it was
    /// left on.
    pub(crate) fn hold(
        &self,
        entry: &str,
        files: Vec<(String, Option<Stamp>)>,
        error: JsError,
        thread: Option<Alive>,
    ) {
        let mut state = self.0.borrow_mut();
        state.held.retain(|one| one.entry != entry);
        state.held.push(Held {
            entry: entry.to_owned(),
            files,
            error,
        });
        state.left.extend(thread);
        state.timeouts += 1;
    }

    /// Why a module is not run, when it timed out and nothing it was loaded from has changed.
    pub(crate) fn holds(&self, entry: &str, files: &dyn ModuleFiles) -> Option<JsError> {
        let mut state = self.0.borrow_mut();
        state.held.retain(|one| {
            one.files
                .iter()
                .all(|(file, stamp)| files.stamp(file) == *stamp)
        });
        state
            .held
            .iter()
            .find(|one| one.entry == entry)
            .map(|one| one.error.clone())
    }
}
