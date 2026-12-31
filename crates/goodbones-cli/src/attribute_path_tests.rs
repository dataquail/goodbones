//! The path of an attribute on a `use`, an `extern crate` or a `macro_rules!` is an import (#377), and what
//! that makes of a repository that passed on 0.5.0. Each case is held beside the same code without the
//! attribute, which is what 0.5.0 read.

use goodbones_core::kernel::ordering::Collation;
use serde_json::Value;

use crate::browse_tests::run_in;
use crate::tests::write;

const RESOLVE: &str = "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: error }\n";
const OPEN: &str = "tree: { crates/: { layout: open } }\n";
const WITHOUT: &str = "use std::fmt;\n";
const WITH: &str = "#[other::a]\nuse std::fmt;\n";
const APP: &str = "crates/app/src/x.rs";

/// Two crates, `app` over `other`, with `x` as the text of the module that has the attribute.
fn repository(manifest: &str, x: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let package = |name: &str, more: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{more}")
    };
    let takes = "[dependencies]\nother = { path = \"../other\" }\nserde = \"1\"\n";
    for (file, text) in [
        ("architecture.yaml", format!("{RESOLVE}{manifest}")),
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        ("crates/app/Cargo.toml", package("app", takes)),
        (
            "crates/app/src/lib.rs",
            "pub mod x;\npub mod y;\n".to_owned(),
        ),
        ("crates/app/src/y.rs", "use crate::x;\n".to_owned()),
        ("crates/other/Cargo.toml", package("other", "")),
        ("crates/other/src/lib.rs", "pub fn a() {}\n".to_owned()),
        (APP, x.to_owned()),
    ] {
        write(dir.path(), file, &text);
    }
    dir
}

fn said(dir: &tempfile::TempDir, argv: &[&str]) -> (u8, String) {
    let said = run_in(dir.path(), argv, &Collation::root(), None);
    (said.code, said.stdout + &said.stderr)
}

/// The rules that report the file with the attribute.
fn reported(manifest: &str, x: &str) -> Vec<String> {
    let dir = repository(manifest, x);
    let argv = ["check", "crates", "--json"];
    let out = run_in(dir.path(), &argv, &Collation::root(), None);
    let read: Value = serde_json::from_str(&out.stdout).expect(&out.stderr);
    let violations = read["violations"].as_array().unwrap().iter();
    violations
        .filter(|one| one["file"] == APP)
        .map(|one| one["ruleName"].as_str().unwrap().to_owned())
        .collect()
}

fn over_app(body: &str) -> String {
    format!("tree: {{ crates/app/src/: {{ layout: open, {body} }} }}\n")
}

#[test]
fn every_rule_over_imports_begins_to_report_it() {
    let own = "allow: [std, \"crates/app/**\"]";
    let reach = "graph: { reach: [{ name: r, message: m, from: \"crates/app/**\", to: \"crates/other/**\" }] }\n";
    let exports = "exports: [{ name: e, message: m, module: \"crates/other/**\", symbols: [a] }]\n";
    let deny = |more: &str| {
        over_app(&format!(
            "imports: {{ unrestricted: true, deny: [{{ id: d, message: m, match: \"crates/other/**\"{more} }}] }}"
        ))
    };
    for (manifest, rule) in [
        (
            over_app(&format!("imports: {{ message: m, {own} }}")),
            "crates-app-src/imports",
        ),
        (deny(""), "d"),
        (deny(", symbols: [a]"), "d"),
        (
            "tree: { crates/other/: { layout: open, importedBy: { message: m, allow: [\"crates/other/**\"] } } }\n".to_owned(),
            "crates-other/imported-by",
        ),
        (format!("{exports}{OPEN}"), "e"),
        (format!("{reach}{OPEN}"), "r"),
    ] {
        assert_eq!(reported(&manifest, WITHOUT), Vec::<String>::new());
        assert_eq!(reported(&manifest, WITH), [rule], "{manifest}");
    }
    // A package, by the name of an `external`.
    let external = over_app(&format!("imports: {{ message: m, {own}, external: [] }}"));
    let of_serde = WITH.replace("other", "serde");
    assert_eq!(reported(&external, &of_serde), ["crates-app-src/imports"]);
    let cycles = format!(
        "graph: {{ cycles: [{{ name: c, message: m, within: [{APP}, crates/app/src/y.rs] }}] }}\n{OPEN}"
    );
    assert_eq!(reported(&cycles, WITHOUT), Vec::<String>::new());
    let back = WITH.replace("other::a", "crate::y::a");
    assert_eq!(reported(&cycles, &back), ["c"]);
}

#[test]
fn what_an_allowlist_may_hold_already_stays_legal() {
    let manifest = over_app("imports: { message: m, allow: [std, \"crates/app/**\"] }");
    for legal in [
        "#[allow(unused_imports)]\nuse std::fmt;\n",
        "#[rustfmt::skip]\nuse std::fmt;\n",
        "#[instrument]\nuse std::fmt;\n",
        "#[cfg_attr(test, other::a)]\nuse std::fmt;\n",
        "#[cfg(test)]\n#[other::a]\nuse std::fmt;\n",
        "#[macro_export]\nmacro_rules! m { () => {} }\n",
        "#[macro_use]\nextern crate std;\n",
        "#[kani::proof]\nuse std::fmt;\n",
    ] {
        assert_eq!(reported(&manifest, legal), Vec::<String>::new(), "{legal}");
    }
    for refused in [
        "#[other::a]\nextern crate std;\n",
        "#[other::a]\nmacro_rules! m { () => {} }\n",
        "#[cfg_attr(unix, other::a)]\nuse std::fmt;\n",
    ] {
        assert_eq!(
            reported(&manifest, refused),
            ["crates-app-src/imports"],
            "{refused}"
        );
    }
}

/// One finding for an attribute that names what its own `use` takes.
#[test]
fn an_import_written_twice_is_one_finding() {
    let manifest = over_app("imports: { message: m, allow: [std, \"crates/app/**\"] }");
    let text = "#[other::a]\nuse other::a;\n";
    assert_eq!(reported(&manifest, text), ["crates-app-src/imports"]);
}

#[test]
fn an_orphan_that_it_reaches_leaves_a_stale_baseline() {
    let manifest = format!(
        "baseline: baseline.json\ngraph: {{ orphans: [{{ name: o, message: m, within: \"crates/*/src/**\", entry: \"crates/app/src/*.rs\" }}] }}\n{OPEN}"
    );
    let dir = repository(&manifest, WITHOUT);
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
    write(dir.path(), APP, WITH);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("1 baseline entries no longer fire"), "{text}");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
}

/// The slack goes, and an allowance that several nodes share is then concentrated.
#[test]
fn an_unused_allowance_becomes_a_used_one() {
    let slack =
        over_app("imports: { message: m, allow: [std, \"crates/app/**\", \"crates/other/**\"] }")
            + "limits: { conformance: { slack: 0 } }\n";
    let code = |manifest: &str, x: &str| {
        let (code, text) = said(&repository(manifest, x), &["check", "crates"]);
        (code, text)
    };
    assert_eq!(code(&slack, WITHOUT).0, 1);
    assert_eq!(code(&slack, WITH).0, 0);
    let shared = "defs: { d: { message: m, allow: [std, \"crates/app/**\", \"crates/other/**\"] } }\n\
         tree: { crates/app/src/: { layout: open, children: { \"lib.rs\": { imports: { use: d } }, \"x.rs\": { imports: { use: d } }, \"y.rs\": { imports: { use: d } } } } }\n\
         limits: { conformance: { concentration: 1 } }\n";
    let before = code(shared, WITHOUT);
    assert_eq!(before.0, 0, "{}", before.1);
    let after = code(shared, WITH);
    assert_eq!(after.0, 1, "{}", after.1);
    assert!(after.1.contains("concentration: 2"), "{}", after.1);
}

#[test]
fn a_campaign_counts_it_as_an_import() {
    let probe = "{ path: crates/app/src/q.rs, source: \"use serde::a;\", edges: { serde: { external: serde } } }";
    let manifest = format!(
        "{OPEN}campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"crates/app/**\"]\n    perimeter: {{ glob: \"crates/*/\" }}\n\
         \x20   objectives: {{ o: {{ intent: i, holdout: file, match: {{ imports: {{ resolves: {{ external: serde }} }} }}, probes: {{ fires: [{probe}] }} }} }}\n"
    );
    let status = |x: &str| {
        said(
            &repository(&manifest, x),
            &["campaigns", "status", "crates"],
        )
        .1
    };
    let with = status(&WITH.replace("other", "serde"));
    assert!(with.contains("1 left"), "{with}");
    let without = status(WITHOUT);
    assert!(!without.contains("1 left"), "{without}");
}

/// An `allowed` that held may fail, on the new edge or on a path that names no crate.
#[test]
fn an_expectation_meets_it() {
    let manifest = over_app("imports: { message: m, allow: [std, \"crates/app/**\"] }");
    let judged = |text: &str, word: &str| {
        let dir = repository(&manifest, "");
        let plant = format!(
            "plants:\n  - name: p\n    plant: [{{ write: {APP}, text: {text:?} }}]\n    {word}: [crates-app-src/imports]\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        said(&dir, &["test"])
    };
    for (text, word, expected) in [
        (WITH, "refused", 0),
        (WITH, "allowed", 1),
        ("#[rustfmt::skip]\nuse std::fmt;\n", "allowed", 0),
        ("#[kani::proof]\nuse std::fmt;\n", "allowed", 1),
    ] {
        let (code, said) = judged(text, word);
        assert_eq!(code, expected, "{word} {text}\n{said}");
    }
}

/// The probe of a rule is read by the pack, so one may be written so.
#[test]
fn a_probe_may_be_such_an_attribute() {
    let manifest = |source: &str| {
        format!(
            "exports: [{{ name: e, message: m, module: \"crates/other/**\", symbols: [a], probe: {{ source: {source:?}, symbol: a, from: {APP} }} }}]\n{OPEN}"
        )
    };
    let (code, text) = said(
        &repository(&manifest("#[other::a] use std::fmt;"), WITHOUT),
        &["check", "crates"],
    );
    assert_eq!(code, 0, "{text}");
    let (code, _) = said(
        &repository(&manifest("#[allow(unused)] use std::fmt;"), WITHOUT),
        &["check", "crates"],
    );
    assert_eq!(code, 1);
}
