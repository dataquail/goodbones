//! The CLI's pure parts: how a command fails, and the words and numbers every renderer shares.

pub mod campaign_args;
pub mod failure;
pub mod manifest_files;
pub mod text;

pub use failure::CliFailure;
