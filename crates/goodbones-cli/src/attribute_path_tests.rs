//! The path of an attribute on a `use`, an `extern crate` or a `macro_rules!` is an import (#377), and what
//! that makes of a repository that passed on 0.5.0. Each case is held beside the same code without the
//! attribute, which is what 0.5.0 read. So is one that begins with a name that its own item binds, or that a
//! generic parameter has (#411).

use goodbones_core::kernel::ordering::Collation;
use serde_json::Value;

use crate::browse_tests::run_in;
use crate::tests::write;

pub(crate) const RESOLVE: &str =
    "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: error }\n";
pub(crate) const OPEN: &str = "tree: { crates/: { layout: open } }\n";
pub(crate) const WITHOUT: &str = "use std::fmt;\n";
const WITH: &str = "#[other::a]\nuse std::fmt;\n";
pub(crate) const APP: &str = "crates/app/src/x.rs";

/// Two crates, `app` over `other`, with `x` as the text of the module that has the attribute.
pub(crate) fn repository(manifest: &str, x: &str) -> tempfile::TempDir {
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

pub(crate) fn said(dir: &tempfile::TempDir, argv: &[&str]) -> (u8, String) {
    let said = run_in(dir.path(), argv, &Collation::root(), None);
    (said.code, said.stdout + &said.stderr)
}

/// The rules that report the file with the attribute.
pub(crate) fn reported(manifest: &str, x: &str) -> Vec<String> {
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

pub(crate) fn over_app(body: &str) -> String {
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

/// A cycle has its members as its fingerprint, so one that grows is stale and new.
#[test]
fn a_cycle_that_it_makes_larger_is_a_new_one() {
    let manifest = format!(
        "baseline: baseline.json\ngraph: {{ cycles: [{{ name: c, message: m, within: \"crates/**\" }}] }}\n{OPEN}"
    );
    let dir = repository(&manifest, "use crate::z;\n");
    write(
        dir.path(),
        "crates/app/src/lib.rs",
        "pub mod x;\npub mod y;\npub mod z;\n",
    );
    write(dir.path(), "crates/app/src/z.rs", "use crate::x;\n");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
    let through_y = "#[crate::y::a]\nuse std::fmt;\nuse crate::z;\n";
    write(dir.path(), APP, through_y);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("1 violations"), "{text}");
    assert!(text.contains("1 baseline entries no longer fire"), "{text}");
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
        write(
            dir.path(),
            "architecture.yaml",
            &format!("{resolve}{manifest}"),
        );
        said(&dir, &["check", "crates"])
    };
    let with = WITH.replace("other::a", "other::shared::m");
    assert_eq!(checked(WITHOUT, RESOLVE).0, 0);
    let (code, text) = checked(&with, RESOLVE);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("other::shared"), "{text}");
    assert!(text.contains("5 files, 0 violations"), "{text}");
    let ignored = RESOLVE.replace(
        "unresolved: error",
        "ignoreUnresolved: [\"^other::shared$\"]",
    );
    let (code, text) = checked(&with, &ignored);
    assert_eq!(code, 0, "{text}");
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

/// Under a `not` the import takes the holdout away, and the ledger still has it.
#[test]
fn a_campaign_may_lose_a_holdout_by_it() {
    let manifest = campaign(
        &format!("{{ not: {USES_SERDE} }}"),
        &format!("{{ path: {APP}, source: \"\" }}"),
        &format!("{{ path: {APP}, source: \"use serde::a;\", {EDGES} }}"),
    );
    let dir = repository(&manifest, WITHOUT);
    let (code, text) = said(&dir, &["objectives", "clear", "crates"]);
    assert_eq!(code, 0, "{text}");
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 0, "{text}");
    write(dir.path(), APP, &WITH.replace("other", "serde"));
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("stale ledger entries"), "{text}");
    assert_eq!(said(&dir, &["objectives", "clear", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
}

pub(crate) const EDGES: &str = "edges: { serde: { external: serde } }";
pub(crate) const USES_SERDE: &str = "{ imports: { resolves: { external: serde } } }";

/// A campaign over `x.rs` whose objective asks `detects` of it.
pub(crate) fn campaign(detects: &str, fires: &str, ignores: &str) -> String {
    format!(
        "{OPEN}campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"crates/app/**\"]\n    perimeter: {{ glob: \"crates/*/\" }}\n\
         \x20   objectives:\n      o:\n        intent: i\n        holdout: file\n\
         \x20       match: {{ all: [{{ path: {{ file: \"x\\\\.rs$\" }} }}, {detects}] }}\n\
         \x20       probes: {{ fires: [{fires}], ignores: [{ignores}] }}\n"
    )
}

/// `source` was no import of `serde` on 0.5.0. A manifest that says so of a probe is refused, and one
/// that has the probe on the other side loads.
pub(crate) fn a_probe_changes_sides(source: &str) {
    let probe = |source: &str| format!("{{ path: {APP}, source: {source:?}, {EDGES} }}");
    let (one, with, without) = (
        probe(source),
        probe("use serde::a;"),
        probe("use std::fmt;"),
    );
    let not = format!("{{ not: {USES_SERDE} }}");
    for (detects, fires, ignores, refused) in [
        (USES_SERDE, &with, &one, Some("ignores probe")),
        (USES_SERDE, &one, &without, None),
        (&not, &one, &with, Some("fires probe")),
        (&not, &without, &one, None),
    ] {
        let dir = repository(&campaign(detects, fires, ignores), WITHOUT);
        let (code, text) = said(&dir, &["campaigns", "status", "crates"]);
        assert_eq!(code != 0, refused.is_some(), "{detects} {source}\n{text}");
        if let Some(list) = refused {
            assert!(text.contains("do not report their own probe"), "{text}");
            assert!(text.contains(list), "{text}");
        }
    }
}

/// A campaign's probe is read by the pack at each load.
#[test]
fn a_probe_of_a_campaign_that_holds_one_changes_sides() {
    a_probe_changes_sides("#[serde::a] use std::fmt;");
}

/// A plant that brings a file and the attribute that imports it.
#[test]
fn a_refused_orphan_may_be_one_no_longer() {
    let manifest = format!(
        "graph: {{ orphans: [{{ name: o, message: m, within: \"crates/*/src/**\", entry: \"crates/app/src/*.rs\" }}] }}\n{OPEN}"
    );
    for (text, expected) in [(WITHOUT, 0), (WITH, 1)] {
        let dir = repository(&manifest, "");
        std::fs::remove_file(dir.path().join("crates/other/src/lib.rs")).unwrap();
        let plant = format!(
            "plants:\n  - name: p\n    plant: [{{ write: crates/other/src/lib.rs, text: \"\" }}, {{ write: {APP}, text: {text:?} }}]\n    refused: [o]\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        let (code, said) = said(&dir, &["test"]);
        assert_eq!(code, expected, "{text}\n{said}");
    }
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

/// `other` is the crate for each of them, which 0.5.0 took for the item or the parameter.
const HIDDEN: [&str; 5] = [
    "#[other::a]\nmod other {}\n",
    "#[other::a]\nuse std as other;\n",
    "#[other::a]\nfn f<other>(_: other) {}\n",
    "fn f<other>() {\n    #[other::a]\n    use std::fmt;\n}\n",
    "#[derive(other::a)]\nstruct S<other>(other);\n",
];

/// The nearest code that is no import of the crate.
const NOT_HIDDEN: [&str; 4] = [
    "use std as other;\n#[other::a]\nstruct S;\n",
    "#[other::a]\nmod other {}\nuse std as other;\n",
    "fn f<other>() { other::a(); }\n",
    "#[a]\nmod other {}\n",
];

#[test]
fn a_name_of_the_item_or_a_parameter_hides_no_crate() {
    let allow = over_app("imports: { message: m, allow: [std, \"crates/app/**\"] }");
    let deny = over_app(
        "imports: { unrestricted: true, deny: [{ id: d, message: m, match: \"crates/other/**\", symbols: [a] }] }",
    );
    for text in HIDDEN {
        assert_eq!(reported(&allow, text), ["crates-app-src/imports"], "{text}");
        assert_eq!(reported(&deny, text), ["d"], "{text}");
    }
    for text in NOT_HIDDEN {
        assert_eq!(reported(&allow, text), Vec::<String>::new(), "{text}");
        assert_eq!(reported(&deny, text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn an_expectation_meets_a_hidden_one() {
    let manifest = over_app("imports: { message: m, allow: [std, \"crates/app/**\"] }");
    let refused = HIDDEN.iter().map(|text| (text, "refused"));
    let allowed = NOT_HIDDEN.iter().map(|text| (text, "allowed"));
    for (text, word) in refused.chain(allowed) {
        let other = if word == "refused" {
            "allowed"
        } else {
            "refused"
        };
        for (word, expected) in [(word, 0), (other, 1)] {
            let dir = repository(&manifest, "");
            let plant = format!(
                "plants:\n  - name: p\n    plant: [{{ write: {APP}, text: {text:?} }}]\n    {word}: [crates-app-src/imports]\n"
            );
            write(dir.path(), "architecture.test.yaml", &plant);
            let (code, said) = said(&dir, &["test"]);
            assert_eq!(code, expected, "{word} {text}\n{said}");
        }
    }
}

#[test]
fn a_probe_of_a_campaign_that_holds_a_hidden_one_changes_sides() {
    a_probe_changes_sides("#[serde::a] mod serde {}");
    a_probe_changes_sides("#[serde::a] fn f<serde>() {}");
}

/// 0.5.0 took the attribute for a name of the module of this crate, so the entry is written as it wrote it.
#[test]
fn a_finding_on_the_module_of_the_name_leaves_a_stale_baseline() {
    let rule = "imports: { unrestricted: true, deny: [{ id: d, message: m, match: [\"crates/app/src/x/other.rs\", \"crates/other/**\"], symbols: [a] }] }";
    let manifest = format!("baseline: baseline.json\n{}", over_app(rule));
    let dir = repository(&manifest, "#[other::a]\nmod other;\n");
    write(dir.path(), "crates/app/src/x/other.rs", "");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    let path = dir.path().join("baseline.json");
    let now = std::fs::read_to_string(&path).unwrap();
    let before = now.replace("crates/other/src/lib.rs#a", "crates/app/src/x/other.rs#a");
    assert_ne!(before, now);
    write(dir.path(), "baseline.json", &before);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("1 violations"), "{text}");
    assert!(text.contains("1 baseline entries no longer fire"), "{text}");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
}

/// What a crate root declares is the root's on the disk, and not that of the short `source` of a probe.
#[test]
fn a_probe_at_a_crate_root_is_read_with_the_names_of_the_root() {
    let probe =
        |source: &str| format!("{{ path: crates/app/src/lib.rs, source: {source:?}, {EDGES} }}");
    let manifest = campaign(
        USES_SERDE,
        &probe("fn f() { legacy::x(); }"),
        &probe("fn f() { std::x(); }"),
    )
    .replace("x\\\\.rs$", "\\\\.rs$");
    let dir = repository(&manifest, WITHOUT);
    let root = "pub mod x;\npub mod y;\nextern crate serde as legacy;\n";
    write(dir.path(), "crates/app/src/lib.rs", root);
    let (code, text) = said(&dir, &["campaigns", "status", "crates"]);
    assert_eq!(code, 0, "{text}");
}

/// A `deny` that finds it beside another item of the name goes on finding it.
#[test]
fn an_import_beside_a_cfg_variant_of_the_name_is_kept() {
    let deny = over_app(
        "imports: { unrestricted: true, deny: [{ id: d, message: m, match: \"crates/other/**\", symbols: [a] }] }",
    );
    for text in [
        "#[cfg(all())]\n#[other::a]\nextern crate other;\n#[cfg(any())]\nmod other {}\n",
        "#[cfg(all())]\n#[other::a]\npub use other;\n#[cfg(any())]\nuse std as other;\n",
        "#[cfg(all())]\n#[other::a]\nextern crate other;\n#[cfg(any())]\nextern crate std as other;\n",
    ] {
        assert_eq!(reported(&deny, text), ["d"], "{text}");
    }
}
