#![forbid(unsafe_code)]
//! The browser: a repository as its manifest sees it, and its campaigns, as the JSON documents
//! the page draws (`packages/browser/src/model`).
//!
//! It evaluates nothing and loads no policy. A host does that once, for every family, and hands
//! over what came of it; so this names the core and the campaigns, and no pack.

pub mod kernel;
pub mod modules;
pub mod testing;
