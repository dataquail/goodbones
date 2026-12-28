//! Judging one file's place in the tree: the siblings it owes, the shape of its concept name, and
//! whether its folder admits it. Ported from `evaluateStructure` in
//! `packages/core/src/core/structure.ts`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::kernel::facts::SourceFacts;
use crate::kernel::text_regex::TextRegex;
use crate::kernel::violation::{Violation, ViolationKind, asked_by};
use crate::kernel::walked::Entry;
use crate::modules::policy::domain::members::{CompiledListing, said_in};
use crate::modules::policy::domain::patterns::any_matches;
use crate::modules::policy::domain::structure::{
    CompiledStructure, CompiledStructureLines, CompiledStructureParity, FileKind, Placed,
    basename_of, dirname_of, first_naming_match, naming_satisfied, owes, required_siblings_of,
};
use crate::ports::FileSystem;

fn violation(rule_name: &str, message: &str, file: &str, subject: &str) -> Violation {
    Violation {
        kind: ViolationKind::Structure,
        rule_name: rule_name.to_owned(),
        message: message.to_owned(),
        file: file.to_owned(),
        subject: Some(subject.to_owned()),
    }
}

/// Whether what a rule asks for is there. An entry asks for a file, by its own name; a string is
/// answered by whatever the disk has there.
pub fn is_there(rule: &CompiledStructureParity, file_system: &dyn FileSystem, path: &str) -> bool {
    if rule.from_root {
        file_system.is_file(path)
    } else {
        file_system.exists(path)
    }
}

/// The lines of a text: what follows the last line end is one more, if it is anything.
pub fn lines_of(text: &str) -> usize {
    text.lines().count()
}

/// The finding of a file with too many lines. It counts them in its message and not in its subject,
/// or a baseline would forget the file at each line it grows by.
fn too_long(rule: &CompiledStructureLines, file: &str, count: usize) -> Violation {
    Violation {
        kind: ViolationKind::Structure,
        rule_name: rule.name.clone(),
        message: format!(
            "{} ({count} {}, and the most is {})",
            rule.message,
            if count == 1 { "line" } else { "lines" },
            rule.max
        ),
        file: file.to_owned(),
        subject: None,
    }
}

/// What a file says, as a rule about another one reads it.
#[derive(Clone, Default)]
pub struct Read {
    pub facts: Rc<SourceFacts>,
    /// The facts are not all it says.
    pub unparsed: bool,
}

/// The names of a file that are a list.
pub enum Names {
    /// The file is not there.
    Missing,
    Unparsed,
    Read {
        listed: HashSet<String>,
        /// Those in test code, which list nothing for a build.
        in_tests: HashSet<String>,
    },
}

/// Which names of a file: of a subject, in what these patterns say.
type WhichNames = (&'static str, Vec<String>);

/// What a pass reads of files that others ask about: their texts, and the names in them. Many files may
/// ask one for the same, so each answer is kept, for as long as the pass takes.
pub struct Texts<'t> {
    text_of: &'t dyn Fn(&str) -> Rc<str>,
    read: &'t dyn Fn(&str) -> Read,
    /// By the file, and then by what is asked of it.
    names: RefCell<HashMap<String, HashMap<WhichNames, Rc<Names>>>>,
    /// By the file, and then by the expression as it is written.
    holds: RefCell<HashMap<String, HashMap<String, bool>>>,
}

impl<'t> Texts<'t> {
    /// `read` is asked for a file that lists names, walked or not.
    pub fn new(text_of: &'t dyn Fn(&str) -> Rc<str>, read: &'t dyn Fn(&str) -> Read) -> Self {
        Self {
            text_of,
            read,
            names: RefCell::default(),
            holds: RefCell::default(),
        }
    }

    pub fn of(&self, file: &str) -> Rc<str> {
        (self.text_of)(file)
    }

    /// The names that `file` lists for a file which the rule of `listing` selects by `held`.
    pub fn names(
        &self,
        listing: &CompiledListing,
        held: &[Option<String>],
        file: &str,
        file_system: &dyn FileSystem,
    ) -> Rc<Names> {
        let which = (listing.subject.as_str(), listing.holders(held));
        let known = self.names.borrow();
        if let Some(names) = known.get(file).and_then(|one| one.get(&which)) {
            return Rc::clone(names);
        }
        drop(known);
        let names = Rc::new(if file_system.is_file(file) {
            let read = (self.read)(file);
            if read.unparsed {
                Names::Unparsed
            } else {
                let (mut listed, mut in_tests) = (HashSet::new(), HashSet::new());
                for site in said_in(&read.facts).filter(|one| listing.takes(held, *one)) {
                    let names = if site.test {
                        &mut in_tests
                    } else {
                        &mut listed
                    };
                    names.insert(site.name.to_owned());
                }
                Names::Read { listed, in_tests }
            }
        } else {
            Names::Missing
        });
        self.names
            .borrow_mut()
            .entry(file.to_owned())
            .or_default()
            .insert(which, Rc::clone(&names));
        names
    }

    /// Whether a file was asked for the names it lists, and does not parse.
    pub fn is_unparsed_list(&self, file: &str) -> bool {
        let known = self.names.borrow();
        let mut asked = known.get(file).into_iter().flat_map(HashMap::values);
        asked.any(|names| matches!(**names, Names::Unparsed))
    }

    /// Whether the text of a file matches.
    pub fn holds(&self, content: &TextRegex, file: &str) -> bool {
        let written = content.to_string();
        let known = self.holds.borrow();
        if let Some(answer) = known.get(file).and_then(|one| one.get(&written)) {
            return *answer;
        }
        drop(known);
        let answer = content.is_match(&self.of(file));
        self.holds
            .borrow_mut()
            .entry(file.to_owned())
            .or_default()
            .insert(written, answer);
        answer
    }
}

/// The finding of the layout: a file its folder does not name, or one in a folder that no rule is
/// about.
fn said(placed: &Placed<'_>, file: &str) -> Violation {
    let subject = if placed.stray {
        dirname_of(file)
    } else {
        basename_of(file)
    };
    violation(placed.rule, placed.message, file, subject)
}

/// What the strict folders say of the files that are no source: `entries`, less those `is_judged` is
/// true of, which [`evaluate_structure`] has judged. A folder the walk never enters is one entry,
/// which nothing admits.
pub fn evaluate_entries(
    structure: &CompiledStructure,
    entries: &[Entry],
    is_judged: impl Fn(&str) -> bool,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for entry in entries
        .iter()
        .filter(|one| one.unentered || !is_judged(&one.path))
    {
        let placed = structure.placed_entry(entry);
        let Some(placed) = placed.filter(|one| !one.admitted) else {
            continue;
        };
        out.push(if entry.unentered {
            let message = format!("{} (no walk enters a folder of this name)", placed.message);
            violation(placed.rule, &message, &entry.path, basename_of(&entry.path))
        } else {
            said(&placed, &entry.path)
        });
    }
    out
}

/// Parity first (one violation per missing sibling, or per one that does not hold what its `content`
/// asks for: that one is of the sibling, by the file that asks), then the lines, then naming, then
/// layout: the one rule [`CompiledStructure::placed`] finds, where it does not admit the file.
pub fn evaluate_structure(
    structure: &CompiledStructure,
    file_system: &dyn FileSystem,
    texts: &Texts<'_>,
    file: &str,
) -> Vec<Violation> {
    let mut violations = Vec::new();
    for rule in &structure.parity {
        if !owes(rule, file) {
            continue;
        }
        for sibling in required_siblings_of(rule, file) {
            if !is_there(rule, file_system, &sibling) {
                violations.push(violation(&rule.name, &rule.message, file, &sibling));
            } else if let Some(content) = &rule.content
                && !texts.holds(content, &sibling)
            {
                let message = format!("{} ({file} asks it for {content})", rule.message);
                violations.push(violation(
                    &rule.name,
                    &message,
                    &sibling,
                    &asked_by(file, &rule.name),
                ));
            }
        }
    }

    for rule in structure.lines.iter().filter(|rule| rule.selects(file)) {
        let count = lines_of(&texts.of(file));
        if count > rule.max {
            violations.push(too_long(rule, file, count));
        }
    }

    for rule in &structure.naming {
        if any_matches(&rule.file_not, file) {
            continue;
        }
        if let Some(named) = first_naming_match(rule, file)
            && !naming_satisfied(rule, &named)
        {
            violations.push(violation(&rule.name, &rule.message, file, &named.subject));
        }
    }

    let placed = structure.placed(file, FileKind::Source);
    violations.extend(
        placed
            .filter(|one| !one.admitted)
            .map(|one| said(&one, file)),
    );
    violations
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::kernel::errors::PatternInvalid;
    use crate::kernel::js_regex::JsRegex;
    use crate::modules::manifest::domain::rules::StructureConfig;
    use crate::modules::policy::domain::structure::{
        compile_structure, structure_rules_failing_their_probe,
    };
    use crate::testing::FileSystemFake;

    const PROBE_AT: &str = "packages/server/src/modules/alpha/domain/thing";
    const MOD: &str = "^packages/server/src/modules/[^/]+";

    fn no_text(_: &str) -> Rc<str> {
        Rc::default()
    }

    struct AllPresent;

    impl FileSystem for AllPresent {
        fn exists(&self, _: &str) -> bool {
            true
        }
        fn is_file(&self, _: &str) -> bool {
            true
        }
        fn read_text(&self, _: &str) -> Result<String, crate::ports::ReadError> {
            Err(crate::ports::ReadError::NotFound)
        }
        fn list(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
    }

    fn compile_value(mut value: Value) -> Result<CompiledStructure, PatternInvalid> {
        for key in ["roots", "folders", "parity", "naming"] {
            if value.get(key).is_none() {
                value[key] = json!([]);
            }
        }
        let config: StructureConfig = serde_json::from_value(value).unwrap();
        compile_structure(&config)
    }

    fn config() -> Value {
        json!({
            "roots": [{
                "name": "server-module-taxonomy",
                "message": "This folder is not part of the taxonomy.",
                "probe": { "path": "packages/server/src/modules/alpha/helpers/probe.ts" },
                "path": format!("{MOD}/"),
            }],
            "folders": [
                {
                    "name": "commands-folder",
                    "message": "commands/ holds a *.command.ts and its *.handler.ts.",
                    "probe": { "path": "packages/server/src/modules/alpha/commands/stray.ts" },
                    "folder": format!("{MOD}/commands$"),
                    "files": ["\\.command\\.ts$", "\\.handler\\.ts$", "\\.test\\.tsx?$"],
                },
                {
                    "name": "domain-is-a-container",
                    "message": "domain/ admits no direct files.",
                    "probe": { "path": "packages/server/src/modules/alpha/domain/stray.ts" },
                    "folder": format!("{MOD}/domain$"),
                    "files": [],
                },
                {
                    "name": "subdomain-folder",
                    "message": "A subdomain admits its DDD stereotypes.",
                    "probe": { "path": "packages/server/src/modules/alpha/domain/one/stray.ts" },
                    "folder": format!("{MOD}/domain/(?!ports$)[^/]+$"),
                    "files": ["\\.root\\.ts$", "\\.repository\\.ts$"],
                },
                {
                    "name": "ports-is-a-container",
                    "message": "ports/ admits no direct files.",
                    "probe": { "path": "packages/server/src/modules/alpha/domain/ports/stray.ts" },
                    "folder": format!("{MOD}/domain/ports$"),
                    "files": [],
                },
            ],
            "parity": [
                {
                    "name": "command-handler-test",
                    "message": "Every command handler needs a sibling test.",
                    "probe": { "path": "packages/server/src/modules/alpha/commands/do-thing.handler.ts" },
                    "file": format!("{MOD}/commands/[^/]+\\.handler\\.ts$"),
                    "requires": ["{base}.test.ts"],
                },
                {
                    "name": "repository-port-counterparts",
                    "message": "Every repository port needs its infrastructure trio.",
                    "probe": { "path": "packages/server/src/modules/alpha/domain/one/one.repository.ts" },
                    "file": format!("{MOD}/domain/[^/]+/[^/]+\\.repository\\.ts$"),
                    "requires": [
                        "../../infrastructure/repositories/{base}-live.ts",
                        "../../infrastructure/repositories/{base}-fake.ts",
                    ],
                },
                {
                    "name": "endpoint-test",
                    "message": "Every endpoint needs an integration test.",
                    "probe": { "path": "packages/server/src/modules/alpha/interface/http/get-thing.endpoint.ts" },
                    "file": format!("{MOD}/interface/http/[^/]+\\.endpoint\\.ts$"),
                    "fileNot": ["/login\\.endpoint\\.ts$"],
                    "requires": ["{base}.integration.test.ts"],
                },
            ],
        })
    }

    fn names_at(file: &str, file_system: &dyn FileSystem) -> Vec<String> {
        evaluate_structure(
            &compile_value(config()).unwrap(),
            file_system,
            &Texts::new(&no_text, &|_| Read::default()),
            file,
        )
        .into_iter()
        .map(|one| one.rule_name)
        .collect()
    }

    fn none() -> FileSystemFake {
        FileSystemFake::new(Vec::<String>::new(), &[])
    }

    #[test]
    fn layout() {
        assert!(
            names_at(
                "packages/server/src/modules/todos/commands/create-todo.handler.ts",
                &AllPresent
            )
            .is_empty()
        );
        assert_eq!(
            names_at(
                "packages/server/src/modules/todos/commands/helpers.ts",
                &AllPresent
            ),
            ["commands-folder"]
        );
        assert_eq!(
            names_at(
                "packages/server/src/modules/todos/domain/anything.ts",
                &AllPresent
            ),
            ["domain-is-a-container"]
        );
        assert_eq!(
            names_at(
                "packages/server/src/modules/todos/domain/ports/stray.ts",
                &AllPresent
            ),
            ["ports-is-a-container"]
        );
        assert_eq!(
            names_at(
                "packages/server/src/modules/todos/helpers/thing.ts",
                &AllPresent
            ),
            ["server-module-taxonomy"]
        );
        assert!(names_at("packages/server/src/platform/ids/user-id.ts", &AllPresent).is_empty());
    }

    #[test]
    fn layout_subjects_are_the_basename_and_the_folder() {
        let structure = compile_value(config()).unwrap();
        let subject = |file: &str| {
            evaluate_structure(
                &structure,
                &AllPresent,
                &Texts::new(&no_text, &|_| Read::default()),
                file,
            )[0]
            .subject
            .clone()
        };
        assert_eq!(
            subject("packages/server/src/modules/todos/commands/helpers.ts").as_deref(),
            Some("helpers.ts")
        );
        assert_eq!(
            subject("packages/server/src/modules/todos/helpers/thing.ts").as_deref(),
            Some("packages/server/src/modules/todos/helpers")
        );
    }

    #[test]
    fn parity() {
        let handler = "packages/server/src/modules/todos/commands/create-todo.handler.ts";
        assert_eq!(names_at(handler, &none()), ["command-handler-test"]);
        let present = FileSystemFake::new(
            ["packages/server/src/modules/todos/commands/create-todo.handler.test.ts"],
            &[],
        );
        assert!(names_at(handler, &present).is_empty());
        assert!(
            !names_at(
                "packages/server/src/modules/auth/interface/http/login.endpoint.ts",
                &none()
            )
            .contains(&"endpoint-test".to_owned())
        );
        assert_eq!(
            names_at(
                "packages/server/src/modules/todos/domain/todo/todos.repository.ts",
                &none()
            ),
            [
                "repository-port-counterparts",
                "repository-port-counterparts"
            ]
        );
    }

    fn parity_rule(requires: &[&str]) -> CompiledStructureParity {
        CompiledStructureParity {
            name: "x".to_owned(),
            place: "x".to_owned(),
            message: "x".to_owned(),
            file: vec![JsRegex::new(".*").unwrap()],
            file_not: Vec::new(),
            requires: requires.iter().map(|one| (*one).to_owned()).collect(),
            captures: Vec::new(),
            from_root: false,
            content: None,
            probe: "x".to_owned(),
        }
    }

    #[test]
    fn required_siblings() {
        let structure = compile_value(config()).unwrap();
        let named = |name: &str| {
            structure
                .parity
                .iter()
                .find(|one| one.name == name)
                .unwrap()
        };
        assert_eq!(
            required_siblings_of(
                named("command-handler-test"),
                "packages/x/commands/create-todo.handler.ts"
            ),
            ["packages/x/commands/create-todo.handler.test.ts"]
        );
        assert_eq!(
            required_siblings_of(
                named("repository-port-counterparts"),
                "packages/server/src/modules/todos/domain/todo/todos.repository.ts"
            ),
            [
                "packages/server/src/modules/todos/infrastructure/repositories/todos.repository-live.ts",
                "packages/server/src/modules/todos/infrastructure/repositories/todos.repository-fake.ts",
            ]
        );
        assert_eq!(
            required_siblings_of(&parity_rule(&["{base}.md"]), "docs/.gitignore"),
            ["docs/.gitignore.md"]
        );
        assert_eq!(
            required_siblings_of(
                &parity_rule(&["./{base}-live.ts", "..//{base}-fake.ts"]),
                "a/b/thing.repository.ts"
            ),
            ["a/b/thing.repository-live.ts", "a/thing.repository-fake.ts"]
        );
        assert_eq!(
            required_siblings_of(&parity_rule(&["{base}.test.ts"]), "index.ts"),
            ["index.test.ts"]
        );
        assert!(names_at("stray.ts", &none()).is_empty());
    }

    #[test]
    fn probes() {
        assert!(structure_rules_failing_their_probe(&compile_value(config()).unwrap()).is_empty());
        let mut widened = config();
        widened["folders"][0]["files"] = json!([".*"]);
        assert_eq!(
            structure_rules_failing_their_probe(&compile_value(widened).unwrap()),
            ["commands-folder"]
        );
        let mut drifted = config();
        drifted["parity"][2]["file"] = json!("^never-matches/");
        assert_eq!(
            structure_rules_failing_their_probe(&compile_value(drifted).unwrap()),
            ["endpoint-test"]
        );
        let mut covered = config();
        covered["folders"].as_array_mut().unwrap().push(json!({
            "name": "catch-all",
            "message": "anything goes",
            "probe": { "path": "packages/server/src/modules/alpha/helpers/probe.ts" },
            "folder": ".*",
            "files": [".*"],
        }));
        assert!(
            structure_rules_failing_their_probe(&compile_value(covered).unwrap())
                .contains(&"server-module-taxonomy".to_owned())
        );
    }

    #[test]
    fn refuses_uncompilable_patterns() {
        let broken = "^packages/(unclosed";
        let base = config();
        for partial in [
            json!({ "roots": [with(&base["roots"][0], json!({ "path": broken }))] }),
            json!({ "folders": [with(&base["folders"][0], json!({ "folder": broken }))] }),
            json!({ "folders": [with(&base["folders"][0], json!({ "files": [broken] }))] }),
            json!({ "parity": [with(&base["parity"][0], json!({ "file": broken }))] }),
            json!({ "parity": [with(&base["parity"][0], json!({ "fileNot": [broken] }))] }),
        ] {
            assert_eq!(compile_value(partial).unwrap_err().pattern, broken);
        }
        assert!(compile_value(json!({})).unwrap().naming.is_empty());
    }

    fn with(base: &Value, patch: Value) -> Value {
        let mut value = base.clone();
        let Value::Object(patch) = patch else {
            panic!("a patch is an object");
        };
        for (key, one) in patch {
            value[&key] = one;
        }
        value
    }

    const KEBAB: &str = "^[a-z0-9]+(?:-[a-z0-9]+)*$";

    fn concept_name() -> Value {
        json!({
            "name": "concept-name",
            "message": "A concept name here is kebab-case.",
            "probe": { "path": format!("{PROBE_AT}/zzProbeStray.root.ts") },
            "file": [format!("^{}/([^/.]+)[^/]*$", PROBE_AT.replace("alpha", "[^/]+"))],
            "subject": 1,
            "convention": KEBAB,
        })
    }

    fn naming(rule: &Value) -> CompiledStructure {
        compile_value(json!({ "naming": [rule] })).unwrap()
    }

    fn at(structure: &CompiledStructure, file: &str) -> Vec<String> {
        evaluate_structure(
            structure,
            &AllPresent,
            &Texts::new(&no_text, &|_| Read::default()),
            file,
        )
        .into_iter()
        .filter_map(|one| one.subject)
        .collect()
    }

    #[test]
    fn naming_conventions() {
        let rule = naming(&concept_name());
        assert!(at(&rule, &format!("{PROBE_AT}/create-todo.root.ts")).is_empty());
        assert!(at(&rule, &format!("{PROBE_AT}/todos.repository-live.ts")).is_empty());
        assert_eq!(
            at(&rule, &format!("{PROBE_AT}/Todos.repository-live.ts")),
            ["Todos"]
        );
        assert_eq!(
            at(&rule, &format!("{PROBE_AT}/TodoAggregate.root.ts")),
            ["TodoAggregate"]
        );
        let exempt = naming(&with(
            &concept_name(),
            json!({ "probe": { "path": format!("{PROBE_AT}/zzProbeStray.id.ts") }, "fileNot": ["\\.root\\.ts$"] }),
        ));
        assert!(at(&exempt, &format!("{PROBE_AT}/TodoAggregate.root.ts")).is_empty());
    }

    #[test]
    fn naming_same_as() {
        let rule = naming(&json!({
            "name": "named-after-its-folder",
            "message": "A root is named after its folder.",
            "probe": { "path": "modules/alpha/domain/beta/zz.root.ts" },
            "file": ["^modules/[^/]+/domain/([^/]+)/([^/.]+)\\.root\\.ts$"],
            "subject": 2,
            "sameAs": 1,
        }));
        assert!(at(&rule, "modules/todos/domain/todo/todo.root.ts").is_empty());
        assert_eq!(
            at(&rule, "modules/todos/domain/todo/user.root.ts"),
            ["user"]
        );
    }

    #[test]
    fn naming_probes_and_edges() {
        let vacuous = naming(&with(
            &concept_name(),
            json!({ "name": "vacuous", "probe": { "path": format!("{PROBE_AT}/anything.ts") }, "convention": "^.*$" }),
        ));
        assert_eq!(structure_rules_failing_their_probe(&vacuous), ["vacuous"]);
        let valid = json!({
            "name": "concept-name",
            "message": "x",
            "probe": { "path": "a/zzProbeStray.ts" },
            "file": ["^a/([^/.]+)[^/]*$"],
            "subject": 1,
            "convention": "^[a-z]+$",
        });
        let broken = "^packages/(unclosed";
        for (field, patch) in [
            ("file", json!({ "file": broken })),
            ("fileNot", json!({ "fileNot": [broken] })),
            ("convention", json!({ "convention": broken })),
        ] {
            let error = compile_value(json!({ "naming": [with(&valid, patch)] })).unwrap_err();
            assert_eq!(error.field, field);
        }
        let mut never_filled = with(&valid, json!({ "sameAs": 7 }));
        never_filled.as_object_mut().unwrap().remove("convention");
        assert_eq!(at(&naming(&never_filled), "a/thing.ts"), ["thing"]);
        assert!(
            at(
                &naming(&with(&valid, json!({ "file": ["^a/[^/]+$"] }))),
                "a/thing.ts"
            )
            .is_empty()
        );
    }
}
