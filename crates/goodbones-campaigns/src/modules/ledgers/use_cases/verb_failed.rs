//! Why a verb that writes a record did not, which each of them answers with.

use thiserror::Error;

use crate::modules::ledgers::domain::ports::repositories::StoreFailed;

/// Why a verb that writes did not.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VerbFailed {
    /// It was asked for something it does not do, in the sentence that says so.
    #[error("{0}")]
    Refused(String),
    #[error("Error: {0}")]
    Store(#[from] StoreFailed),
}
