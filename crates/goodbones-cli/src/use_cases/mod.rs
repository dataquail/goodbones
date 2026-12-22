//! One use-case per verb (ADR 1/2): each returns a value and never prints or exits. The text and
//! the `--json` document are the interface's.

pub(crate) mod baseline;
pub(crate) mod baseline_unread;
pub(crate) mod campaign_verbs;
pub(crate) mod campaigns;
pub(crate) mod check;
pub(crate) mod conformance;
pub(crate) mod coverage;
pub(crate) mod facts;
pub(crate) mod infer;
pub(crate) mod init;
pub(crate) mod migrate;
pub(crate) mod test_policy;

pub(crate) use baseline::write_baseline_use_case;
pub(crate) use baseline_unread::baseline_unread_use_case;
pub(crate) use check::check_use_case;
pub(crate) use conformance::conformance_use_case;
pub(crate) use coverage::coverage_use_case;
pub(crate) use facts::facts_use_case;
pub(crate) use infer::infer_use_case;
pub(crate) use init::init_use_case;
pub(crate) use migrate::migrate_use_case;
pub(crate) use test_policy::test_policy_use_case;
