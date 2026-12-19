//! What a host asks of a loaded policy, one use-case per file: one file, the whole tree, and the
//! reports over it. The assembly they share is the domain's (`domain::check`, `limits`,
//! `conformance`, `evaluate::file`).

pub mod check_report;
pub mod collect_findings;
pub mod conformance_snapshot;
pub mod evaluate_file;
pub mod measure_coverage;

#[cfg(test)]
mod fixture;
