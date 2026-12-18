//! How a command fails: one sentence, which the composition root writes to stderr between blank
//! lines, with exit code 1 (`packages/cli/src/main.ts`).

use goodbones_core::kernel::errors::LoadError;

/// The sentence a command fails with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CliFailure {
    pub message: String,
}

impl CliFailure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// `String(cause)` for what the TypeScript loader throws: a tagged error prints its tag, a
    /// plain `Error` prints `Error`.
    pub fn of_load(error: &LoadError) -> Self {
        Self::new(match error {
            LoadError::Config(one) => format!("ConfigInvalid: {one}"),
            LoadError::Pattern(one) => format!("PatternInvalid: {one}"),
            LoadError::Thrown(one) => format!("Error: {one}"),
        })
    }
}
