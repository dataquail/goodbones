//! Why a module did not answer. Each `Display` is a clause a host puts after what it was asking.

use std::time::Duration;

use thiserror::Error;

/// How much of what a module threw is repeated back.
const MESSAGE_CHARS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum JsError {
    /// What the module threw, as `String(error)` reads it.
    #[error("{0}")]
    Threw(String),
    /// What the sandbox refuses.
    #[error("{0}")]
    Refused(String),
    /// The time bound.
    #[error(
        "{what} ran past the {} s one import or call may take, and was stopped. It is not run again until the module, a file it imports or the manifest changes", seconds(*limit)
    )]
    TimedOut { what: String, limit: Duration },
    #[error("{what} ran out of the {} MiB of memory a module may use", mib(*limit))]
    Memory { what: String, limit: usize },
    #[error("{what} recursed past the {} MiB of stack a module may use", mib(*limit))]
    Stack { what: String, limit: usize },
    /// A bound on the value a module hands back.
    #[error("{what} answered {detail}")]
    Value { what: String, detail: String },
    /// The runtime itself failed: its thread did not start, or ended.
    #[error("the JavaScript runtime stopped while running {0}")]
    Stopped(String),
}

fn seconds(limit: Duration) -> String {
    let seconds = limit.as_secs_f64();
    format!("{seconds}")
}

fn mib(bytes: usize) -> usize {
    bytes / (1024 * 1024)
}

impl JsError {
    pub(crate) fn threw(message: &str) -> Self {
        Self::Threw(message.chars().take(MESSAGE_CHARS).collect())
    }
}
