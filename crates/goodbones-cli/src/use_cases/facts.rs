//! `goodbones facts <file>`: what the rules that select a file are evaluated against.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::paths;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::{FactExtractor, FileSystem};

use crate::domain::CliFailure;

/// The file, repo-relative, and what its language's pack read out of it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FileFacts {
    pub file: String,
    pub facts: SourceFacts,
    /// The pack could not parse the file: the facts are not all it says.
    pub unparsed: bool,
}

pub(crate) fn facts_use_case(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    file: &str,
) -> Result<FileFacts, CliFailure> {
    let relative = paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, file));
    let text = file_system.read_text(&relative).map_err(|error| {
        let at = paths::resolve(&policy.repo_root, &relative);
        CliFailure::new(format!(
            "could not read {relative}: {}",
            error.node_message(&at)
        ))
    })?;
    let read = policy.extractor().read_with_literals(&relative, &text);
    Ok(FileFacts {
        facts: read.facts,
        unparsed: read.unparsed,
        file: relative,
    })
}
