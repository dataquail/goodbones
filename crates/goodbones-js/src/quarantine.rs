//! The modules that ran out of time, kept by a host for as long as it lives.
//!
//! A module stuck in a built-in that never looks at the interrupt keeps its thread busy until the
//! built-in returns, and nothing can stop it. A host that loads the policy again on every edit
//! would start one more such thread each time. So what timed out is not run again, by any engine
//! sharing the quarantine, until a file the module was loaded from changes — the module, one it
//! imports, or the manifest that names it — or the host lets it go, which it may once the thread
//! left behind has ended.
//!
//! A module that timed out as it was imported is not imported again. One that timed out in a call
//! imports well enough, so it is imported with the others and answers no call: a host goes on
//! with what the other modules answer. However they come about, only so many threads may be left
//! running: past [`STUCK_THREADS`], no module is run until one ends.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Weak;

use crate::bounds::STUCK_THREADS;
use crate::error::JsError;
use crate::ports::{ModuleFiles, Stamp};

/// Whether a thread still runs: it holds the other end until it returns.
pub(crate) type Alive = Weak<()>;

#[derive(Clone)]
pub(crate) struct Held {
    /// The module's real path.
    pub entry: String,
    /// What it was loaded from, with the stamps those files had then.
    pub files: Vec<(String, Option<Stamp>)>,
    pub error: JsError,
    /// It ran out of time in a call, and not as it was imported.
    pub in_a_call: bool,
    /// The thread it was left on.
    pub thread: Alive,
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

    /// The modules held, by their real paths.
    pub fn held(&self) -> Vec<String> {
        let state = self.0.borrow();
        state.held.iter().map(|one| one.entry.clone()).collect()
    }

    /// How many times a module has run out of time.
    pub fn timeouts(&self) -> u64 {
        self.0.borrow().timeouts
    }

    /// Lets a module run again. `false` while the thread it was left on still runs, and when it
    /// is not held.
    pub fn lift(&self, entry: &str) -> bool {
        let mut state = self.0.borrow_mut();
        let before = state.held.len();
        state
            .held
            .retain(|one| one.entry != entry || one.thread.strong_count() > 0);
        state.held.len() < before
    }

    /// Whether another engine may be started: fewer threads are stuck than may be.
    pub fn has_room(&self) -> bool {
        self.0.borrow_mut().running() < STUCK_THREADS
    }

    pub(crate) fn admits(&self) -> Result<(), JsError> {
        match self.0.borrow_mut().running() {
            running if running >= STUCK_THREADS => Err(JsError::Crowded { running }),
            _ => Ok(()),
        }
    }

    pub(crate) fn hold(&self, module: Held) {
        let mut state = self.0.borrow_mut();
        state.held.retain(|one| one.entry != module.entry);
        state.left.push(Alive::clone(&module.thread));
        state.held.push(module);
        state.timeouts += 1;
    }

    /// How a module is held, when it timed out and nothing it was loaded from has changed.
    pub(crate) fn holds(&self, entry: &str, files: &dyn ModuleFiles) -> Option<Held> {
        let mut state = self.0.borrow_mut();
        state.held.retain(|one| {
            one.files
                .iter()
                .all(|(file, stamp)| files.stamp(file) == *stamp)
        });
        state.held.iter().find(|one| one.entry == entry).cloned()
    }
}
