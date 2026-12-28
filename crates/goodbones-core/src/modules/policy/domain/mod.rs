//! The compiled rules of each family, and whether each reports its own probe.
//!
//! These are the minimal compiled forms the loader needs to refuse a vacuous rule. The per-file
//! families (#166) and the graph family (#168) extend them with evaluation; they do not replace
//! them.

pub mod bound;
pub mod check;
pub mod collect;
pub mod conformance;
pub mod coverage;
pub mod coverage_family;
pub mod edges;
pub mod evaluate;
pub mod exports;
pub mod extract;
pub mod findings;
pub mod graph;
pub mod ids;
pub mod imports;
pub mod limits;
pub mod members;
pub mod patterns;
pub mod report;
pub mod slack;
pub mod snapshot_schema;
pub mod structure;
pub mod surface;
pub mod unread;
pub mod vocabulary;
