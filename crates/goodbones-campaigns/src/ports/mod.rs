//! The ports the family adds to the core's: where a `report` term's diagnostics come from.

pub mod report_source;

pub use report_source::{NoReports, ReportSource, ReportSpec, ReportUnavailable};
