//! Why a module did not answer. Each `Display` is a clause a host puts after what it was asking.

use std::fmt::Write as _;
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
        "{what} ran past the {} s one import or call may take, and was stopped. It is not run again until the module, a file it imports or the manifest changes, or, in an editor, a document is saved", seconds(*limit)
    )]
    TimedOut { what: String, limit: Duration },
    #[error("{what} ran out of the {} MiB of memory a module may use", mib(*limit))]
    Memory { what: String, limit: usize },
    #[error("{what} recursed past the {} MiB of stack a module may use", mib(*limit))]
    Stack { what: String, limit: usize },
    /// A bound on the value a module hands back.
    #[error("{what} answered {detail}")]
    Value { what: String, detail: String },
    /// A bound on a `syntax.findAll`. The run fails whatever the module makes of it: the other
    /// engine would have answered.
    #[error("{what} asked `syntax.findAll` for more than it may: {detail}")]
    Query { what: String, detail: String },
    /// Modules that timed out still hold as many threads as they may.
    #[error(
        "{running} functions that ran out of time are still running, and no other is started until one ends"
    )]
    Crowded { running: usize },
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

/// A module's own words as a terminal may be given them: no control character but a newline and a
/// tab, so none moves the cursor or recolours what another line says.
pub(crate) fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for one in text.chars() {
        if one.is_control() && one != '\n' && one != '\t' {
            let _ = write!(out, "\\x{:02x}", u32::from(one));
        } else {
            out.push(one);
        }
    }
    out
}

/// The same, no longer than an error repeats.
pub(crate) fn quoted(text: &str) -> String {
    printable(&text.chars().take(MESSAGE_CHARS).collect::<String>())
}

impl JsError {
    /// The error as a host may print it, whatever the module put in it.
    pub(crate) fn printable(self) -> Self {
        match self {
            Self::Threw(text) => Self::Threw(quoted(&text)),
            Self::Refused(text) => Self::Refused(quoted(&text)),
            Self::Crowded { running } => Self::Crowded { running },
            Self::Stopped(text) => Self::Stopped(quoted(&text)),
            Self::Value { what, detail } => Self::Value {
                what: printable(&what),
                detail: quoted(&detail),
            },
            Self::Query { what, detail } => Self::Query {
                what: printable(&what),
                detail: quoted(&detail),
            },
            Self::TimedOut { what, limit } => Self::TimedOut {
                what: printable(&what),
                limit,
            },
            Self::Memory { what, limit } => Self::Memory {
                what: printable(&what),
                limit,
            },
            Self::Stack { what, limit } => Self::Stack {
                what: printable(&what),
                limit,
            },
        }
    }
}
