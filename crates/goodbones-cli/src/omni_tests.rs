//! #171's acceptance, and #349's: omni-template's rules in goodbones' vocabulary, held by `test` to
//! omni's own probes over a copy of its fixture workspace (#170's, taken at 35da018).
//!
//! The `[[crate]]`, `[[crate_check]]` and `[[crate_feature]]` rules are in
//! `tests/fixtures/omni-cargo.yaml`, and the other families' beside the workspace itself.

use std::collections::{BTreeMap, BTreeSet};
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
const OTHER_POLICY: &str =
    include_str!("../../goodbones-rust/tests/fixtures/omni/architecture.yaml");

/// So that a case dropped from a file is seen.
const CARGO_VERDICTS: usize = 50;
const OTHER_VERDICTS: usize = 272;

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

/// The verdicts `test` gives, once every one of them holds.
fn held(root: &Path) -> Vec<Value> {
    let (result, terminal, _) = invoke(root, &["test", "--json"], &[], true);
    let printed = terminal.stdout.take();
    let read: Value =
        serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
    let rows = read["expectations"].as_array().unwrap().iter();
    let wrong: Vec<_> = rows.filter(|one| one["holds"] == false).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    read["expectations"].as_array().unwrap().clone()
}

fn cargo_verdicts() -> Vec<Value> {
    let fixture = Fixture::new(POLICY);
    write(fixture.root(), "architecture.test.yaml", CARGO_CASES);
    held(fixture.root())
}

#[test]
fn the_cargo_rules_answer_omnis_probes_as_it_does() {
    assert_eq!(cargo_verdicts().len(), CARGO_VERDICTS);
}

#[test]
fn the_other_rules_answer_omnis_probes_as_it_does_but_where_they_diverge() {
    assert_eq!(held(Path::new(FIXTURE)).len(), OTHER_VERDICTS);
}

/// What `test` plants over is a tree that the same policy passes, the files of no pack among them.
#[test]
fn the_folders_of_the_fixture_hold_only_what_they_name() {
    let (_, terminal, _) = invoke(
        Path::new(FIXTURE),
        &["check", "crates", "xtask", "vendor", "--json"],
        &[],
        true,
    );
    let read: Value = serde_json::from_str(&terminal.stdout.take()).unwrap();
    let found = read["violations"].as_array().unwrap().iter();
    let strays: Vec<_> = found.filter(|one| one["kind"] == "structure").collect();
    assert!(strays.is_empty(), "{strays:#?}");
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

fn words(list: &Value) -> Vec<String> {
    let all = list.as_array().into_iter().flatten();
    all.map(|one| one.as_str().unwrap().to_owned()).collect()
}

/// `#353: what it brings`, or `#361` alone.
fn has_an_owner(said: &str) -> bool {
    let number = said.strip_prefix('#').and_then(|one| one.split(':').next());
    number.is_some_and(|one| !one.is_empty() && one.bytes().all(|one| one.is_ascii_digit()))
}

/// What the two expectations files say, in omni's words.
#[derive(Default)]
struct Stated {
    names: BTreeSet<String>,
    /// The expectation, whether the rule refuses, and omni's rule.
    verdicts: BTreeSet<(String, bool, String)>,
}

/// The omni rule a finding is of: its `id`, or what its message begins with in brackets.
fn omni_rule(finding: &Value) -> String {
    let message = finding["message"].as_str().unwrap();
    let tagged = message
        .strip_prefix('[')
        .and_then(|one| one.split_once(']'));
    let name = || finding["ruleName"].as_str().unwrap();
    tagged.map_or_else(name, |(id, _)| id).to_owned()
}

/// Reads the verdicts `test` gave. A rule that only allows says no message, so which rule of omni's
/// one here is follows from what it reports elsewhere.
fn stated_by(rows: &[Value]) -> Stated {
    let text = |row: &Value, key: &str| row[key].as_str().unwrap().to_owned();
    let mut omnis: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut out = Stated::default();
    for row in rows {
        let findings = row["refusedBy"].as_array().unwrap();
        for rule in findings.iter().map(omni_rule) {
            omnis
                .entry(text(row, "rule"))
                .or_default()
                .insert(rule.clone());
            out.verdicts.insert((text(row, "name"), true, rule));
        }
        out.names.insert(text(row, "name"));
    }
    for row in rows.iter().filter(|one| one["expected"] == "allowed") {
        let rule = text(row, "rule");
        let known = omnis.get(&rule).cloned();
        for one in known.unwrap_or_else(|| BTreeSet::from([rule])) {
            out.verdicts.insert((text(row, "name"), false, one));
        }
    }
    out
}

/// A probe's own expectation, and a second one of it.
fn probes(rule: &str) -> [String; 2] {
    let name = format!("{rule}, its own probe");
    [format!("{name} (2)"), name]
}

/// What is wrong with the probes of omni's rules, a line for each.
fn unproven_rules(cases: &Value, stated: &Stated, known: &mut BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for (rule, said) in cases["rules"].as_object().unwrap() {
        let said = said.as_str().unwrap();
        let there: Vec<String> = probes(rule)
            .into_iter()
            .filter(|one| stated.names.contains(one))
            .collect();
        match (said, there.is_empty()) {
            ("stated", true) => out.push(format!("{rule}: no expectation states its probe")),
            ("stated", false) => {}
            (_, false) => out.push(format!("{rule}: stated, and still with its owner")),
            (_, true) if has_an_owner(said) => {}
            (_, true) => out.push(format!("{rule}: neither stated nor owned, but \"{said}\"")),
        }
        for name in there {
            let verdict = (name.clone(), true, rule.clone());
            if !stated.verdicts.contains(&verdict) {
                out.push(format!("{name}: the rule does not refuse it"));
            }
            known.insert(name);
        }
    }
    out
}

/// What is wrong with a list of omni's named cases, a line for each verdict.
fn unproven_cases(list: &Value, stated: &Stated, known: &mut BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for (name, case) in list.as_object().unwrap() {
        known.insert(name.clone());
        let owner = &case["owner"];
        let whole = owner.as_str();
        let owners = owner.as_object().into_iter().flat_map(|one| one.values());
        let mut said = owners.map(|one| one.as_str().unwrap()).chain(whole);
        if let Some(odd) = said.find(|one| !has_an_owner(one)) {
            out.push(format!("{name}: \"{odd}\" is no owner"));
        }
        if whole.is_some() && stated.names.contains(name) {
            out.push(format!("{name}: stated, and still with its owner"));
        }
        let refused = words(&case["refused"]).into_iter().map(|one| (true, one));
        let allowed = words(&case["allowed"]).into_iter().map(|one| (false, one));
        let verdicts: Vec<(bool, String)> = refused.chain(allowed).collect();
        if verdicts.is_empty() && whole.is_none() {
            out.push(format!("{name}: it has neither a verdict nor an owner"));
        }
        for (refuses, rule) in verdicts {
            let is_owned = whole.is_some() || owner.get(&rule).is_some();
            let word = if refuses { "refuses" } else { "allows" };
            let is_stated = stated
                .verdicts
                .contains(&(name.clone(), refuses, rule.clone()));
            match (is_owned, is_stated) {
                (true, true) => out.push(format!(
                    "{name}: that {rule} {word} it is stated, and still with its owner"
                )),
                (false, false) => {
                    out.push(format!("{name}: nothing states that {rule} {word} it"));
                }
                _ => {}
            }
        }
    }
    out
}

/// What is wrong with the list, a line for each verdict.
fn unaccounted(cases: &Value, stated: &Stated) -> Vec<String> {
    let mut known = BTreeSet::new();
    let mut out = unproven_rules(cases, stated, &mut known);
    out.extend(unproven_cases(&cases["cases"], stated, &mut known));
    out.extend(unproven_cases(&cases["real"], stated, &mut known));
    // What goodbones allows where omni does not is never omni's case, nor is one that omni has not.
    let extra = stated.names.difference(&known);
    let extra = extra.filter(|one| {
        !["allowed here - ", "not omni's - "]
            .iter()
            .any(|own| one.starts_with(own))
    });
    out.extend(extra.map(|one| format!("{one}: a name that the list does not have")));
    out
}

#[test]
fn every_verdict_of_omnis_is_stated_or_has_an_owner() {
    let cases = yaml(CASES);
    let mut rows = cargo_verdicts();
    rows.extend(held(Path::new(FIXTURE)));
    assert_eq!(unaccounted(&cases, &stated_by(&rows)), Vec::<String>::new());
    let of = |list: &str| cases[list].as_object().unwrap().clone();
    assert_eq!(
        ["rules", "cases", "real"].map(|list| of(list).len()),
        [138, 41, 42]
    );
    let real = of("real");
    let verdicts = real
        .values()
        .map(|one| words(&one["refused"]).len() + words(&one["allowed"]).len());
    assert_eq!(verdicts.sum::<usize>(), 45);
    for (rule, said) in of("weaker") {
        assert!(has_an_owner(said.as_str().unwrap()), "{rule}");
        assert_eq!(cases["rules"][&rule], "stated", "{rule}");
    }
}

#[test]
fn a_verdict_in_neither_state_and_one_in_both_are_seen() {
    let row = |name: &str, expected: &str, rule: &str, message: Option<&str>| {
        let found = message.map(|one| serde_json::json!({ "ruleName": rule, "message": one }));
        serde_json::json!({ "name": name, "expected": expected, "rule": rule, "refusedBy": found.into_iter().collect::<Vec<_>>() })
    };
    // `x/0` is omni's `r`, by its message.
    let rows = [
        row("r, its own probe", "refused", "x/0", Some("[r] No.")),
        row("c", "refused", "s", Some("No.")),
        row("c", "allowed", "x/0", None),
        row("allowed here - d", "allowed", "s", None),
    ];
    let stated = stated_by(&rows);
    let of = |rule: &str, case: &str| {
        let text =
            format!("rules: {{ r: \"{rule}\" }}\ncases: {{ c: {{ {case} }} }}\nreal: {{}}\n");
        unaccounted(&yaml(&text), &stated)
    };
    let none = Vec::<String>::new();
    assert_eq!(of("stated", "refused: [s], allowed: [r]"), none);
    assert_eq!(
        of("#1", "refused: [s]"),
        ["r: stated, and still with its owner"]
    );
    // The wrong way round, a rule that is not named, and one that waits for its owner.
    assert_eq!(
        of("stated", "refused: [r], allowed: [s]"),
        [
            "c: nothing states that r refuses it",
            "c: nothing states that s allows it"
        ]
    );
    assert_eq!(
        of("stated", "refused: [s, t], owner: { t: \"#1: x\" }"),
        none
    );
    assert_eq!(
        of("stated", "refused: [s], owner: { s: \"#1: x\" }"),
        ["c: that s refuses it is stated, and still with its owner"]
    );
    assert_eq!(
        of("stated", "refused: [s], owner: { t: later }"),
        ["c: \"later\" is no owner"]
    );
    // What is allowed here states nothing of omni's, also under omni's name.
    let text = "rules: { r: stated, q: stated }\ncases: { d: { refused: [s] } }\nreal: {}\n";
    let renamed = [
        row("r, its own probe", "allowed", "x/0", None),
        row("d", "allowed", "s", None),
    ];
    assert_eq!(
        unaccounted(&yaml(text), &stated_by(&renamed)),
        [
            "r, its own probe: the rule does not refuse it",
            "q: no expectation states its probe",
            "d: nothing states that s refuses it"
        ]
    );
}

#[test]
fn the_manifests_claim_no_rule_that_is_not_stated() {
    for (rule, said) in yaml(CASES)["rules"].as_object().unwrap() {
        let is_claimed = [POLICY, OTHER_POLICY].iter().any(|manifest| {
            manifest.contains(&format!("[{rule}]")) || manifest.contains(&format!("id: {rule}\n"))
        });
        assert!(
            said == "stated" || !is_claimed,
            "no probe of `{rule}` is stated, but a manifest has a rule claiming it"
        );
    }
}
