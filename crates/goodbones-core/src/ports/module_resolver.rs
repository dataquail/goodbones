//! How a specifier becomes a target. Widened by #166, which evaluates `imports` through it.

use serde::{Deserialize, Serialize};

use crate::kernel::errors::ImportUnresolved;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyKind {
    Local,
    External,
    Builtin,
}

/// Where an import lands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedTarget {
    /// Repo-relative with forward slashes for a file, or the runtime's name for a builtin.
    pub path: String,
    pub kind: DependencyKind,
    /// For an `external`, the package the target belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

pub trait ModuleResolver {
    fn resolve(&self, from_file: &str, specifier: &str)
    -> Result<ResolvedTarget, ImportUnresolved>;
}
