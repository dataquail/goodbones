//! What a whole tree makes of a policy: the value the whole-tree loop returns and every report
//! reads.

use crate::kernel::violation::Violation;
use crate::modules::policy::domain::edges::{ObservedEdge, UnresolvedEdge};
use crate::modules::policy::domain::graph::Graph;

#[derive(Debug, Clone, Default)]
pub struct Findings {
    /// The graph family's, then each file's, in walk order.
    pub violations: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// How many files were evaluated.
    pub files: usize,
    /// Every edge resolved from a file under an import rule: what the slack report reads.
    pub edges: Vec<ObservedEdge>,
    /// The import graph, when a graph rule needed it or the caller asked.
    pub graph: Option<Graph>,
}
