//! The CLI's pure parts: how a command fails, and the words and numbers every renderer shares.

pub(crate) mod browse_args;
pub(crate) mod campaign_args;
pub(crate) mod failure;
pub(crate) mod manifest_files;
pub(crate) mod text;
pub(crate) mod verb;

pub(crate) use failure::CliFailure;
