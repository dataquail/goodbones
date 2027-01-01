//! What is in a `quote!` is code for where it is expanded, also where it parses as expressions (#415), and what that
//! makes of a repository that passed on 0.5.0, which read it as code of the file.

use crate::attribute_path_tests::{
    APP, EDGES, OPEN, USES_SERDE, WITHOUT, campaign, over_app, reported, repository, said,
};
use crate::tests::write;

const QUOTED: &str = "fn f() { quote!(other::a()); }\n";
/// What 0.5.0 read there.
const CODE: &str = "fn f() { other::a(); }\n";
const OWN: &str = "imports: { message: m, allow: [std, \"crates/app/**\"] }";

#[test]
fn no_rule_over_imports_or_calls_reports_what_is_in_it() {
    let calls = "members: [{ id: u, message: m, subject: calls, match: unwrap }]";
    let outside = "fn f() { quote!(1); x.unwrap(); }\n";
    for name in [
        "quote",
        "quote::quote",
        "quote_spanned",
        "syn::parse_quote",
        "parse_quote_spanned",
        "stringify",
    ] {
        let source = |body: &str| format!("fn f() {{ {name}!({body}); }}\n");
        let deny = "imports: { unrestricted: true, deny: [{ id: d, message: m, match: \"crates/other/**\" }] }";
        let found = reported(&over_app(deny), &source("other::a()"));
        assert_eq!(found, Vec::<String>::new(), "{name}");
        let found = reported(&over_app(calls), &source("x.unwrap()"));
        assert_eq!(found, Vec::<String>::new(), "{name}");
    }
    assert_eq!(reported(&over_app(OWN), CODE), ["crates-app-src/imports"]);
    assert_eq!(reported(&over_app(calls), outside), ["u"]);
}

#[test]
fn what_a_proc_macro_emits_is_still_held_by_its_words() {
    let keywords = "members: [{ id: k, message: m, subject: keywords, match: unsafe }]";
    let attributes = "members: [{ id: w, message: m, subject: attributes, match: allow }]";
    let strings = "members: [{ id: l, message: m, subject: literals, extract: { find: { regex: \"^no$\", as: no } }, match: no, probe: { source: 'const A: &str = \"no\";', name: no } }]";
    let modules = "members: [{ id: o, message: m, subject: modules, match: b }]";
    let predicates = "members: [{ id: c, message: m, subject: cfg, match: windows }]";
    for (rule, body, id) in [
        (keywords, "unsafe { g() }", "k"),
        (attributes, "#[allow(x)] { 1 }", "w"),
        (strings, "\"no\"", "l"),
        (modules, "{ mod b {} }", "o"),
        (predicates, "#[cfg(windows)] { 1 }", "c"),
    ] {
        for end in ["", ";"] {
            let source = format!("fn f() {{ quote!({body}{end}); }}\n");
            assert_eq!(reported(&over_app(rule), &source), [id], "{source}");
        }
    }
}

/// The one finding that is new on a word: a `#[cfg(test)]` among tokens is on a `mod` alone.
#[test]
fn an_attribute_under_cfg_test_in_it_is_no_test_code() {
    let rule = "members: [{ id: w, message: m, subject: attributes, match: allow }]";
    let source = "fn f() { quote!(#[cfg(test)] #[allow(x)] { 1 }); }\n";
    assert_eq!(reported(&over_app(rule), source), ["w"]);
    let code = "fn f() { #[cfg(test)] #[allow(x)] { 1 } }\n";
    assert_eq!(reported(&over_app(rule), code), Vec::<String>::new());
}

/// A baseline that 0.5.0 wrote has the finding of the same path as code.
#[test]
fn a_finding_that_stops_leaves_a_stale_baseline() {
    let manifest = format!("baseline: baseline.json\n{}", over_app(OWN));
    let dir = repository(&manifest, CODE);
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    write(dir.path(), APP, QUOTED);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("1 baseline entries no longer fire"), "{text}");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
}

#[test]
fn a_file_that_only_such_a_path_imported_is_an_orphan() {
    let manifest = format!(
        "graph: {{ orphans: [{{ name: o, message: m, within: \"crates/*/src/**\", entry: \"crates/app/src/*.rs\" }}] }}\n{OPEN}"
    );
    let code = |x: &str| said(&repository(&manifest, x), &["check", "crates"]).0;
    assert_eq!(code(CODE), 0);
    assert_eq!(code(QUOTED), 1);
}

/// What is left of a cycle has other members, so it is another finding.
#[test]
fn a_cycle_that_gets_smaller_is_a_new_finding_beside_a_stale_one() {
    let manifest = format!(
        "baseline: baseline.json\ngraph: {{ cycles: [{{ name: c, message: m, within: \"crates/**\" }}] }}\n{OPEN}"
    );
    let dir = repository(&manifest, "use crate::z;\nfn f() { crate::y::a(); }\n");
    let lib = "pub mod x;\npub mod y;\npub mod z;\n";
    write(dir.path(), "crates/app/src/lib.rs", lib);
    write(dir.path(), "crates/app/src/z.rs", "use crate::x;\n");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    let after = "use crate::z;\nfn f() { quote!(crate::y::a()); }\n";
    write(dir.path(), APP, after);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("1 baseline entries no longer fire"), "{text}");
    assert!(text.contains("[c] m"), "{text}");
}

#[test]
fn an_allowance_that_only_it_used_is_slack() {
    let slack =
        over_app("imports: { message: m, allow: [std, \"crates/app/**\", \"crates/other/**\"] }")
            + "limits: { conformance: { slack: 0 } }\n";
    let code = |x: &str| {
        let source = format!("use std::fmt;\n{x}");
        said(&repository(&slack, &source), &["check", "crates"]).0
    };
    assert_eq!(code(CODE), 0);
    assert_eq!(code(QUOTED), 1);
}

#[test]
fn a_campaign_loses_a_holdout_and_under_a_not_gains_one() {
    let with = format!("{{ path: {APP}, source: \"use serde::a;\", {EDGES} }}");
    let none = format!("{{ path: {APP}, source: \"\" }}");
    let (code_of, quoted) = (
        "fn f() { serde::a(); }\n",
        "fn f() { quote!(serde::a()); }\n",
    );
    let loses = repository(&campaign(USES_SERDE, &with, &none), code_of);
    write(
        loses.path(),
        "crates/app/src/z.rs",
        "fn f() { serde::a(); }\n",
    );
    assert_eq!(said(&loses, &["objectives", "clear", "crates"]).0, 0);
    write(loses.path(), APP, quoted);
    let (code, text) = said(&loses, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("stale ledger entries"), "{text}");
    assert_eq!(said(&loses, &["objectives", "clear", "crates"]).0, 0);
    assert_eq!(said(&loses, &["check", "crates"]).0, 0);

    let not = campaign(&format!("{{ not: {USES_SERDE} }}"), &none, &with);
    let left = |x: &str| said(&repository(&not, x), &["campaigns", "status", "crates"]).1;
    assert!(!left(code_of).contains("1 left"), "{}", left(code_of));
    assert!(left(quoted).contains("1 left"), "{}", left(quoted));
}

/// 0.5.0 took such a source for one that fires.
#[test]
fn a_probe_of_a_campaign_that_holds_one_changes_sides() {
    let probe = |source: &str| format!("{{ path: {APP}, source: {source:?}, {EDGES} }}");
    let quoted = probe("fn f() { quote!(serde::a()); }");
    let (with, without) = (probe("use serde::a;"), probe("use std::fmt;"));
    let not = format!("{{ not: {USES_SERDE} }}");
    for (detects, fires, ignores, refused) in [
        (USES_SERDE, &quoted, &without, Some("fires probe")),
        (USES_SERDE, &with, &quoted, None),
        (&not, &without, &quoted, Some("ignores probe")),
        (&not, &quoted, &with, None),
    ] {
        let dir = repository(&campaign(detects, fires, ignores), WITHOUT);
        let (code, text) = said(&dir, &["campaigns", "status", "crates"]);
        assert_eq!(code != 0, refused.is_some(), "{detects}\n{text}");
        if let Some(list) = refused {
            assert!(text.contains(list), "{text}");
        }
    }
}

/// The probe of a rule is read by the pack too.
#[test]
fn a_probe_of_a_rule_that_holds_one_proves_nothing() {
    let code = |source: &str| {
        let manifest = format!(
            "exports: [{{ name: e, message: m, module: \"crates/other/**\", symbols: [a], probe: {{ source: {source:?}, symbol: a, from: {APP} }} }}]\n{OPEN}"
        );
        said(&repository(&manifest, WITHOUT), &["check", "crates"]).0
    };
    assert_eq!(code(CODE), 0);
    assert_eq!(code(QUOTED), 1);
}

#[test]
fn an_expectation_meets_it() {
    let judged = |text: &str, word: &str| {
        let dir = repository(&over_app(OWN), "");
        let plant = format!(
            "plants:\n  - name: p\n    plant: [{{ write: {APP}, text: {text:?} }}]\n    {word}: [crates-app-src/imports]\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        said(&dir, &["test"])
    };
    for (text, word, expected) in [
        (CODE, "refused", 0),
        (QUOTED, "refused", 1),
        (QUOTED, "allowed", 0),
    ] {
        let (code, said) = judged(text, word);
        assert_eq!(code, expected, "{word} {text}\n{said}");
        if word == "allowed" {
            let note = "a part of what is planted was not judged";
            assert!(said.contains(note), "{said}");
        }
    }
}
