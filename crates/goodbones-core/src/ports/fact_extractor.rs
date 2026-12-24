//! Reads the facts out of one source text.

use crate::kernel::facts::SourceFacts;

/// What a pack made of one source text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extraction {
    pub facts: SourceFacts,
    /// The pack could not parse the text, or a part of it that is certainly source. The facts lack
    /// what it says, so nothing may be concluded from what they do not hold (ADR 6).
    pub unparsed: bool,
    /// A part of the text that may be source, and may as well be none, was refused. The file is not
    /// `unparsed` for it, since it may be valid. Only what it was once known to hold is not to be
    /// called gone.
    pub unsure: bool,
}

/// `file` is the repo-relative path the facts are attributed to; it also decides the grammar.
/// A probe carrying a source snippet is checked through this port at load.
pub trait FactExtractor {
    /// The facts, and whether the text was parsed: one answer, so the two cannot disagree.
    fn read(&self, file: &str, text: &str) -> Extraction;

    fn facts_of(&self, file: &str, text: &str) -> SourceFacts {
        self.read(file, text).facts
    }
}
