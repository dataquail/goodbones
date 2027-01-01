//! A path in the arguments of a macro that are no expressions, through a name that a `use` binds, is an import (#414),
//! and what that makes of a repository that passed on 0.5.0. What else an import there does is in
//! `macro_path_tests.rs`.

use crate::attribute_path_tests::{
    APP, EDGES, OPEN, RESOLVE, WITHOUT, campaign, over_app, reported, repository, said,
};
use crate::tests::write;

#[test]
fn a_rule_over_symbols_reports_what_is_below_the_use() {
    let deny = |module: &str, symbol: &str| {
        over_app(&format!(
            "imports: {{ unrestricted: true, deny: [{{ id: d, message: m, {module}, symbols: [\"{symbol}\"] }}] }}"
        ))
    };
    let exports = format!(
        "exports: [{{ name: d, message: m, module: \"crates/other/**\", symbols: [a] }}]\n{OPEN}"
    );
    for (manifest, refused, legal) in [
        (
            deny("builtin: [std]", "time::SystemTime"),
            "use std::time;\nfn f() { tokio::select! { _ = g(time::SystemTime::now()) => {} } }\n",
            "use std::time;\nfn f() { tokio::select! { _ = g(time::Instant::now()) => {} } }\n",
        ),
        (
            deny("builtin: [std]", "fs::read"),
            "use std::{fs as fs_alias};\nfn f() { m! { @ fs_alias::read(x) } }\n",
            "use std::{fs as fs_alias};\nfn f() { m! { @ fs_alias::write(x) } }\n",
        ),
        // A nearer item has the name.
        (
            deny("builtin: [std]", "time::SystemTime"),
            "use std::time;\nfn f() { m! { @ time::SystemTime } }\n",
            "use std::time;\nfn f() { enum time { SystemTime } m! { @ time::SystemTime } }\n",
        ),
        (
            exports,
            "use other as o;\nm! { @ o::a() }\n",
            "use other as o;\nm! { @ o::b() }\n",
        ),
    ] {
        assert_eq!(reported(&manifest, refused), ["d"], "{refused}");
        assert_eq!(reported(&manifest, legal), Vec::<String>::new(), "{legal}");
    }
}

/// The `use` names one file, and the path in the macro one below it.
#[test]
fn a_rule_over_files_reports_the_module_below_the_use() {
    let x = "use crate::z;\nm! { @ z::deep::a() }\n";
    let own = "imports: { message: m, allow: [std, \"crates/app/src/z.rs\"] }";
    let cycles = "graph: { cycles: [{ name: c, message: m, within: \"crates/app/src/**\", withinNot: [\"crates/app/src/lib.rs\", \"crates/app/src/z.rs\"] }] }\n";
    let code = |manifest: &str, x: &str| {
        let dir = repository(manifest, x);
        let lib = "pub mod x;\npub mod y;\npub mod z;\n";
        write(dir.path(), "crates/app/src/lib.rs", lib);
        write(dir.path(), "crates/app/src/z.rs", "pub mod deep;\n");
        write(dir.path(), "crates/app/src/z/deep.rs", "use crate::x::S;\n");
        said(&dir, &["check", "crates"])
    };
    let over_x = format!("tree: {{ crates/app/src/x.rs: {{ {own} }} }}\n");
    for manifest in [over_x, format!("{cycles}{OPEN}")] {
        let (found, text) = code(&manifest, x);
        assert_eq!(found, 1, "{text}");
        let (found, text) = code(&manifest, "use crate::z;\nm! { @ z::a() }\n");
        assert_eq!(found, 0, "{text}");
        // The same in ordinary code.
        assert_eq!(
            code(&manifest, "use crate::z;\nfn f() { z::deep::a() }\n").0,
            1
        );
    }
}

/// A `use` that does not resolve fails already, and what goes through it in a macro does no more than in code.
#[test]
fn a_use_that_does_not_resolve_loses_no_other_import() {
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
    let ignore = "ignoreUnresolved: [\"^other::shared$\"]";
    let ignored = RESOLVE.replace("unresolved: error", ignore);
    for text in [
        "use other::shared;\nBODY",
        "use other::shared::T as shared;\nBODY",
    ] {
        for body in ["m! { @ shared::m() }\n", "fn f() { shared::m() }\n"] {
            let text = text.replace("BODY", body);
            assert_eq!(checked(&text, RESOLVE).0, 1, "{text}");
            let (code, said) = checked(&text, &ignored);
            assert_eq!(code, 0, "{text}\n{said}");
        }
    }
    // A name of no crate loses the `use` alone: in code each path through it is lost too.
    let lost = |x: &str| {
        let dir = repository(&manifest, x);
        let facts = said(&dir, &["facts", APP, "--json"]).1;
        facts.matches("names nothing in scope").count()
    };
    assert_eq!(lost("use gone::b;\n"), 1);
    assert_eq!(lost("use gone::b;\nm! { @ b::c() }\n"), 1);
    assert_eq!(lost("use gone::b;\nfn f() { b::c() }\n"), 2);
}

#[test]
fn a_cycle_that_grows_leaves_a_stale_baseline() {
    let cycles = format!(
        "baseline: baseline.json\ngraph: {{ cycles: [{{ name: c, message: m, within: \"crates/**\" }}] }}\n{OPEN}"
    );
    let dir = repository(&cycles, "use crate::z;\n");
    let lib = "pub mod x;\npub mod y;\npub mod z;\n";
    write(dir.path(), "crates/app/src/lib.rs", lib);
    write(dir.path(), "crates/app/src/z.rs", "use crate::x;\n");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
    let through = "use crate::z;\nextern crate self as me;\nm! { @ me::y::a() }\n";
    write(dir.path(), APP, through);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("1 baseline entries no longer fire"), "{text}");
}

/// With `symbols` in its term, a campaign gains a holdout, and is refused where a probe of it changes sides.
#[test]
fn a_campaign_and_its_probe_meet_it() {
    let uses = "{ imports: { resolves: { external: serde }, symbols: [b] } }";
    let probe = |source: &str| format!("{{ path: {APP}, source: {source:?}, {EDGES} }}");
    let through = "use serde as s; m! { @ s::b }";
    let (with, without) = (probe("use serde::b;"), probe("use serde::c;"));
    let gains = repository(&campaign(uses, &with, &without), through);
    let status = said(&gains, &["campaigns", "status", "crates"]).1;
    assert!(status.contains("1 left"), "{status}");
    let refused = repository(&campaign(uses, &with, &probe(through)), WITHOUT);
    let (code, text) = said(&refused, &["campaigns", "status", "crates"]);
    assert_ne!(code, 0);
    assert!(text.contains("do not report their own probe"), "{text}");
}
