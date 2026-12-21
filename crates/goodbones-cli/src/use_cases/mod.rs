//! One use-case per verb (ADR 1/2): each returns a value and never prints or exits. The text and
//! the `--json` document are the interface's.

pub mod baseline;
pub mod baseline_unread;
pub mod campaign_verbs;
pub mod campaigns;
pub mod check;
pub mod conformance;
pub mod coverage;
pub mod facts;
pub mod infer;
pub mod init;
pub mod migrate;

pub use baseline::write_baseline_use_case;
pub use baseline_unread::baseline_unread_use_case;
pub use check::check_use_case;
pub use conformance::conformance_use_case;
pub use coverage::coverage_use_case;
pub use facts::facts_use_case;
pub use infer::infer_use_case;
pub use init::init_use_case;
pub use migrate::migrate_use_case;
