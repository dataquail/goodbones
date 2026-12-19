//! The families coverage counts, which the counting (`coverage`) and the reports both name.

/// The five families coverage counts, in the order every report lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageFamily {
    Imports,
    Structure,
    Members,
    Surface,
    Graph,
}

pub const COVERAGE_FAMILIES: [CoverageFamily; 5] = [
    CoverageFamily::Imports,
    CoverageFamily::Structure,
    CoverageFamily::Members,
    CoverageFamily::Surface,
    CoverageFamily::Graph,
];
