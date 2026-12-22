//! How a command fails: one sentence, which the composition root writes to stderr between blank
//! lines, and an exit code: 1 (`packages/cli/src/main.ts`), or 13 where the TypeScript bin is left
//! waiting on an answer that cannot come.

use goodbones_core::kernel::errors::LoadError;

/// The sentence a command fails with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub(crate) struct CliFailure {
    pub message: String,
    pub code: u8,
}

/// Node's exit code for a top-level await that never settles: what the TypeScript bin exits
/// with when standard input ends under one of its questions.
pub(crate) const UNSETTLED: u8 = 13;

impl CliFailure {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 1,
        }
    }

    /// The same failure, under what was being done when it came.
    #[must_use]
    pub(crate) fn while_doing(self, doing: &str) -> Self {
        Self {
            message: format!("{doing}: {}", self.message),
            ..self
        }
    }

    /// A question no answer can come to: standard input ended.
    pub(crate) fn unanswered(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: UNSETTLED,
        }
    }

    /// `String(cause)` for what the TypeScript loader throws: a tagged error prints its tag, a
    /// plain `Error` prints `Error`.
    pub(crate) fn of_load(error: &LoadError) -> Self {
        Self::new(match error {
            LoadError::Config(one) => format!("ConfigInvalid: {one}"),
            LoadError::Pattern(one) => format!("PatternInvalid: {one}"),
            LoadError::Thrown(one) => format!("Error: {one}"),
        })
    }
}
