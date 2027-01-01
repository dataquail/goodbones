//! What a name that a `use` binds does to the paths that begin with it, where a crate or a module has the name
//! too (#417). `rustc` 1.100.1 reads each form as it is written here, or refuses it where that is said.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const FILE: &str = "src/x.rs";

/// Each import of `text`, read at `file` beside `src/y.rs`, which holds `beside`.
fn read(file: &str, text: &str, beside: &str) -> SourceFacts {
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nedition = \"2024\"\n[dependencies]\nfoo = \"1\"\nvec = \"1\"\n",
            ),
            (
                "src/lib.rs",
                "extern crate alloc;\nmod x;\nmod y;\nmod own;\n",
            ),
            (
                "src/own.rs",
                "pub fn own() {}\npub fn a() {}\npub mod m {}\n",
            ),
            ("src/y.rs", beside),
            (file, text),
        ],
    );
    rust_language(&fs).extractor().read(file, text).facts
}

fn whole(facts: &SourceFacts) -> Vec<String> {
    let mut out: Vec<String> = facts
        .specifiers
        .iter()
        .flat_map(|one| {
            let bindings = facts.pulled(one).bindings;
            bindings
                .iter()
                .map(|binding| format!("{one}#{}", binding.whole_path()))
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn assert_read(file: &str, cases: &[(&str, &[&str])]) {
    for (text, expected) in cases {
        assert_eq!(whole(&read(file, text, "")), *expected, "{text}");
    }
}

const ALLOC: &str = "alloc#alloc::alloc";
const DEALLOC: &str = "alloc#alloc::dealloc";

#[test]
fn the_function_alloc_leaves_the_crate_its_name() {
    let both: &[&str] = &[ALLOC, DEALLOC];
    assert_read(
        FILE,
        &[
            ("use alloc::alloc::{alloc, dealloc};", both),
            ("use alloc::alloc::{dealloc, alloc};", both),
            ("use alloc::{alloc::{alloc, dealloc}};", both),
            ("use alloc::alloc::alloc; use alloc::alloc::dealloc;", both),
            (
                "use ::alloc::alloc::alloc; use alloc::alloc::dealloc;",
                both,
            ),
            ("use ::alloc::alloc::{alloc, dealloc};", both),
            ("pub use alloc::alloc::{alloc, dealloc};", both),
            ("fn f() { use alloc::alloc::{alloc, dealloc}; }", both),
            (
                "use alloc::alloc::alloc; fn f() { alloc::alloc::dealloc() }",
                both,
            ),
            (
                "use alloc::alloc::alloc; fn f() { m! { @ alloc::alloc::dealloc() } }",
                both,
            ),
            (
                "use std::alloc::alloc; use alloc::alloc::dealloc;",
                &[DEALLOC, "std#alloc::alloc"],
            ),
            (
                "#[cfg(a)] use alloc::alloc::{alloc, dealloc};\n#[cfg(not(a))] use std::alloc::{alloc, dealloc};",
                &[ALLOC, DEALLOC, "std#alloc::alloc", "std#alloc::dealloc"],
            ),
            (
                "use std::alloc::alloc; fn f() { alloc::vec![1]; alloc::vec::Vec::new() }",
                &["alloc#vec", "alloc#vec::Vec::new", "std#alloc::alloc"],
            ),
            (
                "use alloc::alloc::{alloc, *}; use alloc::vec;",
                &[r"alloc#alloc::\*", ALLOC, "alloc#vec"],
            ),
        ],
    );
}

#[test]
fn a_module_or_a_type_stays_in_the_way_as_in_rustc() {
    assert_read(
        FILE,
        &[
            // It compiles, and is `alloc::alloc::dealloc`.
            ("use alloc::{alloc, dealloc};", &["alloc#alloc", DEALLOC]),
            (
                "use std::alloc; use alloc::dealloc;",
                &["std#alloc", "std#alloc::dealloc"],
            ),
            (
                "use foo::{self, a}; use foo::b;",
                &["foo#*", "foo#a", "foo#b"],
            ),
        ],
    );
}

#[test]
fn a_use_goes_through_what_it_binds_itself() {
    let assert_read = |cases: &[(&str, &[&str])]| assert_read(FILE, cases);
    assert_read(&[
        (
            "use {std::cmp::Ordering, Ordering::Less};",
            &["std#cmp::Ordering", "std#cmp::Ordering::Less"],
        ),
        (
            "use {foo::sync, sync::Mutex};",
            &["foo#sync", "foo#sync::Mutex"],
        ),
        ("use {foo::sync, sync::*};", &["foo#sync", r"foo#sync::\*"]),
        (
            "use {std::cmp::*, foo::sync, sync::Mutex};",
            &["foo#sync", "foo#sync::Mutex", r"std#cmp::\*"],
        ),
        (
            "fn f() { use {foo::{self as k, sync}, sync::{self as t, mpsc::Sender}}; }",
            &["foo#*", "foo#sync", "foo#sync::mpsc::Sender"],
        ),
        (
            "use {foo::inner::alloc, alloc::Layout};",
            &["foo#inner::alloc", "foo#inner::alloc::Layout"],
        ),
        (
            "mod q { pub use foo::{sync as j, inner as q}; }\nfn f() { use q::{q, alloc}; }",
            &["foo#inner", "foo#inner::alloc", "foo#sync"],
        ),
    ]);
    // Which of the two it is cannot be told, and that is said.
    let facts = read(FILE, "use {foo::vec, vec::Vec};", "");
    assert_eq!(whole(&facts), ["foo#vec"]);
    assert_eq!(facts.limits.len(), 1, "{:?}", facts.limits);
}

/// Each is read below what the `use` names, though `rustc` reads the crate where that is a function (#431).
#[test]
fn a_name_of_unknown_kind_hides_the_crate() {
    assert_read(
        FILE,
        &[
            (
                "use alloc::{format as alloc, vec};",
                &["alloc#format", "alloc#format::vec"],
            ),
            (
                "use foo::x::alloc; use alloc::vec::Vec;",
                &["foo#x::alloc", "foo#x::alloc::vec::Vec"],
            ),
        ],
    );
}

#[test]
fn a_use_of_one_segment_names_the_crate_beside_the_function() {
    assert_read(
        FILE,
        &[
            (
                "use std::alloc::alloc; use alloc as a; use a::vec::Vec;",
                &["alloc#vec::Vec", "std#alloc::alloc"],
            ),
            (
                "use alloc::alloc::alloc; use alloc as a; fn f() { a::alloc::dealloc() }",
                &[ALLOC, DEALLOC],
            ),
            (
                "use std::alloc::alloc; use alloc as a; use a as b; fn f() { b::vec::Vec::new() }",
                &["alloc#vec::Vec::new", "std#alloc::alloc"],
            ),
            (
                "fn f() { use std::alloc::alloc; { use alloc as a; a::vec::Vec::new() } }",
                &["alloc#vec::Vec::new", "std#alloc::alloc"],
            ),
            (
                "use alloc::{alloc::alloc, self as a}; use a::vec;",
                &[ALLOC, "alloc#vec"],
            ),
        ],
    );
    // So it does where another file re-exports it.
    let beside = "use std::alloc::alloc; pub(crate) use alloc as a;";
    let text = "use crate::y::a; fn f() { a::vec::Vec::new() }";
    let facts = read(FILE, text, beside);
    assert_eq!(whole(&facts), ["crate::y#a", "crate::y#a::vec::Vec::new"]);
}

/// A chain of renames under two `cfg`s takes each name once.
#[test]
fn a_long_chain_of_renames_of_the_function_is_read() {
    let chain: String = (0..12)
        .map(|at| format!("a{at} as a{}, ", at + 1))
        .collect();
    let text = ["#[cfg(unix)]", "#[cfg(not(unix))]"]
        .map(|cfg| format!("{cfg}\nuse {{std::alloc::alloc as a0, {chain}}};\n"))
        .concat();
    assert_eq!(
        whole(&read(FILE, &text, "")).first().unwrap(),
        "std#alloc::alloc"
    );
}

#[test]
fn a_file_under_no_target_reads_the_same() {
    assert_read(
        "scripts/x.rs",
        &[
            ("use alloc::alloc::{alloc, dealloc};", &[ALLOC, DEALLOC]),
            ("use alloc::{alloc, dealloc};", &["alloc#alloc", DEALLOC]),
        ],
    );
}

#[test]
fn a_re_export_that_another_file_follows_is_read_the_same() {
    // `vec` is the module of `alloc`, and no crate of that name competes with it.
    for beside in [
        "pub use alloc::{alloc::alloc, vec};",
        "pub use alloc::alloc::alloc; pub use alloc::vec;",
    ] {
        let facts = read(
            FILE,
            "use crate::y::vec; fn f() { vec::Vec::new() }",
            beside,
        );
        assert_eq!(
            whole(&facts),
            ["crate::y#vec", "crate::y#vec::Vec::new"],
            "{beside}"
        );
        assert_eq!(facts.limits, [], "{beside}");
    }
}
