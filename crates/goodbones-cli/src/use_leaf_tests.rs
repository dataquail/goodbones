//! What a path of a `use`, and one in the code, is beside a `use` that binds the function `alloc` (#417), and what
//! that makes of a repository that passed on 0.5.0, which read `alloc::alloc::alloc::dealloc`.

use crate::attribute_path_tests::{APP, campaign, over_app, reported, repository, said};
use crate::tests::write;

const DEALLOC: &str = "imports: { unrestricted: true, deny: [{ id: d, message: m, builtin: [std, alloc], symbols: [\"alloc::dealloc\"] }] }";
const STD: &str = "imports: { message: m, allow: [std] }";
const FROM_STD: &str = "use std::alloc::alloc;\nuse alloc::vec::Vec;\n";
const BOTH: &str = "use alloc::alloc::{alloc, dealloc};\n";

#[test]
fn a_rule_over_symbols_meets_each_form() {
    for refused in [
        BOTH,
        "use alloc::alloc::alloc;\nuse alloc::alloc::dealloc;\n",
        "use alloc::alloc::alloc;\nfn f() { alloc::alloc::dealloc() }\n",
        "use std::alloc::alloc;\nfn f() { alloc::alloc::dealloc() }\n",
        "use alloc::alloc::alloc;\nuse alloc as a;\nfn f() { a::alloc::dealloc() }\n",
        // It did before too: this `alloc` is the module.
        "use alloc::{alloc, dealloc};\n",
    ] {
        assert_eq!(reported(&over_app(DEALLOC), refused), ["d"], "{refused}");
    }
    for legal in [
        "use alloc::alloc::{alloc, Layout};\n",
        "use alloc::alloc::alloc;\nuse alloc::vec::Vec;\nfn f() { alloc::vec![1]; }\n",
    ] {
        let found = reported(&over_app(DEALLOC), legal);
        assert_eq!(found, Vec::<String>::new(), "{legal}");
    }
}

#[test]
fn a_path_into_alloc_is_no_longer_one_into_std() {
    assert_eq!(
        reported(&over_app(STD), FROM_STD),
        ["crates-app-src/imports"]
    );
    let both = STD.replace("[std]", "[std, alloc]");
    assert_eq!(reported(&over_app(&both), FROM_STD), Vec::<String>::new());
}

/// 0.5.0 reported `std::alloc::alloc::vec::Vec`, so the entry is written here as it wrote it.
#[test]
fn a_finding_on_the_path_that_was_wrong_leaves_a_stale_baseline() {
    let rule = "imports: { unrestricted: true, deny: [{ id: d, message: m, builtin: [std, alloc], symbols: [\"alloc::alloc::**\", \"vec::Vec\"] }] }";
    let manifest = format!("baseline: baseline.json\n{}", over_app(rule));
    let dir = repository(&manifest, FROM_STD);
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    let path = dir.path().join("baseline.json");
    let now = std::fs::read_to_string(&path).unwrap();
    assert!(now.contains("vec::Vec"), "{now}");
    assert!(!now.contains("alloc::alloc::vec"), "{now}");
    let before = now.replace("alloc#vec::Vec", "std#alloc::alloc::vec::Vec");
    assert_ne!(before, now);
    write(dir.path(), "baseline.json", &before);
    let (code, text) = said(&dir, &["check", "crates"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("no longer fire"), "{text}");
    assert_eq!(said(&dir, &["baseline", "crates"]).0, 0);
    assert_eq!(said(&dir, &["check", "crates"]).0, 0);
}

/// A probe is read at each load, so one that was in `ignores` can fire.
#[test]
fn a_campaign_counts_the_crate_that_is_named() {
    let uses = "{ imports: { resolves: { builtin: alloc } } }";
    let probe = |source: &str| {
        format!(
            "{{ path: {APP}, source: {source:?}, edges: {{ alloc: {{ builtin: alloc }}, std: {{ builtin: std }} }} }}"
        )
    };
    let (one, none) = (probe(FROM_STD), probe("use std::fmt;"));
    let loads = repository(&campaign(uses, &one, &none), FROM_STD);
    let (code, text) = said(&loads, &["campaigns", "status", "crates"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("1 left"), "{text}");
    let with = probe("use alloc::vec;");
    let refused = repository(&campaign(uses, &with, &one), FROM_STD);
    let (code, text) = said(&refused, &["campaigns", "status", "crates"]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("ignores probe"), "{text}");
}

#[test]
fn an_expectation_meets_it() {
    for (text, word, expected) in [
        (BOTH, "refused", 0),
        (BOTH, "allowed", 1),
        ("use alloc::{alloc, dealloc};\n", "refused", 0),
        ("use alloc::alloc::{alloc, Layout};\n", "allowed", 0),
    ] {
        let dir = repository(&over_app(DEALLOC), "");
        let plant = format!(
            "plants:\n  - name: p\n    plant: [{{ write: {APP}, text: {text:?} }}]\n    {word}: [d]\n"
        );
        write(dir.path(), "architecture.test.yaml", &plant);
        let (code, said) = said(&dir, &["test"]);
        assert_eq!(code, expected, "{word} {text}\n{said}");
    }
}
