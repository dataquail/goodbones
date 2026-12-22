//! One renderer per verb (`packages/cli/src/interface/*.command.ts`): the text a human reads, or
//! the `--json` document, and the sentence the command fails with.

pub(crate) mod baseline;
pub(crate) mod browse;
pub(crate) mod campaigns;
pub(crate) mod check;
pub(crate) mod conformance;
pub(crate) mod coverage;
pub(crate) mod explain;
pub(crate) mod facts;
pub(crate) mod help;
pub(crate) mod infer;
pub(crate) mod init;
pub(crate) mod migrate;
pub(crate) mod output;
pub(crate) mod test_policy;
