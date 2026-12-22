use std::collections::HashMap;

use crate::kernel::facts::SourceFacts;
use crate::ports::FactExtractor;

/// Keyed by the source text itself: a test states what a snippet reads as, never the parse. A
/// snippet not staged reads as nothing. Each site's `file` is the file asked about.
#[derive(Debug, Clone, Default)]
pub struct FactExtractorFake {
    facts: HashMap<String, SourceFacts>,
}

impl FactExtractorFake {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stages what `text` reads as.
    #[must_use]
    pub fn with(mut self, text: &str, facts: SourceFacts) -> Self {
        self.facts.insert(text.to_owned(), facts);
        self
    }
}

impl FactExtractor for FactExtractorFake {
    fn facts_of(&self, file: &str, text: &str) -> SourceFacts {
        let Some(found) = self.facts.get(text) else {
            return SourceFacts::default();
        };
        let mut facts = found.clone();
        for site in &mut facts.member_sites {
            file.clone_into(&mut site.file);
        }
        for site in &mut facts.export_sites {
            file.clone_into(&mut site.file);
        }
        facts
    }
}
