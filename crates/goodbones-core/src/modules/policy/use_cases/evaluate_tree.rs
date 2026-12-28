//! The whole-tree pass every host shares (`collectFindings` in `packages/cli/src/findings.ts`):
//! over the walked files, with each file's facts from the host's source, evaluate the policy.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::kernel::errors::ConfigInvalid;
use crate::kernel::facts::SourceFacts;
use crate::kernel::paths;
use crate::modules::policy::domain::collect::{CollectOptions, TreeRules, collect_findings};
use crate::modules::policy::domain::evaluate::structure::{Read, Texts};
use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::domain::ids::once_for_each_id;
use crate::modules::policy::load::{KindRefusal, LoadedPolicy, kind_refusal_sentence};
use crate::ports::{FactExtractor, FileSystem};

/// Where a whole-tree pass takes each file's facts from. The host owns it: the CLI reads each
/// file once ([`FactsCache`]); a long-lived host answers from what it already holds.
pub trait FactsSource {
    /// A walked file's facts. Asked as often as the passes need them.
    fn facts_of(&self, file: &str) -> Rc<SourceFacts>;
    /// The text of a file that is there, walked or not, as it stands: its facts may be of an earlier
    /// one, where this one does not parse. One that cannot be read is empty, and fails the pass.
    fn text_of(&self, file: &str) -> Rc<str>;
    /// Whether the file's pack could not parse it: its facts are not all it says.
    fn is_unparsed(&self, file: &str) -> bool;
    /// Whether a part of the file that may be source, or none at all, was refused.
    fn is_unsure(&self, file: &str) -> bool;
    /// The first file that could not be read, in Node's words: the pass fails with it.
    fn failure(&self) -> Option<String>;
}

/// One file's facts, and what its pack said of the parse.
#[derive(Clone)]
struct Parsed {
    facts: Rc<SourceFacts>,
    unparsed: bool,
    unsure: bool,
}

/// Each file's facts, read through the `FileSystem` port and parsed at most once, and its text
/// for a family that reads it, kept from its first asking. A file that cannot be read answers
/// nothing and fails the pass, with the message Node's `readFileSync` throws (no `Error:` in
/// front: the TypeScript host prints a defect's `message`).
pub struct FactsCache<'c, 'a> {
    policy: &'c LoadedPolicy<'a>,
    file_system: &'c dyn FileSystem,
    parsed: RefCell<HashMap<String, Parsed>>,
    texts: RefCell<HashMap<String, Rc<str>>>,
    failed: RefCell<Option<String>>,
}

impl<'c, 'a> FactsCache<'c, 'a> {
    pub fn new(policy: &'c LoadedPolicy<'a>, file_system: &'c dyn FileSystem) -> Self {
        Self {
            policy,
            file_system,
            parsed: RefCell::new(HashMap::new()),
            texts: RefCell::new(HashMap::new()),
            failed: RefCell::new(None),
        }
    }

    fn read(&self, file: &str) -> Option<String> {
        match self.file_system.read_text(file) {
            Ok(text) => Some(text),
            Err(error) => {
                let message = error.node_message(&paths::resolve(&self.policy.repo_root, file));
                self.failed.borrow_mut().get_or_insert(
                    message
                        .strip_prefix("Error: ")
                        .map_or(message.clone(), ToOwned::to_owned),
                );
                None
            }
        }
    }

    pub fn text_of(&self, file: &str) -> Rc<str> {
        FactsSource::text_of(self, file)
    }

    fn parsed(&self, file: &str) -> Parsed {
        if let Some(known) = self.parsed.borrow().get(file) {
            return known.clone();
        }
        let held = self.texts.borrow().get(file).map(Rc::clone);
        let parse = |text: &str| self.policy.extractor().read(file, text);
        let read = match held {
            Some(text) => parse(&text),
            None => self.read(file).as_deref().map_or_default(parse),
        };
        let parsed = Parsed {
            facts: Rc::new(read.facts),
            unparsed: read.unparsed,
            unsure: read.unsure,
        };
        self.parsed
            .borrow_mut()
            .insert(file.to_owned(), parsed.clone());
        parsed
    }

    pub fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
        FactsSource::facts_of(self, file)
    }

    pub fn is_unparsed(&self, file: &str) -> bool {
        FactsSource::is_unparsed(self, file)
    }

    pub fn is_unsure(&self, file: &str) -> bool {
        FactsSource::is_unsure(self, file)
    }

    /// The first read that failed.
    pub fn failure(&self) -> Option<String> {
        FactsSource::failure(self)
    }
}

impl FactsSource for FactsCache<'_, '_> {
    fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
        self.parsed(file).facts
    }

    fn text_of(&self, file: &str) -> Rc<str> {
        if let Some(known) = self.texts.borrow().get(file) {
            return Rc::clone(known);
        }
        let text: Rc<str> = Rc::from(self.read(file).unwrap_or_default());
        self.texts
            .borrow_mut()
            .insert(file.to_owned(), Rc::clone(&text));
        text
    }

    // A file no pack is to read is not opened for either answer: it may be one that cannot be.
    fn is_unparsed(&self, file: &str) -> bool {
        self.policy.reads(file) && self.parsed(file).unparsed
    }

    fn is_unsure(&self, file: &str) -> bool {
        self.policy.reads(file) && self.parsed(file).unsure
    }

    fn failure(&self) -> Option<String> {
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
    let cache = FactsCache::new(policy, file_system);
    evaluate_tree_through(
        policy,
        file_system,
        &cache,
        walked,
        config_path,
        Vec::new(),
        options,
    )
}

/// The pass over the facts the host holds, so a family evaluated beside it reads and parses no
/// file again. `refused` is what that family's own kind check found, merged into the one refusal.
pub fn evaluate_tree_through(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    facts: &dyn FactsSource,
    walked: Vec<String>,
    config_path: &str,
    refused: Vec<KindRefusal>,
    options: CollectOptions,
) -> Result<Evaluated, EvaluateError> {
    // The second kind check (ADR 3): the TypeScript pack produces every kind, so it never fires
    // over it.
    let files = policy.evaluated(&walked);
    let mut refusals = policy.kind_refusals_over(&files);
    refusals.extend(refused);
    if !refusals.is_empty() {
        return Err(EvaluateError::Refused(ConfigInvalid {
            config_path: config_path.to_owned(),
            detail: kind_refusal_sentence(&refusals),
        }));
    }
    let mut findings = collect_findings(
        TreeRules::of(policy),
        file_system,
        &files,
        &Texts::new(&|file| facts.text_of(file), &|file| Read {
            facts: facts.facts_of(file),
            unparsed: facts.is_unparsed(file),
        }),
        |file| facts.facts_of(file),
        options,
    );
    let (once, again) = once_for_each_id(&policy.ids, findings.violations);
    findings.violations = once;
    findings.repeated.extend(again);
    findings.unparsed = policy.unparsed_among(&files, |file| facts.is_unparsed(file));
    if let Some(failure) = facts.failure() {
        return Err(EvaluateError::Read(failure));
    }
    Ok(Evaluated {
        files: walked,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::{
        EvaluateError, FactsCache, FactsSource, evaluate_tree_through, evaluate_tree_use_case,
    };
    use crate::kernel::facts::SourceFacts;
    use crate::modules::policy::domain::collect::CollectOptions;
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
    fn a_text_is_read_once_and_a_missing_one_fails_the_pass() {
        let policy = fixture::policy();
        let fs = FileSystemFake::new(Vec::<String>::new(), &[("src/a.ts", "export const a = 1;")]);
        let cache = FactsCache::new(&policy, &fs);
        assert_eq!(&*cache.text_of("src/a.ts"), "export const a = 1;");
        assert!(Rc::ptr_eq(
            &cache.text_of("src/a.ts"),
            &cache.text_of("src/a.ts")
        ));
        assert_eq!(cache.failure(), None);
        assert_eq!(&*cache.text_of("src/gone.ts"), "");
        assert!(cache.failure().unwrap().starts_with("ENOENT"));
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

    /// A host's own facts: the files are never read through the file system.
    struct Held;

    impl FactsSource for Held {
        fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
            Rc::new(fixture::facts_of(file))
        }

        fn text_of(&self, _: &str) -> Rc<str> {
            Rc::default()
        }

        fn is_unparsed(&self, file: &str) -> bool {
            file == "src/b.ts"
        }

        fn is_unsure(&self, _: &str) -> bool {
            false
        }

        fn failure(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn the_facts_are_the_hosts() {
        let policy = fixture::policy();
        // An empty file system: a pass that read through it would fail.
        let fs = FileSystemFake::new(Vec::<String>::new(), &[]);
        let evaluated = evaluate_tree_through(
            &policy,
            &fs,
            &Held,
            fixture::files(),
            "architecture.yaml",
            Vec::new(),
            CollectOptions::default(),
        )
        .unwrap();
        // The fixture's cycle, read from the host's facts alone.
        assert_eq!(evaluated.findings.violations.len(), 1);
        assert_eq!(evaluated.findings.unresolved.len(), 1);
        assert_eq!(evaluated.findings.unparsed, ["src/b.ts"]);
    }
}
