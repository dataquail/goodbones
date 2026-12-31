//! The paths in the arguments of a macro that are no expressions, and those of `$crate` in a `macro_rules!`, are
//! imports (#372), and what that makes of a repository that passed on 0.5.0.

use crate::attribute_path_tests::{
    APP, OPEN, RESOLVE, WITHOUT, over_app, reported, repository, said,
};
use crate::tests::write;

const IN_A_CALL: &str = "m! { x => other::a }\n";
const OWN: &str = "imports: { message: m, allow: [std, \"crates/app/**\"] }";

#[test]
fn every_rule_over_imports_begins_to_report_it() {
    let reach = "graph: { reach: [{ name: r, message: m, from: \"crates/app/**\", to: \"crates/other/**\" }] }\n";
    let exports = "exports: [{ name: e, message: m, module: \"crates/other/**\", symbols: [a] }]\n";
    let deny = "imports: { unrestricted: true, deny: [{ id: d, message: m, match: \"crates/other/**\", symbols: [a] }] }";
    for (manifest, rule) in [
        (over_app(OWN), "crates-app-src/imports"),
        (over_app(deny), "d"),
        (
            "tree: { crates/other/: { layout: open, importedBy: { message: m, allow: [\"crates/other/**\"] } } }\n".to_owned(),
            "crates-other/imported-by",
        ),
        (format!("{exports}{OPEN}"), "e"),
        (format!("{reach}{OPEN}"), "r"),
    ] {
        assert_eq!(reported(&manifest, IN_A_CALL), [rule], "{manifest}");
        // The nearest code that is legal.
        assert_eq!(reported(&manifest, "m! { x => std::a }\n"), Vec::<String>::new());
        assert_eq!(reported(&manifest, "m! { x => a::other }\n"), Vec::<String>::new());
    }
    let external = over_app("imports: { message: m, allow: [std, \"crates/**\"], external: [] }");
    let of_serde = IN_A_CALL.replace("other", "serde");
    assert_eq!(reported(&external, &of_serde), ["crates-app-src/imports"]);
}

#[test]
fn what_is_code_of_another_crate_or_of_a_test_stays_legal() {
    let manifest = over_app(OWN);
    for legal in [
        "fn f() { quote! { use other::a; } }\n",
        "macro_rules! m { () => { other::a } }\n",
        "macro_rules! m { (other::a) => {} }\n",
        "#[cfg(test)]\nm! { x => other::a }\n",
        "m! { #[cfg(test)] use other::a; }\n",
        "m! { mod other {} other::a }\n",
        "m! { x => \"other::a\" }\n",
        "macro_rules! m { () => { $crate::y::a } }\n",
    ] {
        assert_eq!(reported(&manifest, legal), Vec::<String>::new(), "{legal}");
    }
    for refused in [
        "m! { use other::{a, b as c}; }\n",
        "m! { mod t { use other::a; } }\n",
        "m! { #[other::a] struct S; }\n",
    ] {
        let found = reported(&manifest, refused);
        assert_eq!(found, ["crates-app-src/imports"], "{refused}");
    }
}

/// `lib.rs` declares the module, which is an import of it, and the macro in the module names the crate's root.
#[test]
fn a_dollar_crate_may_close_a_cycle_as_a_crate_does() {
    let all = format!(
        "graph: {{ cycles: [{{ name: c, message: m, within: \"crates/app/**\" }}] }}\n{OPEN}"
    );
    let code = |manifest: &str, x: &str| said(&repository(manifest, x), &["check", "crates"]).0;
    assert_eq!(code(&all, WITHOUT), 0);
    // The same in ordinary code, which 0.5.0 reported.
    assert_eq!(code(&all, "fn f() { crate::helper!(); }\n"), 1);
    assert_eq!(
        code(&all, "macro_rules! m { () => { $crate::helper!() } }\n"),
        1
    );
    // What the docs say to do: leave the root of the crate out of the rule.
    let without_root = all.replace("within:", "withinNot: \"crates/*/src/lib.rs\", within:");
    let helper = "macro_rules! m { () => { $crate::helper!() } }\n";
    assert_eq!(code(&without_root, helper), 0);
}

#[test]
fn a_cycle_that_it_makes_larger_and_an_orphan_that_it_reaches_leave_a_stale_baseline() {
    let baseline = "baseline: baseline.json\n";
    let cycles = format!(
        "{baseline}graph: {{ cycles: [{{ name: c, message: m, within: \"crates/**\" }}] }}\n{OPEN}"
    );
    let orphans = format!(
        "{baseline}graph: {{ orphans: [{{ name: o, message: m, within: \"crates/*/src/**\", entry: \"crates/app/src/*.rs\" }}] }}\n{OPEN}"
    );
    for (manifest, before, after) in [
        (
            &cycles,
            "use crate::z;\n",
            "use crate::z;\nm! { x => crate::y::a }\n",
        ),
        (&orphans, WITHOUT, IN_A_CALL),
    ] {
        let dir = repository(manifest, before);
        let lib = "pub mod x;\npub mod y;\npub mod z;\n";
        write(dir.path(), "crates/app/src/lib.rs", lib);
        write(dir.path(), "crates/app/src/z.rs", "use crate::x;\n");
        assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
        assert_eq!(said(&dir, &["check", "crates"]).0, 0);
        write(dir.path(), APP, after);
        let (code, text) = said(&dir, &["check", "crates"]);
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("1 baseline entries no longer fire"), "{text}");
        assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
        assert_eq!(said(&dir, &["check", "crates"]).0, 0);
    }
}

/// No rule finds it: the path goes through a module that the pack does not follow.
#[test]
fn one_that_does_not_resolve_fails_the_check() {
    let manifest = over_app("imports: { message: m, allow: [std, \"crates/**\"] }");
    let checked = |x: &str, resolve: &str| {
        let dir = repository(&manifest, x);
        let shared = "#[path = \"elsewhere.rs\"]\npub mod shared;\n";
        write(dir.path(), "crates/other/src/lib.rs", shared);
        write(dir.path(), "crates/other/src/elsewhere.rs", "");
        let manifest = format!("{resolve}{manifest}");
        write(dir.path(), "architecture.yaml", &manifest);
        said(&dir, &["check", "crates"])
    };
    let through = "m! { x => other::shared::m }\n";
    let (code, text) = checked(through, RESOLVE);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("other::shared"), "{text}");
    let ignore = "ignoreUnresolved: [\"^other::shared$\"]";
    let ignored = RESOLVE.replace("unresolved: error", ignore);
    assert_eq!(checked(through, &ignored).0, 0);
    // A path of the crate that names nothing is one of its root, which resolves.
    assert_eq!(checked("m! { x => crate::gone::a }\n", RESOLVE).0, 0);
}

#[test]
fn an_unused_allowance_becomes_a_used_one() {
    let slack =
        over_app("imports: { message: m, allow: [std, \"crates/app/**\", \"crates/other/**\"] }")
            + "limits: { conformance: { slack: 0 } }\n";
    let code = |x: &str| said(&repository(&slack, x), &["check", "crates"]).0;
    assert_eq!(code(WITHOUT), 1);
    assert_eq!(code("use std::fmt;\nm! { x => other::a }\n"), 0);
}

/// It is an import of a campaign, which can so gain a holdout, and lose one under a `not`.
#[test]
fn a_campaign_counts_it_as_an_import() {
    let edges = "edges: { serde: { external: serde } }";
    let used = "{ imports: { resolves: { external: serde } } }";
    let manifest = |detects: &str, fires: &str, ignores: &str| {
        format!(
            "{OPEN}campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"crates/app/**\"]\n    perimeter: {{ glob: \"crates/*/\" }}\n\
             \x20   objectives:\n      o:\n        intent: i\n        holdout: file\n\
             \x20       match: {{ all: [{{ path: {{ file: \"x\\\\.rs$\" }} }}, {detects}] }}\n\
             \x20       probes: {{ fires: [{fires}], ignores: [{ignores}] }}\n"
        )
    };
    let with = format!("{{ path: {APP}, source: \"use serde::a;\", {edges} }}");
    let none = format!("{{ path: {APP}, source: \"\" }}");
    let uses = "m! { x => serde::a }\n";
    let gains = repository(&manifest(used, &with, &none), uses);
    let status = said(&gains, &["campaigns", "status", "crates"]).1;
    assert!(status.contains("1 left"), "{status}");
    let loses = repository(
        &manifest(&format!("{{ not: {used} }}"), &none, &with),
        WITHOUT,
    );
    assert_eq!(said(&loses, &["objectives", "clear", "crates"]).0, 0);
    assert_eq!(said(&loses, &["check", "crates"]).0, 0);
    write(loses.path(), APP, uses);
    let (code, text) = said(&loses, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("stale ledger entries"), "{text}");
}

/// A body still has more than is read, its calls among it, so what holds says so.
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
        (IN_A_CALL, "refused", 0),
        (IN_A_CALL, "allowed", 1),
        ("m! { x => std::a }\n", "allowed", 0),
        // What cannot be told is no lost import, as on 0.5.0.
        ("m! { x => super::super::super::a }\n", "allowed", 0),
    ] {
        let (code, said) = judged(text, word);
        assert_eq!(code, expected, "{word} {text}\n{said}");
        if (word, expected) == ("allowed", 0) {
            assert!(
                said.contains("a part of what is planted was not judged"),
                "{said}"
            );
        }
    }
}

/// The probe of a rule is read by the pack, so one may be written so.
#[test]
fn a_probe_may_be_such_a_body() {
    let code = |source: &str| {
        let manifest = format!(
            "exports: [{{ name: e, message: m, module: \"crates/other/**\", symbols: [a], probe: {{ source: {source:?}, symbol: a, from: {APP} }} }}]\n{OPEN}"
        );
        said(&repository(&manifest, WITHOUT), &["check", "crates"])
    };
    let (is_proved, text) = code("m! { x => other::a }");
    assert_eq!(is_proved, 0, "{text}");
    assert_eq!(code("m! { x => a::other }").0, 1);
}
