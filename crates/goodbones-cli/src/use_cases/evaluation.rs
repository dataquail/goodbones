//! The whole-tree pass `check`, `conformance` and `baseline` share (`collectFindings` in
//! `packages/cli/src/findings.ts`): walk the roots, read and parse each file at most once, and
//! hand the core the files and their facts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::modules::policy::domain::findings::Findings;
use goodbones_core::modules::policy::load::{LoadedPolicy, kind_refusal_sentence};
use goodbones_core::modules::policy::use_cases::collect_findings::{
    CollectOptions, collect_findings_use_case,
};
use goodbones_core::ports::{FactExtractor, FileSystem};

use crate::domain::CliFailure;
use crate::ports::Workspace;

/// The walk, and what the policy makes of it.
pub struct Evaluated {
    /// Every walked file of a loaded language, sorted.
    pub files: Vec<String>,
    pub findings: Findings,
}

/// Each file's facts, read and parsed at most once; a file that cannot be read fails the run
/// as Node's `readFileSync` would, with its message.
pub struct FactsCache<'c, 'a> {
    policy: &'c LoadedPolicy<'a>,
    workspace: &'c dyn Workspace,
    parsed: RefCell<HashMap<String, Rc<SourceFacts>>>,
    failed: RefCell<Option<String>>,
}

impl<'c, 'a> FactsCache<'c, 'a> {
    pub fn new(policy: &'c LoadedPolicy<'a>, workspace: &'c dyn Workspace) -> Self {
        Self {
            policy,
            workspace,
            parsed: RefCell::new(HashMap::new()),
            failed: RefCell::new(None),
        }
    }

    pub fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
        if let Some(known) = self.parsed.borrow().get(file) {
            return Rc::clone(known);
        }
        let facts = match self.workspace.read_source(file) {
            Ok(text) => Rc::new(self.policy.extractor().facts_of(file, &text)),
            Err(message) => {
                self.failed.borrow_mut().get_or_insert(message);
                Rc::new(SourceFacts::default())
            }
        };
        self.parsed
            .borrow_mut()
            .insert(file.to_owned(), Rc::clone(&facts));
        facts
    }

    /// The first read that failed, as the run's failure.
    pub fn failure(&self) -> Option<CliFailure> {
        self.failed.borrow().clone().map(CliFailure::new)
    }
}

pub fn evaluate(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    workspace: &dyn Workspace,
    roots: &[String],
    config_path: &str,
    options: CollectOptions,
) -> Result<Evaluated, CliFailure> {
    let files = workspace
        .source_files(roots)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    // The second kind check (ADR 3): a rule naming a kind the language of a file it selects
    // cannot produce. The TypeScript pack produces every kind, so this never fires over it.
    let refusals = policy.kind_refusals_over(&files);
    if !refusals.is_empty() {
        return Err(CliFailure::new(format!(
            "ConfigInvalid: {config_path}: {}",
            kind_refusal_sentence(&refusals)
        )));
    }
    let cache = FactsCache::new(policy, workspace);
    let findings = collect_findings_use_case(
        policy,
        file_system,
        &files,
        |file| cache.facts_of(file),
        options,
    );
    if let Some(failure) = cache.failure() {
        return Err(failure);
    }
    Ok(Evaluated { files, findings })
}
