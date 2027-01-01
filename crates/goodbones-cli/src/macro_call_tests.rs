//! A call in the arguments of a macro that are no expressions is a call (#407), and what that makes of a repository that
//! passed on 0.5.0, which read none there.

use crate::attribute_path_tests::{APP, OPEN, over_app, repository, said};
use crate::tests::write;

/// 0.5.0 read no call of these but that of the macro.
const IN_A_BODY: &str = "fn f() { select! { v = rx.recv() => { v.unwrap(); } } }\n";
const WITHOUT: &str = "fn f() { select! { v = rx.recv() => { v.unwrap_or_default(); } } }\n";
const NO_UNWRAP: &str = "{ id: u, message: m, subject: calls, match: unwrap }";

fn reported(members: &str, text: &str) -> Vec<String> {
    let dir = repository(&over_app(&format!("members: [{members}]")), text);
    let out = said(&dir, &["check", "crates", "--json"]).1;
    let end = out.rfind('}').map_or(0, |at| at + 1);
    let read: serde_json::Value = serde_json::from_str(out.get(..end).unwrap()).expect(&out);
    let violations = read["violations"].as_array().unwrap().iter();
    violations
        .map(|one| one["subject"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn each_form_of_an_entry_judges_it() {
    for (entry, text, expected) in [
        (NO_UNWRAP, IN_A_BODY, &["unwrap"][..]),
        (NO_UNWRAP, WITHOUT, &[]),
        (
            "{ message: m, subject: calls, allow: [\"select!\", recv] }",
            IN_A_BODY,
            &["unwrap"],
        ),
        (
            "{ message: m, subject: calls, kinds: [path], match: unwrap }",
            IN_A_BODY,
            &[],
        ),
        (
            "{ message: m, subject: calls, match: \"panic!\" }",
            "fn f() { select! { _ = a => panic!(\"x\") } }\n",
            &["panic!"],
        ),
        (
            "{ message: m, subject: calls, match: Text }",
            "fn f() { select! { Some(a::Text(t)) = ws.next() => {} } }\n",
            &[],
        ),
        (
            "{ message: m, subject: calls, match: Text }",
            "fn f() { select! { t = ws.next() => b(a::Text(t)) } }\n",
            &["Text"],
        ),
        (
            "{ message: m, subject: calls, match: g }",
            "fn f() { select! { t = g() => {} } }\n",
            &[],
        ),
    ] {
        assert_eq!(reported(entry, text), expected, "{entry} {text}");
    }
}

#[test]
fn one_under_test_is_for_an_entry_with_tests() {
    let text = "fn f() { select! { #[cfg(test)] v = rx.recv() => { v.unwrap(); } } }\n";
    let with = "{ message: m, subject: calls, match: unwrap, tests: true }";
    assert_eq!(reported(NO_UNWRAP, text), [""; 0]);
    assert_eq!(reported(with, text), ["unwrap"]);
}

#[test]
fn a_list_of_calls_has_it() {
    let manifest = over_app(
        "members: [{ id: r, message: m, subject: members, kinds: [function], declares: [interface], listedIn: { file: crates/app/src/y.rs, subject: calls } }]",
    );
    for (list, expected) in [
        ("fn f() { m! { @ a::create(); } }\n", 0),
        ("fn f() { m! { @ a::other(); } }\n", 1),
    ] {
        let dir = repository(&manifest, "pub trait T { fn create(); }\n");
        write(dir.path(), "crates/app/src/y.rs", list);
        let (code, text) = said(&dir, &["check", "crates"]);
        assert_eq!(code, expected, "{text}");
    }
}

#[test]
fn a_baseline_holds_it_once_it_is_written_again() {
    let manifest = format!(
        "baseline: baseline.json\n{}",
        over_app(&format!("members: [{NO_UNWRAP}]"))
    );
    let dir = repository(&manifest, WITHOUT);
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    write(dir.path(), APP, IN_A_BODY);
    assert_eq!(said(&dir, &["check", "crates"]).0, 1);
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
}

const USES_UNWRAP: &str = "{ members: { subject: calls, name: unwrap } }";

fn campaign(detects: &str, fires: &str, ignores: &str) -> String {
    let probe = |source: &str| format!("{{ path: {APP}, source: {source:?} }}");
    campaign_of(&format!(
        "holdout: file\n        match: {detects}\n        probes: {{ fires: [{}], ignores: [{}] }}\n",
        probe(fires),
        probe(ignores)
    ))
}

fn campaign_of(objective: &str) -> String {
    format!(
        "{OPEN}campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"crates/app/**\"]\n    perimeter: {{ glob: \"crates/*/\" }}\n\
         \x20   objectives:\n      o:\n        intent: i\n        {objective}"
    )
}

const CALLED: &str = "fn f() { x.unwrap(); }";
const NOT_CALLED: &str = "fn f() { x.y(); }";

#[test]
fn a_campaign_gains_a_holdout_and_under_a_not_loses_one() {
    let gains = repository(&campaign(USES_UNWRAP, CALLED, NOT_CALLED), WITHOUT);
    assert_eq!(said(&gains, &["objectives", "clear", "crates"]).0, 0);
    assert_eq!(said(&gains, &["check", "crates"]).0, 0);
    write(gains.path(), APP, IN_A_BODY);
    let (code, text) = said(&gains, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("unrecorded campaign growth"), "{text}");

    let not = campaign(&format!("{{ not: {USES_UNWRAP} }}"), NOT_CALLED, CALLED);
    let loses = repository(&not, WITHOUT);
    assert_eq!(said(&loses, &["objectives", "clear", "crates"]).0, 0);
    assert_eq!(said(&loses, &["check", "crates"]).0, 0);
    write(loses.path(), APP, IN_A_BODY);
    let (code, text) = said(&loses, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("stale ledger entries"), "{text}");
    assert_eq!(said(&loses, &["objectives", "clear", "crates"]).0, 0);
    assert_eq!(said(&loses, &["check", "crates"]).0, 0);
}

#[test]
fn a_scalar_that_counts_calls_rises() {
    let fires = format!("{{ path: {APP}, source: {CALLED:?} }}");
    let manifest = campaign_of(&format!(
        "measure: {{ fn: \"./m.mjs#calls\" }}\n        direction: down\n        target: 0\n        probes: {{ fires: [{fires}] }}\n"
    ));
    let dir = repository(&manifest, WITHOUT);
    write(
        dir.path(),
        "m.mjs",
        "export const calls = ({ facts }) => facts.memberSites.filter((one) => one.name === \"unwrap\").length;\n",
    );
    assert_eq!(said(&dir, &["objectives", "clear", "crates"]).0, 0);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 0, "{text}");
    write(dir.path(), APP, IN_A_BODY);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("unrecorded campaign growth"), "{text}");
}

/// 0.5.0 took the body for a source that does not fire.
#[test]
fn a_probe_of_a_campaign_that_holds_one_changes_sides() {
    let not = format!("{{ not: {USES_UNWRAP} }}");
    for (detects, fires, ignores, refused) in [
        (USES_UNWRAP, CALLED, IN_A_BODY, Some("ignores probe")),
        (USES_UNWRAP, IN_A_BODY, NOT_CALLED, None),
        (&not, IN_A_BODY, CALLED, Some("fires probe")),
        (&not, NOT_CALLED, IN_A_BODY, None),
    ] {
        let dir = repository(&campaign(detects, fires, ignores), WITHOUT);
        let (code, text) = said(&dir, &["campaigns", "status", "crates"]);
        assert_eq!(code != 0, refused.is_some(), "{detects}\n{text}");
        if let Some(list) = refused {
            assert!(text.contains(list), "{text}");
        }
    }
}

#[test]
fn an_expectation_meets_it() {
    for (text, word, expected) in [
        (IN_A_BODY, "refused", 0),
        (IN_A_BODY, "allowed", 1),
        (WITHOUT, "allowed", 0),
    ] {
        let dir = repository(&over_app(&format!("members: [{NO_UNWRAP}]")), "");
        let plant = format!(
            "plants:\n  - name: p\n    plant: [{{ write: {APP}, text: {text:?} }}]\n    {word}: [u]\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        let (code, said) = said(&dir, &["test"]);
        assert_eq!(code, expected, "{word} {text}\n{said}");
    }
}

/// A name that a macro at the top level is handed is a macro name as before, and a call too.
#[test]
fn a_name_can_be_a_macro_name_and_a_call() {
    let text = "group! { @ a::create() }\n";
    for subject in ["calls", "macroNames"] {
        let entry = format!("{{ message: m, subject: {subject}, match: create }}");
        assert_eq!(reported(&entry, text), ["create"], "{subject}");
    }
}

#[test]
fn facts_lists_it_and_says_what_is_left() {
    let dir = repository(OPEN, IN_A_BODY);
    let text = said(&dir, &["facts", APP]).1;
    for one in ["select!", "recv", "unwrap", "a bare `name(..)`"] {
        assert!(text.contains(one), "{one}\n{text}");
    }
}

#[test]
fn facts_says_that_no_call_in_a_macro_rules_is_read() {
    let text = "macro_rules! m { ($x:expr) => { $x.a().unwrap() } }\n";
    let said = said(&repository(OPEN, text), &["facts", APP]).1;
    assert!(said.contains("no call in them is"), "{said}");
    assert!(!said.contains("unwrap"), "{said}");
}
