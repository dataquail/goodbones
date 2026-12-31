//! `kinds: [value]`: a function that is passed and not called (#405), as `check`, `facts` and a campaign
//! answer it, and that what does not ask for one is not given one.

use std::path::Path;

use goodbones_core::kernel::ordering::Collation;
use serde_json::{Value, json};

use crate::browse_tests::run_in;
use crate::omni_parts_tests::verdicts;
use crate::omni_tests::{POLICY, yaml};
use crate::tests::write;

const PASSED: &str = "pub fn a(x: Option<Option<u8>>) -> Option<u8> { x.map(Option::unwrap) }\n";

fn policy(members: &str) -> String {
    format!(
        "resolve: {{ scopes: [{{ files: \"^src/\", language: rust }}, {{ files: \"^web/\", language: typescript, options: {{ tsconfig: tsconfig.json }} }}], unresolved: off }}\n\
         tree: {{ src/: {{ layout: open, members: [{{ message: m, {members} }}] }} }}\n"
    )
}

fn repository(manifest: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "architecture.yaml", manifest);
    let package = "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    write(dir.path(), "Cargo.toml", package);
    write(dir.path(), "tsconfig.json", "{}");
    for (file, text) in files {
        write(dir.path(), file, text);
    }
    dir
}

fn said(root: &Path, argv: &[&str]) -> (u8, String) {
    let said = run_in(root, argv, &Collation::root(), None);
    (said.code, said.stdout + &said.stderr)
}

/// The names that an entry reports in a text.
fn reported(members: &str, text: &str) -> Vec<String> {
    let dir = repository(&policy(members), &[("src/lib.rs", text)]);
    let argv = ["check", "src", "--json"];
    let out = run_in(dir.path(), &argv, &Collation::root(), None);
    let read: Value = serde_json::from_str(&out.stdout).expect(&out.stderr);
    let violations = read["violations"].as_array().unwrap().iter();
    violations
        .map(|one| one["subject"].as_str().unwrap().to_owned())
        .collect()
}

fn refusal(manifest: &str) -> String {
    let dir = repository(manifest, &[("src/lib.rs", ""), ("web/a.ts", "")]);
    let (code, text) = said(dir.path(), &["check", "src"]);
    assert_eq!(code, 1, "{text}");
    text
}

#[test]
fn a_value_is_reported_to_an_entry_that_lists_it_and_to_no_other() {
    for (entry, expected) in [
        (
            "kinds: [method, path, macro, value], match: [unwrap]",
            &["unwrap"][..],
        ),
        ("kinds: [value], match: \"unw*\"", &["unwrap"]),
        // A class is tried with a character that a name may have.
        ("kinds: [value], match: \"[-u]*\"", &["unwrap"]),
        ("kinds: [value], match: [\"a-*\", \"unw*\"]", &["unwrap"]),
        ("kinds: [value]", &["unwrap"]),
        ("kinds: [value], matchNot: map", &["unwrap"]),
        ("kinds: [value], allow: map", &["unwrap"]),
        ("kinds: [value], allow: unwrap", &[]),
        ("kinds: [method, path, macro], match: [unwrap]", &[]),
        // One without `kinds` is about what is called, as it was.
        ("match: [unwrap]", &[]),
        ("matchNot: other", &["map"]),
        ("allow: map", &[]),
    ] {
        let found = reported(&format!("subject: calls, {entry}"), PASSED);
        assert_eq!(found, expected, "{entry}");
    }
}

#[test]
fn one_in_test_code_is_for_an_entry_with_tests() {
    let text = format!("#[cfg(test)]\nmod t {{\n{PASSED}}}\n");
    let entry = "subject: calls, kinds: [value]";
    assert_eq!(reported(entry, &text), Vec::<String>::new());
    assert_eq!(
        reported(&format!("{entry}, tests: true"), &text),
        ["unwrap"]
    );
}

#[test]
fn an_authored_probe_proves_one_with_a_value_alone() {
    let entry = |source: &str| {
        format!(
            "subject: calls, kinds: [value], match: unwrap, probe: {{ source: \"{source}\", name: unwrap }}"
        )
    };
    let passed = "fn f() { x.map(Option::unwrap); }";
    assert_eq!(reported(&entry(passed), PASSED), ["unwrap"]);
    let text = refusal(&policy(&entry("fn f() { x.unwrap(); }")));
    assert!(text.contains("do not report their own probe"), "{text}");
}

/// It has no `kinds`, so what is passed in the list is not in it.
#[test]
fn a_list_of_calls_has_no_value() {
    let entry = |kinds: &str| {
        format!(
            "subject: {kinds}, files: lib.rs, listedIn: {{ file: src/list.rs, subject: calls }}"
        )
    };
    let listed = |kinds: &str, list: &str| {
        let files = [("src/lib.rs", PASSED), ("src/list.rs", list)];
        let dir = repository(&policy(&entry(kinds)), &files);
        let (code, text) = said(dir.path(), &["check", "src"]);
        (code, text.contains("does not list it"))
    };
    let of_values = "calls, kinds: [value]";
    assert_eq!(listed(of_values, "fn f() { y.unwrap(); }\n"), (0, false));
    assert_eq!(listed(of_values, PASSED), (1, true));
}

/// Wherever `value` can be written and would judge nothing, the manifest does not load.
#[test]
fn an_entry_that_could_report_no_value_is_refused() {
    for (entry, expected) in [
        (
            "kinds: [value], match: \"panic!\"",
            "that of `value` is an identifier",
        ),
        (
            "kinds: [value], match: \"Option::unwrap\"",
            "Write `unwrap`.",
        ),
        ("kinds: [value], match: \"a-b\"", "could never report"),
        ("kinds: [value], match: \"a-*\"", "could never report"),
        ("kinds: [value], match: \"un wrap*\"", "could never report"),
        ("kinds: [value], match: \"9*\"", "could never report"),
        (
            "kinds: [method, value], match: \"a-*\"",
            "could never report",
        ),
        (
            "kinds: [macro, value], match: \"a-*\"",
            "no call has such a name",
        ),
        ("kinds: [value], match: self", "no call has such a name"),
        (
            "kinds: [method, value], match: crate",
            "no call has such a name",
        ),
        ("kinds: [value], in: Option", "states `in`"),
        (
            "kinds: [method, value], declares: [class]",
            "states `declares`",
        ),
        (
            "kinds: [value], listedIn: { file: src/a.rs, subject: calls, kinds: [value] }",
            "members[0].listedIn.kinds: Unexpected key",
        ),
    ] {
        let text = refusal(&policy(&format!("subject: calls, {entry}")));
        assert!(text.contains(expected), "{entry}\n{text}");
    }
    let of_members = refusal(&policy("subject: members, kinds: [value]"));
    assert!(
        of_members.contains("`members` has the kinds"),
        "{of_members}"
    );
    let web = policy("subject: calls, kinds: [value]").replace("src/: {", "web/: {");
    let dir = repository(&web, &[("web/a.ts", "")]);
    let (code, text) = said(dir.path(), &["check", "web"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("kinds \"value\", typescript"), "{text}");
    // Those of 0.5.0 load as they did.
    for entry in [
        "in: Option",
        "declares: [class]",
        "kinds: [method], match: \"a-*\"",
        "match: \"a-*\"",
        "match: self",
    ] {
        assert!(reported(&format!("subject: calls, {entry}"), PASSED).is_empty());
    }
}

#[test]
fn facts_lists_them_apart() {
    let text = format!("{PASSED}#[cfg(test)]\nfn t() {{ x.map(T::u); }}\n");
    let dir = repository(&policy("subject: calls"), &[("src/lib.rs", &text)]);
    let (_, facts) = said(dir.path(), &["facts", "src/lib.rs"]);
    assert!(
        facts.contains("\n  values:\n    unwrap  (value)\n    u  (value, in test code)\n"),
        "{facts}"
    );
    assert!(!facts.contains("(calls, value)"), "{facts}");
    let (_, facts) = said(dir.path(), &["facts", "src/lib.rs", "--json"]);
    let read: Value = serde_json::from_str(&facts).unwrap();
    let calls =
        json!([{ "file": "src/lib.rs", "subject": "calls", "name": "map", "kind": "method" }]);
    assert_eq!(read["memberSites"], calls);
    let value = json!({ "subject": "calls", "name": "unwrap", "kind": "value" });
    assert!(read["sites"].as_array().unwrap().contains(&value));
}

/// An end state is held to it as a rule is, and a term that counts calls has no way to ask.
#[test]
fn a_campaign_meets_one_only_in_an_end_state_that_lists_it() {
    let campaign = |rest: &str| {
        format!(
            "resolve: {{ scopes: [{{ files: \"\", language: rust }}], unresolved: off }}\n\
             tree: {{ src/: {{ layout: open }} }}\n\
             campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"src/**\"]\n\
             \x20   perimeter: {{ glob: \"src/*/\" }}\n{rest}"
        )
    };
    let end_state = |kinds: &str| {
        campaign(&format!(
            "    objectives: {{}}\n    endState: {{ \"~/\": {{ layout: open, members: [{{ message: m, subject: calls, {kinds} match: unwrap }}] }} }}\n"
        ))
    };
    let status = |manifest: &str, source: &str| {
        let dir = repository(manifest, &[("src/s/a.rs", source)]);
        let (_, text) = said(dir.path(), &["campaigns", "status", "src"]);
        // The columns of a line are set apart by more than one space.
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let asked = status(&end_state("kinds: [value],"), PASSED);
    assert!(asked.contains("end-state-members 0% 1 left"), "{asked}");
    let not_asked = status(&end_state(""), PASSED);
    assert!(
        not_asked.contains("end-state-members — 0 left"),
        "{not_asked}"
    );
    // The objective holds what is called and is proved to pass over what is passed.
    let called = "fn f() { x.unwrap(); }";
    let passed = "fn f() { x.map(Option::unwrap); }";
    let term = |more: &str, fires: &str| {
        campaign(&format!(
            "    objectives:\n      o:\n        intent: i\n        holdout: file\n\
             \x20       match: {{ members: {{ subject: calls, name: unwrap{more} }} }}\n\
             \x20       probes:\n          fires: [{{ path: src/s/b.rs, source: \"{fires}\" }}]\n\
             \x20         ignores: [{{ path: src/s/b.rs, source: \"{passed}\" }}]\n"
        ))
    };
    let of_called = status(&term("", called), called);
    assert!(of_called.contains(" o 0% 1 left"), "{of_called}");
    let of_passed = status(&term("", called), PASSED);
    assert!(of_passed.contains(" o — 0 left"), "{of_passed}");
    let unproved = refusal(&term("", passed));
    assert!(unproved.contains("src/s/b.rs did not fire"), "{unproved}");
    let refused = refusal(&term(", kinds: [value]", called));
    assert!(
        refused.contains("match.members.kinds: Unexpected key"),
        "{refused}"
    );
}

/// The two rules of omni-template that have this gap, with the one word that closes it. The fixture stays the
/// policy that was ported, whose own engine passes the case too.
#[test]
fn omnis_two_rules_refuse_the_case_once_they_list_value() {
    let before = "kinds: [method, path, macro]";
    assert_eq!(POLICY.matches(before).count(), 2);
    let after = POLICY.replace(before, "kinds: [method, path, macro, value]");
    let folder = tempfile::tempdir().unwrap();
    for (rule, file) in [
        (
            "domain-no-panics",
            "crates/modules/todos/domain/src/todo/root_ops.rs",
        ),
        (
            "module-code-no-panics",
            "crates/modules/todos/infrastructure/src/repositories/todo/repository_live.rs",
        ),
    ] {
        for (policy, text, word) in [
            (POLICY, "Option::unwrap", "allowed"),
            (after.as_str(), "Option::unwrap", "refused"),
            (after.as_str(), "Option::unwrap_or_default", "allowed"),
        ] {
            let text = PASSED.replace("Option::unwrap", text);
            let entry =
                json!({ "name": "one", "plant": [{ "append": file, "text": text }], word: [rule] });
            let rows = verdicts(folder.path(), &yaml(policy), &entry).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["holds"], true, "{rule} {word}: {rows:?}");
        }
    }
}
