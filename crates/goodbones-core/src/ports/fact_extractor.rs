//! Reads the facts out of one source text.

use crate::kernel::facts::SourceFacts;

/// `file` is the repo-relative path the facts are attributed to; it also decides the grammar.
/// A probe carrying a source snippet is checked through this port at load.
pub trait FactExtractor {
    fn facts_of(&self, file: &str, text: &str) -> SourceFacts;
}
