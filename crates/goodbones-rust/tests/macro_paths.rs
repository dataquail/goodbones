//! The paths in a macro whose arguments are no expressions, and in a `macro_rules!` (#372). `rustc` takes
//! each body as it is written here, where the macro gives back what it is handed.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::{BindingKind, SourceFacts};
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const FILE: &str = "crates/app/src/x.rs";

/// `app` over `base` and `log`, with a module `y` that holds a module `log`, read at `x`.
fn read(text: &str) -> SourceFacts {
    let package = |name: &str, more: &str| format!("[package]\nname = \"{name}\"\n{more}");
    let takes = "[dependencies]\nbase = { path = \"../base\" }\nlog = \"1\"\nserde = \"1\"\n";
    let files = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n".to_owned(),
        ),
        ("crates/base/Cargo.toml", package("base", "")),
        (
            "crates/base/src/lib.rs",
            "pub mod b;\npub fn a() {}\npub struct T;\n".to_owned(),
        ),
        ("crates/base/src/b.rs", "pub fn c() {}\n".to_owned()),
        ("crates/app/Cargo.toml", package("app", takes)),
        (
            "crates/app/src/lib.rs",
            "pub mod x;\npub mod y;\n".to_owned(),
        ),
        (
            "crates/app/src/y.rs",
            "pub struct S;\npub mod log;\n".to_owned(),
        ),
        ("crates/app/src/y/log.rs", "pub struct Mine;\n".to_owned()),
        (FILE, text.to_owned()),
    ];
    let files = files.each_ref().map(|(file, text)| (*file, text.as_str()));
    let fs = FileSystemFake::new(Vec::<String>::new(), &files);
    let read = rust_language(&fs).extractor().read(FILE, text);
    assert!(!read.unparsed, "{text}");
    read.facts
}

/// `specifier symbol`, with the path and the alias where there is one.
fn pulled(facts: &SourceFacts) -> Vec<String> {
    let of = |one: &String| {
        let bound = facts.bindings.get(one).into_iter().flatten();
        let named = bound.map(|bound| {
            let path = bound
                .path
                .as_ref()
                .map_or_default(|path| format!(" {path}"));
            let alias = bound
                .local
                .as_ref()
                .map_or_default(|local| format!(" as {local}"));
            let glob = if bound.glob { " glob" } else { "" };
            format!("{one} {}{path}{alias}{glob}", bound.symbol)
        });
        named.collect::<Vec<_>>()
    };
    facts.specifiers.iter().flat_map(of).collect()
}

/// What the body of a macro, itself in a function, is an import of. It keeps a limit, and nothing else changes.
#[track_caller]
fn holds(body: &str, expected: &[&str]) {
    let is_a_limit = |facts: &SourceFacts| match facts.limits.as_slice() {
        [one] => {
            one.reason
                .contains("of its paths only those that start with")
                && !one.lost_path
        }
        _ => false,
    };
    for text in [
        format!("m! {{ @ {body} }}"),
        format!("fn f() {{ m! {{ @ {body} }} }}"),
    ] {
        let facts = read(&text);
        assert_eq!(pulled(&facts), expected, "{text}");
        assert!(is_a_limit(&facts), "{text}\n{:?}", facts.limits);
        let calls = facts.member_sites.iter().map(|one| one.name.as_str());
        assert_eq!(calls.collect::<Vec<_>>(), ["m!"], "{text}");
    }
}

#[test]
fn a_path_is_read_where_it_starts_at_a_crate_that_the_file_can_name() {
    for (body, expected) in [
        ("base::a()", &["base a"][..]),
        ("base::b::c()", &["base::b c"]),
        ("std::fs::read(x)", &["std fs fs::read"]),
        ("core::mem::swap", &["core mem mem::swap"]),
        ("serde::Serialize", &["serde Serialize"]),
        ("crate::y::S", &["crate::y S"]),
        ("super::y::S", &["crate::y S"]),
        ("self::super::y::S", &["crate::y S"]),
        // What names nothing is an import of the crate, as in ordinary code.
        ("crate::gone::S", &["crate gone gone::S"]),
        // No crate that it can name, and no path of one.
        ("other::a proc_macro::A Vec::new T::a Self::a", &[]),
        ("crate self super base", &[]),
        ("self.base.a crate: 1", &[]),
        ("self::Own", &[]),
        ("\"base::a\" /* base::a */ 'b' b\"base::a\"", &[]),
        ("/// base::a\n fn f() {}", &[]),
    ] {
        holds(body, expected);
    }
}

#[test]
fn a_path_is_read_where_it_starts_and_nowhere_else() {
    for (body, expected) in [
        ("::base::a", &["base a"][..]),
        ("::crate::a", &[]),
        ("impl ::base::T for u8 {}", &["base T"]),
        ("struct P(pub(crate) ::base::T);", &["base T"]),
        (
            "fn f() -> ::base::T {} x => ::base::a",
            &["base T", "base a"],
        ),
        ("r#base::r#a", &["base a"]),
        ("0..base::N 0..=base::M", &["base N", "base M"]),
        ("base::T::<serde::A>::new", &["base T T::new", "serde A"]),
        (
            "base::T::<fn(u8) -> serde::A>::new",
            &["base T T::new", "serde A"],
        ),
        ("Vec<base::T>", &["base T"]),
        ("<base::T as serde::A>::f", &["base T", "serde A"]),
        ("base::m!(serde::a)", &["base m", "serde a"]),
        ("(base::a; [serde::a; 2])", &["base a", "serde a"]),
        // What continues something is no path of its own.
        ("Own::base::a <T>::base::a x.base::<u8>()", &[]),
        ("$x::base::a #x::base::a", &[]),
        ("'base 'a: 'crate", &[]),
        ("$(base)::* $(a)::base::a", &[]),
        // Where it leads is not known.
        ("crate::$x base::b::$x base::{a}", &[]),
        ("base: :a base : : a", &[]),
        // Who sees a name is no import.
        ("pub(in crate::y) fn f() {} pub(super) struct S;", &[]),
        ("pub (crate::y::S)", &["crate::y S"]),
    ] {
        holds(body, expected);
    }
}

#[test]
fn a_use_in_a_body_is_a_use() {
    for (body, expected) in [
        (
            "use base::{a, b::c as d, b::*};",
            &["base a as a", "base::b c as d", "base::b * glob"][..],
        ),
        ("use base::a as _;", &["base a"]),
        ("use base;", &["base * as base"]),
        ("use base::{self};", &["base * as base"]),
        ("use ::base::T;", &["base T as T"]),
        ("pub(crate) use crate::y::S;", &["crate::y S as S"]),
        ("extern crate base;", &["base * as base"]),
        ("extern crate base as other;", &["base * as other"]),
        ("extern crate self as me;", &[]),
        // No tree of a `use`.
        ("impl A + use<'a, T> { base::a }", &["base a"]),
        ("use base::a", &["base a"]),
        ("use x of base::a;", &["base a"]),
    ] {
        holds(body, expected);
    }
}

/// `y::log` is a module of this crate, and `log` a dependency.
#[test]
fn a_name_that_hides_a_crate_is_not_taken_for_it() {
    // In the file, it is looked up as for any other path.
    for (above, expected) in [
        ("", &["log Mine"][..]),
        (
            "use crate::y::log;",
            &["crate::y::log * as log", "crate::y::log Mine"],
        ),
        (
            "use crate::y::*;",
            &["crate::y * glob", "crate::y::log Mine"],
        ),
        ("mod log { pub struct Mine; }", &[]),
        ("use base as log;", &["base * as log", "base Mine"]),
        ("fn log() {}", &["log Mine"]),
    ] {
        let facts = read(&format!("{above} m! {{ @ log::Mine }}"));
        let mut seen = pulled(&facts);
        seen.sort();
        assert_eq!(seen, expected, "{above}");
    }
    // In the body, it hides the crate from the whole of the body.
    for (body, expected) in [
        (
            "use crate::y::log; log::Mine",
            &["crate::y::log * as log"][..],
        ),
        (
            "log::Mine { use crate::y::log; }",
            &["crate::y::log * as log"],
        ),
        ("mod log { } log::Mine", &[]),
        ("struct log; log::Mine", &[]),
        ("extern crate base as log; log::Mine", &["base * as log"]),
        (
            "use crate::y::log; ::log::Mine",
            &["crate::y::log * as log", "log Mine"],
        ),
        ("use log; log::Mine", &["log * as log", "log Mine"]),
        ("fn log() {} log::Mine", &["log Mine"]),
        (
            "use crate::y::*; log::Mine",
            &["crate::y * glob", "crate::y::log Mine"],
        ),
    ] {
        holds(body, expected);
    }
}

#[test]
fn a_module_in_a_body_is_where_its_paths_start() {
    for (body, expected) in [
        ("mod m { use super::*; use super::Own; self::a }", &[][..]),
        ("mod m { super::super::y::S }", &["crate::y S"]),
        (
            "mod m { mod n { super::super::super::y::S super::a } }",
            &["crate::y S"],
        ),
        ("mod m { base::a } super::y::S", &["base a", "crate::y S"]),
        // Above the root of the crate there is nothing.
        ("super::super::y::S", &[]),
    ] {
        holds(body, expected);
    }
}

#[test]
fn an_attribute_in_a_body_is_read_as_on_an_item() {
    for (body, expected) in [
        ("#[base::a(serde::b)] fn f() {}", &["base a"][..]),
        ("#[derive(Clone, serde::A)] struct S;", &["serde A"]),
        (
            "#[cfg_attr(unix, base::a, derive(serde::A))] struct S;",
            &["base a", "serde A"],
        ),
        (
            "#[cfg_attr(test, base::a)] #[cfg_attr(false, base::a)] struct S;",
            &[],
        ),
        ("#![base::a]", &["base a"]),
        (
            "#[doc = base::a!()] #[rustfmt::skip] #[allow(base::a)] fn f() {}",
            &[],
        ),
    ] {
        holds(body, expected);
    }
}

#[test]
fn test_code_in_a_body_is_not_read() {
    for (body, expected) in [
        (
            "#[cfg(test)] use base::a; use serde::A;",
            &["serde A as A"][..],
        ),
        (
            "#[cfg(test)] #[serde::a] fn f() { base::a } serde::A",
            &["serde A"],
        ),
        ("#[cfg(test)] mod t { base::a } serde::A", &["serde A"]),
        ("mod t { #![cfg(test)] base::a } serde::A", &["serde A"]),
        ("#[cfg(all(test, unix))] { base::a }", &[]),
        (
            "if #[cfg(test)] { base::a } else { serde::A }",
            &["serde A"],
        ),
        (
            "if #[cfg(not(test))] { serde::A } else { base::a } base::T",
            &["base T", "serde A"],
        ),
        (
            "if #[cfg(not(test))] { serde::A } else if #[cfg(unix)] { base::a } else { base::a }",
            &["serde A"],
        ),
        (
            "if #[cfg(unix)] { serde::A } else { base::a }",
            &["base a", "serde A"],
        ),
        (
            "cfg_select! { test => { base::a } _ => { serde::A } }",
            &["serde A"],
        ),
    ] {
        let facts = read(&format!("m! {{ @ {body} }}"));
        let mut seen = pulled(&facts);
        seen.sort();
        assert_eq!(seen, expected, "{body}");
    }
    let select = "cfg_select! { not(test) => { use base::a; } _ => { use serde::A; } }";
    assert_eq!(pulled(&read(select)), ["base a as a"]);
    for under in [
        "#[cfg(test)] mod t { m! { @ base::a } }",
        "#[cfg(test)] m! { @ base::a }",
    ] {
        assert_eq!(pulled(&read(under)), Vec::<String>::new());
    }
}

#[test]
fn of_what_a_macro_expands_to_only_dollar_crate_is_read() {
    for (rules, expected) in [
        ("() => { $crate::y::S }", &["crate::y S"][..]),
        (
            "() => { use $crate::y::{S, log::Mine as M}; }",
            &["crate::y S as S", "crate::y::log Mine as M"],
        ),
        (
            "() => { #[$crate::y::a] #[derive($crate::y::D)] struct S; }",
            &["crate::y a", "crate::y D"],
        ),
        (
            "() => { $crate::m!() } ; ($a:tt) => { $crate::y::S }",
            &["crate m", "crate::y S"],
        ),
        ("() => { mod a { $crate::y::S } }", &["crate::y S"]),
        (
            "() => { macro_rules! n { () => { $crate::y::S } } }",
            &["crate::y S"],
        ),
        // Whoever expands it says what these are.
        (
            "() => { base::a crate::y::S super::y::S use base::a; ::base::a }",
            &[],
        ),
        ("() => { extern crate base; #[base::a] fn f() {} }", &[]),
        ("() => { $crate::$x $x::y::S $crate }", &[]),
        ("() => { macro_rules! n { () => { $$crate::y::S } } }", &[]),
        // What it matches names nothing.
        ("($crate::y::S) => {}", &[]),
        ("() => { #[cfg(test)] use $crate::y::S; }", &[]),
        ("() => { quote! { $crate::y::S } }", &[]),
    ] {
        for exported in ["", "#[macro_export] "] {
            let text = format!("{exported}macro_rules! m {{ {rules} }}");
            let facts = read(&text);
            assert_eq!(pulled(&facts), expected, "{text}");
            assert_eq!(facts.limits.len(), 1, "{text}");
            assert!(facts.limits[0].reason.contains("start with `$crate`"));
        }
    }
    // One that is defined in the arguments of another.
    holds(
        "macro_rules! n { (base::a) => { base::a $crate::y::S } } serde::A",
        &["crate::y S", "serde A"],
    );
}

#[test]
fn code_for_another_crate_is_not_read() {
    for name in [
        "quote",
        "quote::quote",
        "quote_spanned",
        "parse_quote",
        "stringify",
    ] {
        let last = name.rsplit("::").next().unwrap();
        let facts = read(&format!(
            "fn f() {{ {name}! {{ use base::a; #x crate::y::S }} }}"
        ));
        assert_eq!(pulled(&facts), Vec::<String>::new());
        let limits = facts
            .limits
            .iter()
            .filter(|one| one.reason.contains(&format!("`{last}!`")));
        assert_eq!(limits.count(), 1);
        holds(&format!("{last}! {{ base::a }} serde::A"), &["serde A"]);
    }
}

/// Nested macros too: each path is one import, by whichever reader meets it.
#[test]
fn a_path_is_read_once() {
    for (code, expected) in [
        ("vec![base::a(); 3];", 1),
        ("vec![base::a(), base::a()];", 2),
        ("assert_matches!(x, base::A | base::B(_) if y);", 2),
        ("println!(\"{}\", vec![base::a(); 3]);", 1),
        ("m! { x => { println!(\"{}\", base::a()) } };", 1),
        ("matches!(x, base::A | base::B(_) if y);", 2),
    ] {
        let facts = read(&format!("fn f() {{ {code} }}"));
        assert_eq!(
            facts.bindings.get("base").map_or(0, Vec::len),
            expected,
            "{code}"
        );
    }
}

#[test]
fn the_facts_have_the_place_and_the_kind_of_each() {
    let facts =
        read("m! { @\n  é = base::a, $crate::y::S\n}\nthread_local! { static A: base::T = x; }");
    assert_eq!(pulled(&facts), ["base a", "base T", "crate::y S"]);
    assert!(
        facts.bindings["base"]
            .iter()
            .all(|one| one.kind == BindingKind::Named)
    );
}

/// What a glob brings in may hide a crate, and no path is looked for behind more of them than any code has.
#[test]
fn a_body_of_very_many_globs_is_read_as_far_as_it_is_sure() {
    let globs = |count: usize| {
        let one = |at: usize| format!("use crate::y::m{at}::*;");
        (0..count).map(one).collect::<String>()
    };
    let symbols = |count: usize| {
        let facts = read(&format!("m! {{ {} base::a crate::y::S }}", globs(count)));
        let named = pulled(&facts).into_iter();
        named
            .filter(|one| !one.ends_with("glob"))
            .collect::<Vec<_>>()
    };
    assert_eq!(symbols(32), ["crate::y S", "base a"]);
    assert_eq!(symbols(33), ["crate::y S"]);
}
