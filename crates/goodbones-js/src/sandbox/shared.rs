//! What the engine's thread and `QuickJS`'s both hold.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crate::ports::{Stamp, Stopwatch};

/// What both sides look at while a job runs.
pub(crate) struct Shared {
    pub stopwatch: Arc<dyn Stopwatch>,
    /// When the running job is out of time.
    pub deadline: Mutex<Instant>,
    /// Whether the interrupt stopped the running job.
    pub interrupted: AtomicBool,
    /// Every module looked for so far, by its real path and the names it was reached by, and what
    /// its file was as it was read.
    pub loaded: Mutex<Vec<(String, Option<Stamp>)>>,
}

impl Shared {
    pub(crate) fn new(stopwatch: Arc<dyn Stopwatch>) -> Self {
        Self {
            deadline: Mutex::new(stopwatch.now()),
            stopwatch,
            interrupted: AtomicBool::new(false),
            loaded: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn now(&self) -> Instant {
        self.stopwatch.now()
    }

    /// Whether the running job is out of time.
    pub(crate) fn is_late(&self) -> bool {
        self.now() >= *self.deadline.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_deadline(&self, at: Instant) {
        *self.deadline.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    pub(crate) fn note_loaded(&self, real: &str, stamp: Option<Stamp>) {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if !loaded
            .iter()
            .any(|(file, held)| file == real && *held == stamp)
        {
            loaded.push((real.to_owned(), stamp));
        }
    }

    pub(crate) fn loaded(&self) -> Vec<(String, Option<Stamp>)> {
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}
