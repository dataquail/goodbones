//! #171's acceptance, and #349's: omni-template's rules in goodbones' vocabulary, held by `test` to
//! omni's own probes over a copy of its fixture workspace (#170's, taken at 35da018).
//!
//! The `[[crate]]`, `[[crate_check]]` and `[[crate_feature]]` rules are in
//! `tests/fixtures/omni-cargo.yaml`, and the other families' beside the workspace itself.

use std::collections::BTreeSet;
use std::path::Path;

use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use serde_json::Value;

use crate::tests::{invoke, write};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-rust/tests/fixtures/omni"
);
const POLICY: &str = include_str!("../tests/fixtures/omni-cargo.yaml");
const CARGO_CASES: &str = include_str!("../tests/fixtures/omni-cargo.test.yaml");
/// Every rule and case of omni's, stated or with the issue that owns it.
const CASES: &str = include_str!("../tests/fixtures/omni-cases.yaml");
const OTHER_CASES: &str =
    include_str!("../../goodbones-rust/tests/fixtures/omni/architecture.test.yaml");
const OTHER_POLICY: &str =
    include_str!("../../goodbones-rust/tests/fixtures/omni/architecture.yaml");

/// So that a case dropped from a file is seen.
const CARGO_VERDICTS: u64 = 43;
const OTHER_VERDICTS: u64 = 153;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new(policy: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(Path::new(FIXTURE), dir.path());
        write(dir.path(), "architecture.yaml", policy);
        Self(dir)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    /// Adds a dependency on a crate the fixture has no other of.
    fn depend(&self, manifest: &str, package: &str) {
        let read = std::fs::read_to_string(self.root().join(manifest)).unwrap();
        let kept: String = read
            .lines()
            .filter(|one| !one.starts_with(&format!("{package} = ")))
            .map(|one| format!("{one}\n"))
            .collect();
        let line = format!("[dependencies]\n{package} = \"1\"\n");
        write(
            self.root(),
            manifest,
            &kept.replacen("[dependencies]\n", &line, 1),
        );
    }

    /// Every violation's message, and what `check` failed with.
    fn check(&self) -> Vec<String> {
        let (result, terminal, _) = invoke(
            self.root(),
            &["check", "crates", "xtask", "--json"],
            &[],
            true,
        );
        let printed = terminal.stdout.borrow().clone();
        let report: Value =
            serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
        let messages: Vec<String> = report["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                assert_eq!(one["kind"], "cargo", "{one}");
                one["message"].as_str().unwrap().to_owned()
            })
            .collect();
        assert_eq!(result.is_ok(), messages.is_empty());
        messages
    }
}

#[test]
fn the_fixture_as_it_stands_is_allowed() {
    assert_eq!(Fixture::new(POLICY).check(), Vec::<String>::new());
}

/// How many verdicts `test` gave, once every one of them holds.
fn holds(root: &Path) -> u64 {
    let (result, terminal, _) = invoke(root, &["test", "--json"], &[], true);
    let printed = terminal.stdout.take();
    let read: Value =
        serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
    let rows = read["expectations"].as_array().unwrap().iter();
    let wrong: Vec<_> = rows.filter(|one| one["holds"] == false).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    read["total"].as_u64().unwrap()
}

#[test]
fn the_cargo_rules_answer_omnis_probes_as_it_does() {
    let fixture = Fixture::new(POLICY);
    write(fixture.root(), "architecture.test.yaml", CARGO_CASES);
    assert_eq!(holds(fixture.root()), CARGO_VERDICTS);
}

#[test]
fn the_other_rules_answer_omnis_probes_as_it_does_but_where_they_diverge() {
    assert_eq!(holds(Path::new(FIXTURE)), OTHER_VERDICTS);
}

/// omni proves slack on its real tree, which the fixture is not: there, `database` drops `time`.
/// Here `database` takes everything it is granted, and then drops `time` too.
#[test]
fn the_slack_check_refuses_an_unused_grant() {
    let database = POLICY.split("  \"crates/database/\":").nth(1).unwrap();
    let database = database.split("\n  \"").next().unwrap();
    let policy = format!(
        "resolve: {{ scopes: [{{ files: \"\", language: rust }}] }}\ncargo:\n  slack:\n    message: \"[allowlist-slack] Delete the entry.\"\ntree:\n  \"crates/database/\":{}\n",
        database.replace("[pretty_assertions]", "[]")
    );
    let fixture = Fixture::new(&policy);
    for name in ["serde_json", "time", "tokio", "uuid"] {
        fixture.depend("crates/database/Cargo.toml", name);
    }
    assert_eq!(fixture.check(), Vec::<String>::new());
    let manifest = fixture.root().join("crates/database/Cargo.toml");
    let read = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        read.replacen(
            "time = \"1\"
",
            "",
            1,
        ),
    )
    .unwrap();
    assert_eq!(
        fixture.check(),
        [
            "[allowlist-slack] Delete the entry. (crates-database: external \"time\", which no crate uses)"
        ]
    );
}

fn yaml(text: &str) -> Value {
    parse_yaml(text).unwrap().value.to_serde()
}

/// A list of `omni-cases.yaml`: each name, and what is said of its verdicts.
fn listed(cases: &Value, list: &str) -> Vec<(String, Vec<String>)> {
    let said = |one: &Value| one.as_str().unwrap().to_owned();
    let all = cases[list].as_object().unwrap().iter();
    all.map(|(name, state)| match state.as_object() {
        Some(verdicts) => (name.clone(), verdicts.values().map(said).collect()),
        None => (name.clone(), vec![said(state)]),
    })
    .collect()
}

/// `#353: what it brings`, or `#361` alone.
fn has_an_owner(said: &str) -> bool {
    let number = said.strip_prefix('#').and_then(|one| one.split(':').next());
    number.is_some_and(|one| !one.is_empty() && one.bytes().all(|one| one.is_ascii_digit()))
}

/// The names the two expectations files state.
fn stated() -> BTreeSet<String> {
    [CARGO_CASES, OTHER_CASES]
        .iter()
        .flat_map(|text| yaml(text)["plants"].as_array().unwrap().clone())
        .map(|one| one["name"].as_str().unwrap().to_owned())
        .collect()
}

/// What is wrong with the list, a line for each name.
fn unaccounted(cases: &Value, stated: &BTreeSet<String>) -> Vec<String> {
    let probe = |rule: &str| format!("{rule}, its own probe");
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for list in ["rules", "cases", "real"] {
        for (name, said) in listed(cases, list) {
            let entry = if list == "rules" { probe(&name) } else { name };
            let is_stated = stated.contains(&entry);
            if let Some(odd) = said
                .iter()
                .find(|one| *one != "stated" && !has_an_owner(one))
            {
                out.push(format!("{entry}: neither stated nor owned, but \"{odd}\""));
            }
            if said.iter().any(|one| one == "stated") {
                if !is_stated {
                    out.push(format!("{entry}: no expectation states it"));
                }
            } else if is_stated {
                out.push(format!("{entry}: stated, and still with its owner"));
            }
            known.insert(entry);
        }
    }
    let extra = stated.iter().filter(|one| {
        // A second probe of one rule, what goodbones allows where omni does not, and a case that omni
        // has not.
        let first = one.strip_suffix(" (2)").unwrap_or(one);
        !known.contains(first)
            && !["allowed here - ", "not omni's - "]
                .iter()
                .any(|own| one.starts_with(own))
    });
    out.extend(extra.map(|one| format!("{one}: a name that the list does not have")));
    out
}

#[test]
fn every_case_of_omnis_is_stated_or_has_an_owner() {
    let cases = yaml(CASES);
    assert_eq!(unaccounted(&cases, &stated()), Vec::<String>::new());
    let counted = ["rules", "cases", "real"].map(|list| listed(&cases, list).len());
    assert_eq!(counted, [138, 41, 42]);
    let rules: BTreeSet<String> = listed(&cases, "rules")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for (rule, said) in listed(&cases, "weaker") {
        assert!(
            rules.contains(&rule) && said.iter().all(|one| has_an_owner(one)),
            "{rule}"
        );
        assert_eq!(cases["rules"][&rule], "stated", "{rule}");
    }
}

#[test]
fn a_case_in_neither_state_and_one_in_both_are_seen() {
    let list = |rule: &str, case: &str| serde_json::json!({ "rules": { "r": rule }, "cases": { "c": case }, "real": {} });
    let stated: BTreeSet<String> = ["r, its own probe", "r, its own probe (2)"]
        .map(ToOwned::to_owned)
        .into();
    let of = |rule: &str, case: &str| unaccounted(&list(rule, case), &stated);
    assert_eq!(of("stated", "#1: x"), Vec::<String>::new());
    assert_eq!(
        of("#1", "#1"),
        ["r, its own probe: stated, and still with its owner"]
    );
    assert_eq!(of("stated", "stated"), ["c: no expectation states it"]);
    assert_eq!(
        of("stated", "later"),
        ["c: neither stated nor owned, but \"later\""]
    );
    let other = ["r, its own probe", "d"].map(ToOwned::to_owned).into();
    assert_eq!(
        unaccounted(&list("stated", "#1"), &other),
        ["d: a name that the list does not have"]
    );
}

#[test]
fn the_manifests_claim_no_rule_that_is_not_stated() {
    for (rule, said) in listed(&yaml(CASES), "rules") {
        let is_claimed = [POLICY, OTHER_POLICY].iter().any(|manifest| {
            manifest.contains(&format!("[{rule}]")) || manifest.contains(&format!("id: {rule}\n"))
        });
        assert!(
            said == ["stated"] || !is_claimed,
            "no probe of `{rule}` is stated, but a manifest has a rule claiming it"
        );
    }
}
