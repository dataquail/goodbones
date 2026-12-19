//! The compiled rules of each family, and whether each reports its own probe.
//!
//! These are the minimal compiled forms the loader needs to refuse a vacuous rule. The per-file
//! families (#166) and the graph family (#168) extend them with evaluation; they do not replace
//! them.

pub mod evaluate;
pub mod exports;
pub mod graph;
pub mod imports;
pub mod members;
pub mod patterns;
pub mod structure;
pub mod surface;
