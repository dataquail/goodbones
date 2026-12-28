//! What a whole tree makes of a policy: the value the whole-tree loop returns and every report
//! reads.

use crate::kernel::violation::Violation;
use crate::modules::policy::domain::edges::{ObservedEdge, UnresolvedEdge};
use crate::modules::policy::domain::graph::Graph;
use crate::modules::policy::domain::unread::UnreadFolder;

#[derive(Debug, Clone, Default)]
pub struct Findings {
    /// The graph family's, then each file's, in walk order.
    pub violations: Vec<Violation>,
    /// What the rules found again where one of `violations` says it already: the same import written
    /// twice in a file, or what a second entry of one `id` found. No report has it, but `test`
    /// counts it, since a plant that breaks a rule once more has broken it.
    pub repeated: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// The files a pack was to read and could not parse, sorted. While there is one, what the tree
    /// no longer does cannot be told from what was not read (ADR 6).
    pub unparsed: Vec<String>,
    /// The files a node states a rule over and no pack reads (ADR 7), by folder and node. The host
    /// fills it, since some of them only its wider walk sees.
    pub unread: Vec<UnreadFolder>,
    /// How many files were evaluated.
    pub files: usize,
    /// Every edge resolved from a file under an import rule: what the slack report reads.
    pub edges: Vec<ObservedEdge>,
    /// The import graph, when a graph rule needed it or the caller asked.
    pub graph: Option<Graph>,
}
