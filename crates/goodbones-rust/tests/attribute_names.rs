//! Where the path of an attribute begins with a name that its own item binds, or that a generic parameter has
//! (#411). `other` is a crate of attribute macros. `rustc` 1.100.1 compiles each form as it is written here, where
//! `wipe` deletes its item and `a` keeps it, but for those that say that it refuses them.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const ROOT: &str = "src/lib.rs";
const BELOW: &str = "src/x.rs";

fn read(file: &str, text: &str) -> SourceFacts {
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nedition = \"2024\"\n[dependencies]\nother = \"1\"\nplain = \"1\"\n",
            ),
            (ROOT, "mod x;\nmod y;\n"),
            ("src/y.rs", "pub mod other {}\n"),
            ("src/x/other.rs", "pub struct S;\n"),
            (file, text),
        ],
    );
    rust_language(&fs).extractor().read(file, text).facts
}

/// Each import by its crate or module and the path below, the specifiers in the order first written.
fn imports(facts: &SourceFacts) -> Vec<String> {
    let of = |one: &String| {
        let held = facts.bindings.get(one).into_iter().flatten();
        let named = held.map(|held| format!("{one}#{}", held.whole_path()));
        named.collect::<Vec<_>>()
    };
    facts.specifiers.iter().flat_map(of).collect()
}

#[track_caller]
fn assert_read(text: &str, expected: &[&str]) {
    assert_eq!(imports(&read(BELOW, text)), expected, "{text}");
}

const WIPE: &str = "other#wipe";
const A: &str = "other#a";

/// A macro that keeps the item is refused on each (E0659).
#[test]
fn the_name_of_its_own_item_hides_no_crate() {
    for (item, also) in [
        ("mod other {}", None),
        ("struct other;", None),
        ("struct other { x: u8 }", None),
        ("enum other {}", None),
        ("union other { x: u8 }", None),
        ("type other = u8;", None),
        ("trait other {}", None),
        ("use std as other;", Some("std#*")),
        ("pub use std::io as other;", Some("std#io")),
        ("extern crate std as other;", Some("std#*")),
        ("extern crate self as other;", None),
        ("use crate::y::*;", None),
    ] {
        for attribute in [
            "#[other::wipe]",
            "#[::other::wipe]",
            "#[cfg_attr(unix, other::wipe)]",
            "#[cfg(unix)] #[doc = \"x\"] #[other::wipe]",
        ] {
            for text in [
                format!("{attribute} {item}"),
                format!("fn f() {{ {attribute} {item} }}"),
                format!("mod m {{ {attribute} {item} }}"),
            ] {
                for file in [ROOT, BELOW] {
                    let found = imports(&read(file, &text));
                    let of_other: Vec<&String> = found
                        .iter()
                        .filter(|one| one.starts_with("other"))
                        .collect();
                    assert_eq!(of_other, [WIPE], "{file}: {text}");
                    if let Some(also) = also {
                        assert!(found.iter().any(|one| one == also), "{text}: {found:?}");
                        assert_eq!(found.len(), 2, "{text}: {found:?}");
                    }
                }
            }
        }
    }
}

/// Each of them on an item, and the attribute of the item stays the crate's whatever the macro does.
#[test]
fn a_generic_parameter_hides_no_crate() {
    for text in [
        "#[other::a] fn f<other>(_: other) {}",
        "#[other::a] fn f<const other: usize>() {}",
        "#[other::a] struct S<other>(other);",
        "#[other::a] enum S<other> { A(other) }",
        "#[other::a] union S<other: Copy> { x: other }",
        "#[other::a] type S<other> = Vec<other>;",
        "#[other::a] trait T<other> {}",
        "#[derive(other::a)] struct S<other>(other);",
        "#[cfg_attr(unix, derive(other::a))] struct S<other>(other);",
        "trait T<other> { #[other::a] fn f(); }",
        "trait T<other> { #[other::a] type X; }",
        "trait T { #[other::a] fn f<other>(); }",
        "struct S<T>(T); #[other::a] impl<other> S<other> {}",
        "struct S<T>(T); impl<other> S<other> { #[other::a] fn f() {} }",
        "struct S<T>(T); impl<other> S<other> { #[other::a] const C: u8 = 1; }",
        "struct S; impl S { #[other::a] fn f<other>() {} }",
        "fn f<other>() { #[other::a] use plain as p; }",
        "fn f<other>() { #[other::a] fn g() {} }",
        "fn f<other>() { #[other::a] mod g {} }",
        "fn f<other>() { #[derive(other::a)] struct S; }",
        "fn f<other>() { fn g() { #[other::a] fn h() {} } }",
        "struct S<T>(T); impl<other> S<other> { fn f() { #[other::a] struct Q; } }",
    ] {
        let found = imports(&read(BELOW, text));
        let of_other: Vec<&String> = found
            .iter()
            .filter(|one| !one.starts_with("plain"))
            .collect();
        assert_eq!(of_other, [A], "{text}");
    }
    assert_read(
        "fn f<other>() { #[other::a] fn g<other>(_: other) { #[other::wipe] struct other; } }",
        &[A, WIPE],
    );
}

#[test]
fn another_item_of_the_name_counts() {
    // The second module is the one that rustc reads.
    assert_read(
        "mod p { pub use plain::wipe; } #[other::wipe] mod other {} mod other { pub use crate::x::p::*; }",
        &["plain#wipe", "plain#wipe"],
    );
    for text in [
        "use plain as other; #[other::wipe] mod other {}",
        "#[other::wipe] mod other {} use plain as other;",
        "#[cfg(a)] use plain as other; #[cfg(b)] #[other::wipe] use plain as other;",
        "use plain as other; fn f() { #[other::wipe] struct other; }",
    ] {
        let found = imports(&read(BELOW, text));
        assert!(found.iter().any(|one| one == "plain#wipe"), "{text}");
        assert!(!found.iter().any(|one| one == WIPE), "{text}");
    }
    // rustc refuses these.
    for text in [
        "#[other::wipe] mod other {} mod other {}",
        "mod other {} fn f() { #[other::wipe] mod other {} }",
        "use crate::y::*; #[other::wipe] mod other {}",
    ] {
        let found = imports(&read(BELOW, text));
        assert!(!found.iter().any(|one| one == WIPE), "{text}: {found:?}");
    }
}

#[test]
fn a_name_is_looked_up_behind_a_use_without_the_item_too() {
    assert_read(
        "use other as q; #[q::wipe] use std as q;",
        &["other#*", WIPE, "std#*"],
    );
    assert_read(
        "#[other::wipe] use std::{fmt, io as other};",
        &[WIPE, "std#fmt", "std#io"],
    );
    // The module of a file was taken for what the attribute names.
    assert_read("#[other::wipe] mod other;", &[WIPE, "crate::x::other#*"]);
}

/// At the crate root an `extern crate` is in the prelude of every module, and only its own attribute is read
/// without it.
#[test]
fn an_extern_crate_of_the_root_is_out_for_its_own_attribute_alone() {
    for (text, expected) in [
        (
            "#[other::wipe] extern crate std as other; mod m { #[other::a] struct S; }",
            &[WIPE, "std#*", "std#a"][..],
        ),
        (
            "#[cfg(a)] extern crate plain as other; #[cfg(b)] #[other::wipe] extern crate std as other;",
            &["plain#*", "plain#wipe", "std#*"],
        ),
        // In another module's file it is no name of the prelude.
        (
            "mod m { #[other::wipe] extern crate std as other; } #[other::a] struct S;",
            &[WIPE, A, "std#*"],
        ),
    ] {
        assert_eq!(imports(&read(ROOT, text)), expected, "{text}");
    }
}

/// What follows an attribute is read in the whole scope and with the generic parameters.
#[test]
fn what_is_taken_out_is_there_again_afterwards() {
    for item in [
        "mod other {}",
        "struct other;",
        "use plain as other;",
        "extern crate plain as other;",
        "use crate::y::*;",
    ] {
        for attribute in [
            "#[other::wipe]",
            "#[other::wipe] #[other::wipe]",
            "#[derive(other::wipe, other::wipe)]",
        ] {
            let after = "#[other::b] struct S; fn g() { other::c(); #[other::d] struct S; }";
            let with = imports(&read(ROOT, &format!("{attribute} {item} {after}")));
            let without = imports(&read(ROOT, &format!("{item} {after}")));
            let rest: Vec<&String> = with.iter().filter(|one| *one != WIPE).collect();
            assert_eq!(
                rest,
                without.iter().collect::<Vec<_>>(),
                "{attribute} {item}"
            );
            assert_ne!(rest.len(), with.len(), "{attribute} {item}");
        }
    }
    assert_read("fn f<other>() { #[other::a] struct S; other::x(); }", &[A]);
}

#[test]
fn what_names_no_crate_is_read_as_before() {
    for text in [
        "fn f<other>() { other::x(); }",
        "fn f() { mod other {} #[other::a] struct S; }",
        "struct S; impl S { #[Self::a] fn f() {} }",
        "#[rustfmt::skip] mod rustfmt {}",
        "#[wipe] mod other {}",
        "#[cfg(test)] #[other::wipe] mod other {}",
        "#[cfg_attr(test, other::wipe)] mod other {}",
        // rustc refuses these two: the trait and the struct are there.
        "trait other { #[other::a] fn f(); }",
        "struct other { #[other::a] x: u8 }",
        // The body of a macro that is no expression binds the name for the whole body.
        "m! { #[other::wipe] mod other {} }",
    ] {
        assert_read(text, &[]);
    }
    let facts = read(BELOW, "#[fmt::a] use std::fmt;");
    assert_eq!(imports(&facts), ["std#fmt"]);
    let mut limits = facts.limits.iter();
    assert!(limits.any(|one| one.reason.starts_with("`fmt::a` starts with `fmt`")));
}

#[test]
fn a_body_that_is_expressions_is_read_as_the_code_of_the_file() {
    assert_read("fn f() { m!({ #[other::wipe] struct other; }) }", &[WIPE]);
    assert_read("fn f<other>() { m!({ #[other::a] struct S; }) }", &[A]);
}
