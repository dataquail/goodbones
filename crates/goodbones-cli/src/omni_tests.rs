//! omni-template's architecture policy in goodbones' vocabulary, held by `test` to omni's own probes
//! and cases (#361). The policy, the workspace it is over and what each holds are in
//! `goodbones-rust/tests/fixtures/omni`, whose README says where they are from.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use serde_json::Value;

use crate::tests::{invoke, invoke_by, write};

pub(crate) const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-rust/tests/fixtures/omni"
);
pub(crate) const POLICY: &str =
    include_str!("../../goodbones-rust/tests/fixtures/omni/architecture.yaml");
/// Every rule of omni's with the one here that states it, and every case.
const CASES: &str = include_str!("../tests/fixtures/omni-cases.yaml");

/// So that a case dropped from one of the files that are not omni's is seen.
const DIFFERENCES: usize = 52;
const ENGINE: usize = 296;

pub(crate) fn yaml(text: &str) -> Value {
    parse_yaml(text).unwrap().value.to_serde()
}

fn printed(arguments: &[&str]) -> (bool, Value) {
    let (result, terminal, _) = invoke(Path::new(FIXTURE), arguments, &[], true);
    let printed = terminal.stdout.take();
    let read = serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
    (result.is_ok(), read)
}

/// What a plant is planted over is a tree that the same policy passes, the slack of its grants and the
/// files of no pack among it.
#[test]
fn the_workspace_as_it_stands_is_allowed() {
    let (passes, report) = printed(&["check", "crates", "xtask", "--json"]);
    for list in ["violations", "unresolved", "unparsed", "unread"] {
        assert_eq!(report[list], serde_json::json!([]), "{list}");
    }
    assert!(passes);
}

/// The verdicts `test` gives for a file, once every one of them holds.
pub(crate) fn held(file: &str) -> Vec<Value> {
    let (_, read) = printed(&["test", file, "--json"]);
    let rows = read["expectations"].as_array().unwrap();
    let wrong: Vec<_> = rows.iter().filter(|one| one["holds"] == false).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    rows.clone()
}

#[test]
fn goodbones_differs_from_the_xtask_as_the_epic_says() {
    let rows = held("differences.test.yaml");
    assert_eq!(rows.len(), DIFFERENCES);
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let known = ["accepted - ", "undecided - "];
        assert!(known.iter().any(|one| name.starts_with(one)), "{name}");
    }
}

#[test]
fn the_edges_of_the_rules_hold() {
    assert_eq!(held("engine.test.yaml").len(), ENGINE);
}

/// The edit that omni-template can make since #406. The policy here is without it, so engine.test.yaml
/// has the same plant as allowed.
#[test]
fn a_table_for_a_triple_is_refused_once_the_policy_says_so() {
    let forbid = "forbid: [target_arch, target_family, target_os, target_env]\n";
    assert_eq!(POLICY.matches(forbid).count(), 1);
    let stated = POLICY.replace(forbid, &format!("{forbid}          triples: true\n"));
    let plant = |file: &str, word: &str| {
        serde_json::json!({
            "name": file,
            "plant": [{ "append": file, "text": "\n[target.wasm32-unknown-unknown.dependencies]\n" }],
            word: ["target-cfg-only-in-runtime"],
        })
    };
    let plants = serde_json::json!({
        "roots": ["crates", "xtask"],
        "plants": [
            plant("crates/database/Cargo.toml", "refused"),
            plant("crates/platform-worker/Cargo.toml", "allowed"),
        ],
    });
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "architecture.yaml", &stated);
    write(folder.path(), "one.test.json", &plants.to_string());
    let config = folder.path().join("architecture.yaml");
    let one = folder.path().join("one.test.json");
    let asked = |argv: &[&str]| -> Value {
        let (result, terminal, _) = invoke_by(Path::new(FIXTURE), config.to_str(), argv, &[], true);
        let printed = terminal.stdout.take();
        assert!(result.is_ok(), "{result:?}\n{printed}");
        serde_json::from_str(&printed).unwrap()
    };
    // The tree as it stands has no such table.
    let report = asked(&["check", "crates", "xtask", "--json"]);
    assert_eq!(report["violations"], serde_json::json!([]));
    let judged = asked(&["test", one.to_str().unwrap(), "--json"]);
    assert_eq!(judged["expectations"].as_array().unwrap().len(), 2);
}

/// Whether a rule here says in what it reports which of omni's it is: by its name, or by what its
/// message begins with in brackets.
fn names(finding: &Value, id: &str) -> bool {
    let tag = format!("[{id}] ");
    finding["ruleName"] == id || finding["message"].as_str().unwrap().starts_with(&tag)
}

/// What the list says that no verdict states, and what the verdicts have that the list does not, a
/// line for each.
fn unaccounted(cases: &Value, rows: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    let mut known = BTreeSet::new();
    let rules = cases["rules"].as_object().unwrap();
    let mut look = |name: &str, word: &str, id: &str| {
        known.insert(name.to_owned());
        let Some(rule) = rules.get(id) else {
            out.push(format!("{name}: the list has no rule {id}"));
            return;
        };
        let found = rows
            .iter()
            .find(|one| one["name"] == name && one["expected"] == word && one["rule"] == *rule);
        let Some(found) = found else {
            out.push(format!("{name}: nothing states that {id} is {word}"));
            return;
        };
        for finding in found["refusedBy"].as_array().unwrap() {
            if !names(finding, id) {
                let rule = &finding["ruleName"];
                out.push(format!("{name}: {rule} does not say that it is {id}"));
            }
        }
    };
    // `[slack]` has no probe of its own: its two cases are of omni's own tree.
    for id in rules.keys().filter(|one| *one != "allowlist-slack") {
        look(&format!("{id}, its own probe"), "refused", id);
    }
    let mut empty = Vec::new();
    for (name, case) in ["cases", "real"]
        .iter()
        .flat_map(|list| cases[list].as_object().unwrap())
    {
        let mut verdicts = 0;
        for word in ["refused", "allowed"] {
            for id in case[word].as_array().into_iter().flatten() {
                verdicts += 1;
                look(name, word, id.as_str().unwrap());
            }
        }
        if (verdicts == 0) != case["elsewhere"].is_string() {
            empty.push(format!("{name}: it needs verdicts, or a tool that has it"));
        }
    }
    out.extend(empty);
    let stated: BTreeSet<String> = rows
        .iter()
        .map(|one| one["name"].as_str().unwrap().to_owned())
        .collect();
    let extra = stated.difference(&known);
    out.extend(extra.map(|one| format!("{one}: a name that the list does not have")));
    out
}

#[test]
fn every_rule_and_case_of_omnis_is_stated() {
    let cases = yaml(CASES);
    let rows = held("architecture.test.yaml");
    assert_eq!(unaccounted(&cases, &rows), Vec::<String>::new());
    let of = |list: &str| cases[list].as_object().unwrap().clone();
    // The 138, and `allowlist-slack`.
    assert_eq!(
        ["rules", "cases", "real"].map(|list| of(list).len()),
        [139, 41, 42]
    );
    // Their verdicts too: a case may lose one of its rules here and in the file at once.
    let verdicts = |list: &str| -> usize {
        let words = |case: &Value| {
            let of = |word: &str| case[word].as_array().map_or(0, Vec::len);
            of("refused") + of("allowed")
        };
        cases[list].as_object().unwrap().values().map(words).sum()
    };
    assert_eq!([verdicts("cases"), verdicts("real")], [45, 45]);
    let elsewhere = of("cases").into_iter().chain(of("real"));
    let elsewhere: Vec<String> = elsewhere
        .filter(|(_, case)| case["elsewhere"].is_string())
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        elsewhere,
        ["cargo-deny: omni-postgres wraps tokio-postgres for database"]
    );
}

#[test]
fn a_line_of_the_list_that_nothing_states_is_seen() {
    let row = |name: &str, expected: &str, rule: &str, found: Value| serde_json::json!({ "name": name, "expected": expected, "rule": rule, "refusedBy": found });
    let by = |message: &str| serde_json::json!([{ "ruleName": "x/0", "message": message }]);
    let rows = [
        row("r, its own probe", "refused", "x/0", by("[r] No.")),
        row("c", "allowed", "x/0", serde_json::json!([])),
    ];
    let of = |rules: &str, case: &str, rows: &[Value]| {
        let text = format!("rules: {{ {rules} }}\ncases: {{ c: {{ {case} }} }}\nreal: {{}}\n");
        unaccounted(&yaml(&text), rows)
    };
    let none = Vec::<String>::new();
    assert_eq!(of("r: x/0", "allowed: [r]", &rows), none);
    // The wrong way round, a rule that is another here, and one that the list has not.
    assert_eq!(
        of("r: x/0", "refused: [r]", &rows),
        ["c: nothing states that r is refused"]
    );
    assert_eq!(
        of("r: x/1", "allowed: [r]", &rows),
        [
            "r, its own probe: nothing states that r is refused",
            "c: nothing states that r is allowed"
        ]
    );
    assert_eq!(
        of("r: x/0", "allowed: [s]", &rows),
        ["c: the list has no rule s"]
    );
    // A rule that refuses, and says that it is another.
    let odd = [
        row("r, its own probe", "refused", "x/0", by("[s] No.")),
        rows[1].clone(),
    ];
    assert_eq!(
        of("r: x/0", "allowed: [r]", &odd),
        ["r, its own probe: \"x/0\" does not say that it is r"]
    );
    // A case with no verdict and no other tool, and an expectation of no case.
    assert_eq!(
        of("r: x/0", "allowed: []", &rows),
        [
            "c: it needs verdicts, or a tool that has it",
            "c: a name that the list does not have"
        ]
    );
}

/// The modules that a glob over source files names: `root_ops` of `../domain/src/*/root_ops.rs`.
fn modules(glob: &str) -> Vec<String> {
    let (_, below) = glob.split_once("/src/").unwrap_or_default();
    below
        .split('/')
        .map(|one| one.trim_end_matches(".rs"))
        .filter(|one| !one.trim_matches('*').is_empty() && !one.starts_with('{'))
        .filter(|one| !["lib", "mod"].contains(one))
        .map(str::to_owned)
        .collect()
}

/// Every text under `match` and `matchNot` of each `deny`, by the crate folder it is of.
fn denied(node: &Value, out: &mut BTreeMap<String, BTreeSet<String>>) {
    let texts = |one: &Value| match one {
        Value::String(text) => vec![text.clone()],
        Value::Array(all) => all
            .iter()
            .filter_map(|one| one.as_str().map(str::to_owned))
            .collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Vec::new(),
    };
    for entry in node["deny"].as_array().into_iter().flatten() {
        for glob in ["match", "matchNot"]
            .iter()
            .flat_map(|key| texts(&entry[key]))
        {
            let folder: Vec<&str> = glob.split('/').take(2).collect();
            out.entry(folder.join("/"))
                .or_default()
                .extend(modules(&glob));
        }
    }
    match node {
        Value::Object(fields) => fields.values().for_each(|one| denied(one, out)),
        Value::Array(all) => all.iter().for_each(|one| denied(one, out)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// An inline module is in the file around it, so a `deny` over files does not see one. ADR 7 asks that
/// every name a `deny` has is in the entry that refuses it inline.
#[test]
fn a_tier_that_a_deny_names_is_never_inline() {
    let policy = yaml(POLICY);
    let crates = &policy["tree"]["crates/"]["children"];
    let entries = [
        (
            "crates/modules",
            &crates["modules/"]["children"]["{module}/"],
        ),
        ("crates/kernel", &crates["kernel/"]),
        ("crates/platform-infra", &crates["platform-infra/"]),
    ];
    let mut named = BTreeMap::new();
    denied(&policy["tree"], &mut named);
    for (folder, node) in entries {
        let listed: BTreeSet<&str> = node["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|one| one["id"] == "a-tier-is-a-file")
            .flat_map(|one| one["match"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .collect();
        let found = named.remove(folder).unwrap();
        assert!(!found.is_empty(), "{folder}");
        let missing: Vec<_> = found
            .iter()
            .filter(|one| !listed.contains(one.as_str()))
            .collect();
        assert!(missing.is_empty(), "{folder}: {missing:?}");
    }
    // Of the other crates a `deny` names the whole, and no module.
    assert!(named.values().all(BTreeSet::is_empty), "{named:?}");
}
