//! The pack's modules (ADR 2's layout, in `snake_case`): the workspace index, the facts read out
//! of one file, and the resolver over the index.

pub mod facts;
pub mod resolve;
pub mod workspace;
