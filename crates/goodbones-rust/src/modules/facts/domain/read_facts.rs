//! The facts of one file with the position each came from, kept for the language server
//! (#175); [`source_facts_of`] strips the positions into the core's `SourceFacts`.

use goodbones_core::kernel::facts::{Binding, ExportSite, Limit, MemberSite, SourceFacts};

use crate::kernel::Position;

/// One edge: a specifier and the name it pulls, if any (`include!` pulls none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadEdge {
    pub specifier: String,
    pub binding: Option<Binding>,
    pub position: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMemberSite {
    pub site: MemberSite,
    pub position: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadExportSite {
    pub site: ExportSite,
    pub position: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadLimit {
    pub reason: String,
    pub position: Position,
    /// A path that no file and no package could be named for.
    pub lost_path: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadFacts {
    pub edges: Vec<ReadEdge>,
    pub member_sites: Vec<ReadMemberSite>,
    pub export_sites: Vec<ReadExportSite>,
    pub limits: Vec<ReadLimit>,
    /// `syn` refused the file. The limits say why, and there is nothing else.
    pub unparsed: bool,
}

/// The facts with the positions stripped: one entry per specifier, in the order first written,
/// carrying every binding pulled across it in source order. Limits are ordered by position.
pub fn source_facts_of(read: &ReadFacts) -> SourceFacts {
    let mut facts = SourceFacts::default();
    for edge in &read.edges {
        let found = facts
            .bindings
            .entry(edge.specifier.clone())
            .or_insert_with(|| {
                facts.specifiers.push(edge.specifier.clone());
                Vec::new()
            });
        found.extend(edge.binding.clone());
    }
    facts.member_sites = read
        .member_sites
        .iter()
        .map(|one| one.site.clone())
        .collect();
    facts.export_sites = read
        .export_sites
        .iter()
        .map(|one| one.site.clone())
        .collect();
    let mut limits: Vec<&ReadLimit> = read.limits.iter().collect();
    limits.sort_by_key(|one| one.position);
    facts.limits = limits
        .into_iter()
        .map(|one| Limit {
            reason: one.reason.clone(),
            line: one.position.line,
            column: one.position.column,
            lost_path: one.lost_path,
        })
        .collect();
    facts
}
