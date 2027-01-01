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
                "[package]\nname = \"app\"\nedition = \"2024\"\n[dependencies]\nother = \"1\"\nplain = \"1\"\nmaybe = { version = \"1\", optional = true }\n",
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

/// It may be the one that is meant. So all is read as if the attribute stood on something else, and nothing is lost
/// that leads to the crate through an item, as it did before #411.
#[test]
fn another_item_of_the_name_counts() {
    for (file, text, expected) in [
        (
            ROOT,
            "#[cfg(all())] #[other::a] extern crate other; #[cfg(any())] mod other {}",
            &[A, "other#*"][..],
        ),
        (
            BELOW,
            "#[cfg(all())] #[other::a] extern crate other; #[cfg(any())] mod other {}",
            &[A, "other#*"],
        ),
        (
            ROOT,
            "#[cfg(all())] #[other::a] pub use other; #[cfg(any())] use std as other;",
            &[A, "other#*", "std#a", "std#*"],
        ),
        (
            ROOT,
            "#[cfg(all())] #[other::a] extern crate other; #[cfg(any())] extern crate std as other;",
            &[A, "other#*", "std#a", "std#*"],
        ),
        (
            BELOW,
            "mod n { pub use other; } #[cfg(all())] #[other::a] use n::other; #[cfg(any())] mod other {}",
            &["other#*", A, "other#*"],
        ),
        // The second module is the one that rustc reads.
        (
            BELOW,
            "mod p { pub use plain::wipe; } #[other::wipe] mod other {} mod other { pub use crate::x::p::*; }",
            &["plain#wipe", "plain#wipe"],
        ),
        (
            BELOW,
            "#[cfg(a)] use plain as other; #[cfg(b)] #[other::wipe] use std as other;",
            &["plain#*", "plain#wipe", "std#wipe", "std#*"],
        ),
    ] {
        assert_eq!(imports(&read(file, text)), expected, "{file}: {text}");
    }
    let text = "fn f() { #[cfg(all())] #[other::a] use other; #[cfg(any())] mod other {} }";
    let limits = read(BELOW, text).limits;
    assert!(limits.iter().any(|one| {
        one.reason
            .contains("`other::a` starts with `other`, which is either")
    }));
}

/// Each leads to the crate, and a macro that keeps the item is accepted too.
#[test]
fn an_item_that_is_the_crate_itself_is_read_as_before() {
    for (text, expected) in [
        ("#[other::a] use other;", &[A, "other#*"][..]),
        ("#[other::a] pub use other;", &[A, "other#*"]),
        ("#[other::a] extern crate other;", &[A, "other#*"]),
        ("#[other::a] use other::{self, a as b};", &[A, "other#*", A]),
        (
            "mod n { pub use other; } #[other::a] use n::other;",
            &["other#*", A, "other#*"],
        ),
        ("#[q::a] use other as q;", &[A, "other#*"]),
        ("#[q::a] extern crate other as q;", &[A, "other#*"]),
    ] {
        for file in [ROOT, BELOW] {
            assert_eq!(imports(&read(file, text)), expected, "{file}: {text}");
        }
    }
}

/// rustc reads each from the crate, or from the item outside.
#[test]
fn what_is_still_missed() {
    for text in [
        "#[cfg(all())] #[other::wipe] mod other {} #[cfg(any())] mod other {}",
        "use plain as other; fn f() { #[other::wipe] struct other; }",
        "#[other::wipe] use crate::y::*;",
        "#[cfg(any())] mod other {} #[other::a] struct S;",
        "#[wipe] trait other { #[other::a] fn f(); }",
        "#[wipe] trait other { fn f() { #[other::a] struct S; } }",
    ] {
        let found = imports(&read(BELOW, text));
        assert!(
            !found.iter().any(|one| one.ends_with("#wipe") || one == A),
            "{text}: {found:?}"
        );
    }
}

/// It may be the one that is meant where the crate is not in the build, so any glob in scope counts.
#[test]
fn a_glob_may_give_the_name() {
    for (text, expected) in [
        (
            "mod m { pub use plain as alloc; } use m::*; #[alloc::a] pub use m::alloc;",
            &["plain#*", "plain#a", "plain#*"][..],
        ),
        (
            "mod m { pub use plain as other; } use m::*; #[other::a] use m::other;",
            &["plain#*", "plain#a", "plain#*"],
        ),
        (
            "mod m { pub use plain as other; } use m::*; #[other::a] use plain as other;",
            &["plain#*", "plain#a", "plain#*"],
        ),
        (
            "mod m { pub use plain as other; } use m::*; #[other::a] extern crate plain as other;",
            &["plain#*", "plain#a", "plain#*"],
        ),
        (
            "mod m { pub use plain as other; } use m::*; #[other::wipe] mod other {}",
            &["plain#*"],
        ),
        (
            "mod m { pub use plain as other; } use m::*; #[other::a] fn f<other>() {}",
            &["plain#*"],
        ),
        // rustc reads past this one, which is over the module of the item.
        (
            "mod m { pub use super::*; } use m::*; #[other::wipe] pub mod other {}",
            &[],
        ),
    ] {
        assert_read(text, expected);
    }
}

/// An `extern crate` of it gives every module a name, as an item does to its own.
#[test]
fn the_crate_root_may_give_the_name() {
    for text in [
        "#[cfg(any())] extern crate plain as other; mod m { #[other::a] fn f<other>() {} }",
        "extern crate plain as other; #[other::a] fn f<other>() {}",
    ] {
        assert_eq!(imports(&read(ROOT, text)), ["plain#*"], "{text}");
    }
}

/// Neither the parameter's crate nor the other item is an import there.
#[test]
fn a_parameter_beside_another_item_of_the_name_is_read_as_before() {
    for text in [
        "#[cfg(all())] #[other::a] fn h<other>() {} #[cfg(any())] use plain as other;",
        "use plain as other; fn f<other>() { #[other::a] struct S; }",
        "fn f<other>() { use plain as other; #[other::a] struct S; }",
    ] {
        assert_read(text, &["plain#*"]);
    }
    assert_read(
        "#[cfg(any())] mod other {} #[other::a] fn f<other>() {}",
        &[],
    );
}

/// An optional dependency is no crate of a build without its feature.
#[test]
fn a_crate_that_may_not_be_there_is_read_as_before() {
    for text in [
        "#[maybe::a] mod maybe {}",
        "#[maybe::a] fn f<maybe>() {}",
        "#[alloc::a] fn f<alloc>() {}",
    ] {
        assert_read(text, &[]);
    }
    assert_read("#[maybe::a] struct S;", &["maybe#a"]);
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
            "extern crate plain as other; mod m { #[other::a] use std as other; }",
            &["plain#*", "std#a", "std#*"],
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

/// In the whole scope, and with the generic parameters.
#[test]
fn what_follows_an_attribute_is_read_as_without_it() {
    for item in [
        "mod other {}",
        "struct other;",
        "use plain as other;",
        "extern crate plain as other;",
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
}

#[test]
fn a_body_that_is_expressions_is_read_as_the_code_of_the_file() {
    assert_read("fn f() { m!({ #[other::wipe] struct other; }) }", &[WIPE]);
    assert_read("fn f<other>() { m!({ #[other::a] struct S; }) }", &[A]);
}
