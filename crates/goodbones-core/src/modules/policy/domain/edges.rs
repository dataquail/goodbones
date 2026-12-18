//! The edges a walk observes: those the resolver turned into a target, and those it could not.

use serde::{Deserialize, Serialize};

use crate::ports::ResolvedTarget;

/// An edge the resolver could not turn into a target. It is reported on its own, since every
/// import rule about it enforces nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnresolvedEdge {
    pub file: String,
    pub specifier: String,
    pub detail: String,
}

/// An edge resolved from a file under an import rule: what the slack report reads, and what the
/// graph is built over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedEdge {
    pub importer: String,
    pub target: ResolvedTarget,
}
