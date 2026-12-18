//! `architecture facts <file>`: what the rules that select a file are evaluated against.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::paths;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::FactExtractor;

use crate::domain::CliFailure;
use crate::ports::Workspace;

/// The file, repo-relative, and what its language's pack read out of it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileFacts {
    pub file: String,
    pub facts: SourceFacts,
}

pub fn facts_use_case(
    policy: &LoadedPolicy<'_>,
    workspace: &dyn Workspace,
    file: &str,
) -> Result<FileFacts, CliFailure> {
    let relative = paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, file));
    let text = workspace.read_source(&relative).map_err(|message| {
        CliFailure::new(format!("could not read {relative}: Error: {message}"))
    })?;
    Ok(FileFacts {
        facts: policy.extractor().facts_of(&relative, &text),
        file: relative,
    })
}
