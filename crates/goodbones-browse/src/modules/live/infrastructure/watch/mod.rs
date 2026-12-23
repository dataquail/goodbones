//! The repository, watched. `tree` knows which folders are watched and what a change to a path
//! means; `watcher` runs it on a thread over `notify`.

pub mod relevance;
pub mod tree;
pub mod watcher;
