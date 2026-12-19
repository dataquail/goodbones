//! The ports the family adds to the core's: where a `report` term's diagnostics come from, and
//! what runs a `fn` term.

pub mod campaign_functions;
pub mod report_source;

pub use campaign_functions::{
    CampaignFunctions, FunctionAnswer, FunctionFailed, FunctionInput, FunctionSubject, NoFunctions,
};
pub use report_source::{NoReports, ReportSource, ReportSpec, ReportUnavailable};
