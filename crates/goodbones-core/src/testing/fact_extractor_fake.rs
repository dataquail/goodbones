use std::collections::{HashMap, HashSet};

use crate::kernel::facts::SourceFacts;
use crate::ports::{Extraction, FactExtractor};

/// Keyed by the source text itself: a test states what a snippet reads as, never the parse. A
/// snippet not staged reads as nothing. Each site's `file` is the file asked about.
#[derive(Debug, Clone, Default)]
pub struct FactExtractorFake {
    facts: HashMap<String, SourceFacts>,
    unparsed: HashSet<String>,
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

    /// Stages a text that does not parse.
    #[must_use]
    pub fn refusing(mut self, text: &str) -> Self {
        self.unparsed.insert(text.to_owned());
        self
    }
}

impl FactExtractor for FactExtractorFake {
    fn read(&self, file: &str, text: &str) -> Extraction {
        let mut facts = self.facts.get(text).cloned().unwrap_or_default();
        for site in &mut facts.member_sites {
            file.clone_into(&mut site.file);
        }
        for site in &mut facts.export_sites {
            file.clone_into(&mut site.file);
        }
        Extraction {
            facts,
            unparsed: self.unparsed.contains(text),
            unsure: false,
        }
    }
}
