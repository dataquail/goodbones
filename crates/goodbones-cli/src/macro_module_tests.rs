//! A `mod x;` in the arguments of a macro that is called among the items is an import of its file (#418), and what
//! that makes of a repository that passed on 0.5.0.

use crate::attribute_path_tests::{OPEN, RESOLVE, over_app, repository, said};
use crate::tests::write;

const LIB: &str = "crates/app/src/lib.rs";
const INNER: &str = "crates/app/src/inner.rs";
const IN_A_MACRO: &str = "pub mod x;\ncfg_if! { if #[cfg(unix)] { mod inner; } }\n";
const WITHOUT: &str = "pub mod x;\n";

/// `app` with this root and this `inner.rs`, whose `y.rs` nothing declares.
fn over(manifest: &str, lib: &str, inner: &str) -> tempfile::TempDir {
    let dir = repository(manifest, "");
    write(dir.path(), LIB, lib);
    write(dir.path(), INNER, inner);
    write(dir.path(), "crates/app/src/y.rs", "");
    dir
}

#[track_caller]
fn checks(dir: &tempfile::TempDir, code: u8, text: &str) {
    let (found, said) = said(dir, &["check", "crates"]);
    assert_eq!(found, code, "{said}");
    assert!(said.contains(text), "{said}");
}

fn tree(body: &str) -> String {
    format!("tree: {{ crates/app/src/: {{ layout: open, children: {{ {body} }} }} }}\n")
}

#[test]
fn every_rule_over_imports_begins_to_report_it() {
    let cycles = format!(
        "graph: {{ cycles: [{{ name: r, message: m, within: \"crates/app/**\" }}] }}\n{OPEN}"
    );
    let reach = format!(
        "graph: {{ reach: [{{ name: r, message: m, from: {LIB}, to: {INNER} }}] }}\n{OPEN}"
    );
    let imports = tree("lib.rs: { imports: { message: m, allow: [crates/app/src/x.rs] } }");
    let imported_by =
        tree("inner.rs: { importedBy: { message: m, allow: [crates/app/src/x.rs] } }");
    for (manifest, rule) in [
        (cycles, "r"),
        (reach, "r"),
        (imports, "crates-app-src/lib.rs/imports"),
        (imported_by, "crates-app-src/inner.rs/imported-by"),
    ] {
        let back = "use super::x;\nuse crate::S;\n";
        checks(&over(&manifest, WITHOUT, back), 0, "");
        checks(&over(&manifest, IN_A_MACRO, back), 1, rule);
        // As the same module in ordinary code, which 0.5.0 reported.
        checks(&over(&manifest, "pub mod x;\nmod inner;\n", back), 1, rule);
    }
}

/// Before, such a path was one of the crate's root.
#[test]
fn a_path_through_the_module_is_one_of_its_file() {
    let manifest = tree(&format!(
        "x.rs: {{ imports: {{ message: m, unrestricted: true, deny: [{{ id: d, message: m, match: {INNER} }}] }} }}"
    ));
    let with = |lib: &str, x: &str| {
        let dir = over(&manifest, lib, "pub struct S;\n");
        write(dir.path(), "crates/app/src/x.rs", x);
        dir
    };
    checks(&with(WITHOUT, "use crate::inner::S;\n"), 0, "");
    checks(&with(IN_A_MACRO, "use crate::inner::S;\n"), 1, "d");
    checks(&with(IN_A_MACRO, "use super::inner::S;\n"), 1, "d");
    // The nearest legal code.
    checks(&with(IN_A_MACRO, "use crate::other::S;\n"), 0, "");
}

#[test]
fn one_by_a_path_does_not_resolve_and_one_without_a_file_says_nothing() {
    let open = over_app("imports: { message: m, allow: [\"crates/**\"] }");
    let by_a_path = "pub mod x;\nm! { #[path = \"inner.rs\"] mod z; }\n";
    checks(&over(&open, by_a_path, ""), 1, "crate::z");
    checks(
        &over(
            &open,
            &by_a_path.replace("m! {", "").replace("; }", ";"),
            "",
        ),
        1,
        "crate::z",
    );
    let dir = over(&open, by_a_path, "");
    let ignored = RESOLVE.replace("unresolved: error", "ignoreUnresolved: [\"^crate::z$\"]");
    write(dir.path(), "architecture.yaml", &format!("{ignored}{open}"));
    checks(&dir, 0, "");
    checks(&over(&open, "pub mod x;\nm! { mod gone; }\n", ""), 0, "");
}

/// ADR 6, of a file that no tree reached before. It need not be under the roots.
#[test]
fn a_file_that_it_reaches_and_that_does_not_parse_fails_the_check() {
    let check = |lib: &str| {
        let dir = over(OPEN, lib, "fn (");
        said(&dir, &["check", "crates/other"])
    };
    assert_eq!(check(WITHOUT).0, 0);
    let (code, text) = check(IN_A_MACRO);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains(INNER), "{text}");
    assert_eq!(check("pub mod x;\nmod inner;\n").0, 1);
}

/// In the arm without the module the name is the crate's.
#[test]
fn a_finding_over_a_crate_of_the_same_name_stays() {
    let manifest =
        tree("lib.rs: { imports: { message: m, allow: [\"crates/app/**\"], external: [] } }");
    let dir = |lib: &str| {
        let dir = over(&manifest, lib, "");
        write(dir.path(), "crates/app/src/serde.rs", "");
        dir
    };
    for uses in ["use serde::x;\n", "fn f() { serde::x(); }\n"] {
        checks(
            &dir(&format!("{IN_A_MACRO}{uses}")),
            1,
            "crates-app-src/lib.rs/imports",
        );
        checks(
            &dir(&format!("{WITHOUT}m! {{ mod serde; }}\n{uses}")),
            1,
            "crates-app-src/lib.rs/imports",
        );
    }
    checks(
        &dir(&format!(
            "{WITHOUT}m! {{ mod serde; }}\nuse self::serde::x;\n"
        )),
        0,
        "",
    );
}

#[test]
fn an_orphan_that_it_reaches_leaves_a_stale_baseline() {
    let manifest = format!(
        "baseline: baseline.json\ngraph: {{ orphans: [{{ name: o, message: m, within: \"crates/app/src/**\", buildTargets: true }}] }}\n{OPEN}"
    );
    let dir = over(&manifest, WITHOUT, "");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    checks(&dir, 0, "");
    write(dir.path(), LIB, IN_A_MACRO);
    checks(&dir, 1, "1 baseline entries no longer fire");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    checks(&dir, 0, "");
}

#[test]
fn an_expectation_over_it_changes() {
    let manifest = format!(
        "graph: {{ orphans: [{{ name: o, message: m, within: \"crates/app/src/**\", buildTargets: true }}] }}\n{}",
        tree("lib.rs: { imports: { message: m, allow: [crates/app/src/x.rs] } }")
    );
    let test = |lib: &str, verdict: &str| {
        let dir = over(&manifest, WITHOUT, "");
        let lib = lib.replace("inner", "planted");
        let plant = format!(
            "roots: [crates]\nplants:\n  - name: p\n    plant:\n      - {{ write: {LIB}, text: {lib:?} }}\n      - {{ write: crates/app/src/planted.rs, text: \"\" }}\n    {verdict}\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        said(&dir, &["test"])
    };
    for (lib, verdict, code) in [
        ("pub mod x;\nfn f() {}\n", "refused: [o]", 0),
        (IN_A_MACRO, "refused: [o]", 1),
        (
            "pub mod x;\nfn f() {}\n",
            "allowed: [crates-app-src/lib.rs/imports]",
            0,
        ),
        (IN_A_MACRO, "allowed: [crates-app-src/lib.rs/imports]", 1),
        // What has no file is no lost import.
        (
            "pub mod x;\nm! { mod gone; }\n",
            "allowed: [crates-app-src/lib.rs/imports]",
            0,
        ),
    ] {
        let (found, text) = test(lib, verdict);
        assert_eq!(found, code, "{lib} {verdict}\n{text}");
    }
}

/// Which arm holds is not known, and off Windows the path is of `other`.
#[test]
fn a_finding_through_a_glob_of_the_other_arm_stays() {
    let manifest = tree(
        "lib.rs: { imports: { message: m, unrestricted: true, deny: [{ id: no-sys, message: m, match: crates/other/src/sys.rs }] } }",
    );
    let dir = |lib: &str| {
        let dir = over(&manifest, lib, "");
        write(dir.path(), "crates/app/src/sys.rs", "pub fn go() {}\n");
        write(dir.path(), "crates/other/src/lib.rs", "pub mod sys;\n");
        write(dir.path(), "crates/other/src/sys.rs", "pub fn go() {}\n");
        dir
    };
    let arm = "cfg_if! { if #[cfg(windows)] { mod sys; } else {} }\n";
    let glob = "#[cfg(not(windows))]\nuse other::*;\n";
    checks(
        &dir(&format!("{WITHOUT}{glob}fn f() {{ sys::go(); }}\n")),
        1,
        "no-sys",
    );
    checks(
        &dir(&format!("{WITHOUT}{arm}{glob}fn f() {{ sys::go(); }}\n")),
        1,
        "no-sys",
    );
    checks(
        &dir(&format!(
            "{WITHOUT}{arm}{glob}fn f() {{ self::sys::go(); }}\n"
        )),
        0,
        "",
    );
}

/// One glob that leads to both modules is read as both.
#[test]
fn a_finding_through_a_glob_of_both_stays() {
    let manifest = tree(
        "lib.rs: { imports: { message: m, unrestricted: true, deny: [{ id: no-sys, message: m, match: crates/other/src/sys.rs, symbols: [go] }] } }",
    );
    let arm =
        "cfg_if! { if #[cfg(windows)] { mod sys; } else {} }\nuse k::*;\nfn f() { sys::go(); }\n";
    for k in [
        "pub use super::*; #[cfg(not(windows))] pub use other::*;",
        "#[cfg(windows)] pub use super::sys; #[cfg(not(windows))] pub use other::sys;",
    ] {
        let dir = over(&manifest, &format!("{WITHOUT}{arm}mod k {{ {k} }}\n"), "");
        write(dir.path(), "crates/app/src/sys.rs", "pub fn go() {}\n");
        write(dir.path(), "crates/other/src/lib.rs", "pub mod sys;\n");
        write(dir.path(), "crates/other/src/sys.rs", "pub fn go() {}\n");
        checks(&dir, 1, "no-sys");
    }
}

/// An import that is lost holds no `allowed`, and one into the braces of a macro is lost.
#[test]
fn an_allowed_does_not_hold_over_a_path_into_what_a_macro_writes() {
    let manifest = tree(
        "lib.rs: { imports: { message: m, unrestricted: true, deny: [{ id: no-k, message: m, match: crates/app/src/k.rs, symbols: [c] }] } }",
    );
    let test = |lib: &str, verdict: &str| {
        let dir = over(&manifest, WITHOUT, "");
        write(dir.path(), "crates/app/src/k.rs", "pub fn c() {}\n");
        write(dir.path(), "crates/app/src/y/x.rs", "pub struct S;\n");
        let plant = format!(
            "roots: [crates]\nplants:\n  - name: p\n    plant:\n      - {{ write: {LIB}, text: {lib:?} }}\n    {verdict}: [no-k]\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        said(&dir, &["test"])
    };
    let module = "mod y { pub mod x; pub use crate::k as z; }";
    // A glob over the braces loses nothing by itself.
    let glob = "pub mod k;\nm! { mod y { pub mod x; } }\nuse y::*;\nfn f() { x::h(); }\n";
    let (found, text) = test(glob, "allowed");
    assert_eq!(found, 0, "{text}");
    for (lib, verdict, code) in [
        (
            format!("pub mod k;\n{module}\nuse y::z::c;\n"),
            "refused",
            0,
        ),
        (
            format!("pub mod k;\nm! {{ {module} }}\nuse y::z::c;\n"),
            "allowed",
            1,
        ),
        (
            format!("pub mod k;\nm! {{ {module} }}\nuse y::x::S;\n"),
            "allowed",
            0,
        ),
    ] {
        let (found, text) = test(&lib, verdict);
        assert_eq!(found, code, "{lib}\n{text}");
    }
}

#[test]
fn a_rule_sees_the_module_by_its_widest_visibility_and_beside_a_use_of_its_own() {
    let deny = |file: &str| {
        tree(&format!(
            "{file}: {{ imports: {{ message: m, unrestricted: true, deny: [{{ id: d, message: m, match: {INNER}, symbols: [helper] }}] }} }}"
        ))
    };
    let arms =
        "pub mod x;\ncfg_if! { if #[cfg(windows)] { mod inner; } else { pub mod inner; } }\n";
    let other = "crates/other/src/lib.rs";
    let manifest = format!(
        "tree: {{ crates/other/src/: {{ imports: {{ message: m, unrestricted: true, deny: [{{ id: d, message: m, match: {INNER}, symbols: [helper] }}] }} }} }}\n"
    );
    let dir = over(&manifest, arms, "pub fn helper() {}\n");
    write(
        dir.path(),
        other,
        "use app::*;\nfn f() { inner::helper(); }\n",
    );
    write(
        dir.path(),
        "crates/other/Cargo.toml",
        "[package]\nname = \"other\"\nedition = \"2021\"\n[dependencies]\napp = { path = \"../app\" }\n",
    );
    write(
        dir.path(),
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nedition = \"2021\"\n",
    );
    checks(&dir, 1, "[d]");
    let own = format!("{IN_A_MACRO}pub use inner::inner;\nfn f() {{ inner::helper(); }}\n");
    let text = "pub use other::g as inner;\npub fn helper() {}\n";
    checks(&over(&deny("lib.rs"), &own, text), 1, "[d]");
}
