#![forbid(unsafe_code)]
//! The campaigns family, a `PolicyExtension` the core does not own (`packages/campaigns`): a
//! refactor as objectives with ledgers, over sectors, through phases.

pub mod infrastructure;
pub mod kernel;
pub mod load;
pub mod modules;
pub mod ports;
pub mod presentation;

// The crates ADR 3 lets this one name, named until the code that uses them lands.
use goodbones_js as _;
