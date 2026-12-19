//! The whole-tree pass every host shares (`collectFindings` in `packages/cli/src/findings.ts`):
//! over the walked files, read and parse each at most once, and evaluate the policy.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::kernel::errors::ConfigInvalid;
use crate::kernel::facts::SourceFacts;
use crate::kernel::paths;
use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::load::{LoadedPolicy, kind_refusal_sentence};
use crate::modules::policy::use_cases::collect_findings::{
    CollectOptions, collect_findings_use_case,
};
use crate::ports::{FactExtractor, FileSystem};

/// Each file's facts, read through the `FileSystem` port and parsed at most once. A file that
/// cannot be read answers no facts and fails the pass, with the message Node's `readFileSync`
/// throws (no `Error:` in front: the TypeScript host prints a defect's `message`).
pub struct FactsCache<'c, 'a> {
    policy: &'c LoadedPolicy<'a>,
    file_system: &'c dyn FileSystem,
    parsed: RefCell<HashMap<String, Rc<SourceFacts>>>,
    failed: RefCell<Option<String>>,
}

impl<'c, 'a> FactsCache<'c, 'a> {
    pub fn new(policy: &'c LoadedPolicy<'a>, file_system: &'c dyn FileSystem) -> Self {
        Self {
            policy,
            file_system,
            parsed: RefCell::new(HashMap::new()),
            failed: RefCell::new(None),
        }
    }

    pub fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
        if let Some(known) = self.parsed.borrow().get(file) {
            return Rc::clone(known);
        }
        let facts = match self.file_system.read_text(file) {
            Ok(text) => Rc::new(self.policy.extractor().facts_of(file, &text)),
            Err(error) => {
                let message = error.node_message(&paths::resolve(&self.policy.repo_root, file));
                self.failed.borrow_mut().get_or_insert(
                    message
                        .strip_prefix("Error: ")
                        .map_or(message.clone(), ToOwned::to_owned),
                );
                Rc::new(SourceFacts::default())
            }
        };
        self.parsed
            .borrow_mut()
            .insert(file.to_owned(), Rc::clone(&facts));
        facts
    }

    /// The first read that failed.
    pub fn failure(&self) -> Option<String> {
        self.failed.borrow().clone()
    }
}

/// What a whole-tree pass fails with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EvaluateError {
    /// A rule naming a kind the language of a file it selects cannot produce (ADR 3).
    #[error("ConfigInvalid: {0}")]
    Refused(ConfigInvalid),
    /// A file that could not be read, in Node's words.
    #[error("{0}")]
    Read(String),
}

/// The walked files of a loaded language's extensions (`collectFindings`'s `known` filter): a
/// root naming another file is walked, and counted by the reports, but evaluated by no family.
pub fn evaluated_files(policy: &LoadedPolicy<'_>, walked: &[String]) -> Vec<String> {
    walked
        .iter()
        .filter(|file| {
            let extension = paths::extname(file);
            policy
                .languages
                .iter()
                .any(|language| language.extensions().contains(&extension))
        })
        .cloned()
        .collect()
}

/// The walk, and what the policy makes of it.
pub struct Evaluated {
    /// Every walked file, sorted: what the reports count.
    pub files: Vec<String>,
    pub findings: Findings,
}

pub fn evaluate_tree_use_case(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    walked: Vec<String>,
    config_path: &str,
    options: CollectOptions,
) -> Result<Evaluated, EvaluateError> {
    // The second kind check (ADR 3): the TypeScript pack produces every kind, so it never fires
    // over it.
    let files = evaluated_files(policy, &walked);
    let refusals = policy.kind_refusals_over(&files);
    if !refusals.is_empty() {
        return Err(EvaluateError::Refused(ConfigInvalid {
            config_path: config_path.to_owned(),
            detail: kind_refusal_sentence(&refusals),
        }));
    }
    let cache = FactsCache::new(policy, file_system);
    let findings = collect_findings_use_case(
        policy,
        file_system,
        &files,
        |file| cache.facts_of(file),
        options,
    );
    if let Some(failure) = cache.failure() {
        return Err(EvaluateError::Read(failure));
    }
    Ok(Evaluated {
        files: walked,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::{EvaluateError, evaluate_tree_use_case};
    use crate::modules::policy::use_cases::collect_findings::CollectOptions;
    use crate::modules::policy::use_cases::fixture;
    use crate::testing::FileSystemFake;

    #[test]
    fn a_walked_file_of_no_loaded_language_is_counted_and_never_read() {
        let policy = fixture::policy();
        // `docs/notes.md` is absent: reading it would fail the pass.
        let fs = FileSystemFake::new(Vec::<String>::new(), &[("src/a.ts", ""), ("src/b.ts", "")]);
        let walked: Vec<String> = ["docs/notes.md", "src/a.ts", "src/b.ts"]
            .map(ToOwned::to_owned)
            .to_vec();
        let evaluated = evaluate_tree_use_case(
            &policy,
            &fs,
            walked.clone(),
            "architecture.yaml",
            CollectOptions { graph: true },
        )
        .unwrap();
        assert_eq!(evaluated.files, walked);
        assert_eq!(evaluated.findings.files, 2);
        assert_eq!(
            evaluated.findings.graph.map(|graph| graph.files),
            Some(vec!["src/a.ts".to_owned(), "src/b.ts".to_owned()])
        );
    }

    #[test]
    fn a_source_file_that_cannot_be_read_fails_the_pass_in_nodes_words() {
        let policy = fixture::policy();
        let fs = FileSystemFake::new(Vec::<String>::new(), &[("src/a.ts", "")]);
        let walked = vec!["src/a.ts".to_owned(), "src/b.ts".to_owned()];
        let failure =
            evaluate_tree_use_case(&policy, &fs, walked, "x", CollectOptions::default()).err();
        assert!(matches!(
            failure,
            Some(EvaluateError::Read(message))
                if message.starts_with("ENOENT: no such file or directory, open '")
        ));
    }
}
