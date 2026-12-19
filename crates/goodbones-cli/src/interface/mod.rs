//! One renderer per verb (`packages/cli/src/interface/*.command.ts`): the text a human reads, or
//! the `--json` document, and the sentence the command fails with.

pub mod baseline;
pub mod campaigns;
pub mod check;
pub mod conformance;
pub mod coverage;
pub mod explain;
pub mod facts;
pub mod infer;
pub mod init;
pub mod migrate;
pub mod output;
