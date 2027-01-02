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

/// What the body of a macro, itself in a function, is an import of. It keeps a limit.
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
        // What else is a call is for `macro_calls.rs`.
        let first = facts.member_sites.first();
        assert_eq!(first.map(|one| one.name.as_str()), Some("m!"), "{text}");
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
        ("<base::T as serde::A>::f", &["base T", "serde A A::f"]),
        ("base::m!(serde::a)", &["base m", "serde a"]),
        ("(base::a; [serde::a; 2])", &["base a", "serde a"]),
        // What continues something is no path of its own.
        ("Own::base::a <T>::base::a x.base::<u8>()", &[]),
        ("$x::base::a #x::base::a", &[]),
        ("'base 'a: 'crate", &[]),
        ("$(base)::* $(a)::base::a", &[]),
        // As far as it is written out: `crate::$x` may be in any file of the crate.
        (
            "crate::$x crate::y::$x crate::y::log::$x",
            &["crate::y::log *"],
        ),
        (
            "base::b::$x() base::{a, T} base::{ a() }",
            &["base::b *", "base a", "base T", "base *"],
        ),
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
        ("use base::a", &["base a as a"]),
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
    // In the body, a `use` gives the name to its group, and hides the crate from the rest of the module.
    for (body, expected) in [
        (
            "use crate::y::log; log::Mine",
            &["crate::y::log * as log", "crate::y::log Mine"][..],
        ),
        (
            "log::Mine { use crate::y::log; }",
            &["crate::y::log * as log"],
        ),
        ("mod log { } log::Mine", &[]),
        ("struct log; log::Mine", &[]),
        (
            "extern crate base as log; log::Mine",
            &["base * as log", "base Mine"],
        ),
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

/// The parser reads code, and the reader of tokens the same code in a macro. Both give the same imports,
/// with an attribute at the `§` or none, and with a `#[cfg(test)]` there.
#[track_caller]
fn is_read_as_code(code: &str) {
    let imports = |code: &str| -> Vec<String> {
        let mut all = pulled(&read(code));
        all.sort();
        all.dedup();
        all
    };
    for attribute in [
        "",
        "#[inline]",
        "#[cfg(unix)]",
        "#[cfg(test)]",
        "#[cfg(test)] #[inline]",
    ] {
        let code = code.replace('§', attribute);
        let ordinary = imports(&code);
        assert!(
            ordinary.iter().any(|one| one.starts_with("log"))
                || !code.contains("log::")
                || code.contains("mod t")
        );
        assert_eq!(imports(&format!("m! {{ @ {code} }}")), ordinary, "{code}");
    }
}

#[test]
fn what_is_read_in_a_macro_is_what_is_read_as_code() {
    for code in [
        // Items.
        "§ use base::a; use log::c;",
        "§ use base::{self, b::{c, d as e}, T as _, *}; use log::c;",
        "§ use base::base; fn f() { log::log() }",
        "§ use ::base::{a, b}; type A = ::log::B;",
        "§ extern crate base; extern crate log as other;",
        "§ fn f<T: base::A>(a: &'static base::B) -> base::C where T: log::D { base::a() } fn g() { log::a() }",
        "§ pub(crate) const A: [base::T; 2] = [base::T { a: 1 }, base::a()]; const B: log::T = log::a();",
        "§ static A: base::T = base::T { a: 1 }; static B: log::T = 1;",
        "§ type A<T> = base::B<T, log::C<T>>; type B = <A as log::C>::D;",
        "§ impl<T> ::base::A for S<T> { type B = base::T; } impl ::log::A for S {}",
        "§ impl base::A<{ 1 }> for S {} impl<'a> log::A<'a> for &'a ::log::T {}",
        "§ #[base::a(b)] struct S; #[log::a] struct T;",
        "#[base::a] § struct S; #[log::a] struct T;",
        "#[derive(base::A)] § #[derive(base::B)] struct S(base::T); struct T(log::T);",
        "§ mod m { use base::a; } mod n { fn f() { ::log::a() } }",
        "§ macro_rules! m { () => { $crate::y::S } } use log::c;",
        "§ base::a! { base::b } log::a!(log::b);",
        "§ trait A: base::A { fn f() -> base::T; } trait B: for<'a> log::A<'a> {}",
        "§ union U { a: base::T } enum E { A(log::T) }",
        // Elements of a list.
        "struct S { § a: base::T, b: log::T }",
        "struct S(§ base::T, log::T);",
        "enum E { § A(base::T), § B { a: base::T }, § C = base::N, D(log::T) }",
        "fn f(§ a: base::T, b: log::T) {}",
        "impl<§ A: base::A, B: log::A> S<A, B> { }",
        "impl<A, § B: base::A> log::A<B> for S<A> { }",
        "fn f<§ 'a, § T: base::A>(a: log::T) {}",
        "fn f() { let a = S { § a: base::a(), b: log::a() }; }",
        "fn f() { let a = [§ base::a(), log::a()]; }",
        "fn f() { match a { § base::A => base::a(), § base::B { .. } => { base::b() } _ => log::a() } }",
        "fn f() { match a { § A if base::a() => if b { base::a() } else { base::b() } _ => log::a() } }",
        // Statements.
        "fn f() { § let a = if b { 1 } else { base::a() }; log::a() }",
        "fn f() { § let base::T { a } = base::a() else { return base::b() }; log::a() }",
        "fn f() { § if a < b { base::a() } else if c { base::b() } else { base::d() } log::a() }",
        "fn f() { § for a in base::a() { base::b() } log::a() }",
        "fn f() { § 'a: while let base::T { a } = b { base::a() } log::a() }",
        "fn f() { § match a { _ => base::a() } log::a() }",
        "fn f() { § base::a(base::T { a: 1 }); log::a() }",
        "fn f() { § base::a! { b } log::a() }",
        "fn f() { § unsafe { base::a() } log::a() }",
        // What has a `<` in it, or braces that do not end it.
        "fn f() { match x { § 1 if a < b => 1, 2 if c > d => log::a(), _ => 2 } }",
        "fn f() { match x { § 1 if a <= b => base::a(), 2 if c >= d => log::a(), _ => 2 } }",
        "fn f() { match x { § 1 => { base::a() } | 2 => log::a(), _ => 3 } }",
        "fn f() { match x { § 1 => |a: u8, b: u8| base::a(), _ => log::a() } }",
        "fn f() { match x { § base::A { a } | base::B(a) if a < b && c > d => base::a::<u8, u8>(), _ => log::a() } }",
        "fn f() { g(§ a < b, log::a() > d) }",
        "fn f() { g(§ a < b, c, log::a() > (d)) }",
        "fn f() { [§ a < b, log::a() > d] }",
        "fn f() { g(§ a < b, log::a() > -d); g(§ a < b, log::a() >= d); g(§ a << b, log::a() >> d) }",
        "fn f() { match x { § 1 => a < b, 2 if c > log::N => 1, _ => 2 } }",
        "fn f() { S { § a: b < c, d: log::a() > -e } }",
        "struct S { § a: A<<base::T as B>::C, base::D>, § b: A<-1, base::N>, c: log::T }",
        "struct S(§ A<base::B, C>, log::T);",
        "fn f() { S { § a: b < c, d: log::a() > e } }",
        "fn f() { S { § a: b < c, d, e: log::a() > f } }",
        "fn f() { S { § a: b < c, #[cfg(unix)] d: log::a() > e } }",
        "fn f() { S { § a: b < c, #[cfg(unix)] d, e, #[inline] f: log::a() > g } }",
        "fn f() { § { base::a() } |x| log::a(); }",
        "fn f() { § if let Some(x) = unsafe { g() } { base::a(x); } log::a() }",
        "fn f() { § if g::<u8, u8>() { base::a(); } log::a() }",
        "fn f() { § match unsafe { g() } { _ => base::a() } log::a() }",
        "fn f() { § if m! { a } { base::a() } log::a() }",
        "fn f() { § while x::<{ 1 }>() { base::a() } log::a() }",
        "fn f() { § while { a } < { b } { base::a() } log::a() }",
        "fn f() { g(§ |_, b| { base::a() }, log::a()) }",
        "fn f() { let S { § ref a, § b: ref c, § d: base::A, e: log::A } = f; }",
        "fn f() { § let a = |b, c| { base::a() }; log::a() }",
        "fn f() { § let a = (b as base::T) < c; log::a() }",
        "fn f() { g(§ if a { base::a() } else { b } + 1, log::a()) }",
        "fn f() { let S { § a: base::A(b) | base::B(b), c: log::A } = d; }",
        "impl S { § fn f(&self) -> base::T { base::a() } § const A: base::T = 1; fn g() { log::a() } }",
        "trait S { § fn f(&self) -> base::T; § type A: base::T; fn g() { log::a() } }",
        // A module of test code after an attribute of something else.
        "#[base::a] struct S; mod t { #![cfg(test)] log::a!(); }",
        "#[derive(base::A)] struct S; mod t { #![cfg(test)] }",
        "#[allow(unused)] use base; mod t { #![cfg(test)] }",
        // What opens with a `#![cfg(test)]` is test code whole.
        "#[base::a] pub(crate) mod t { #![cfg(test)] }",
        "fn f(a: base::T) { #![cfg(test)] base::a() } fn g() { log::a() }",
        "#[base::a] pub async fn f() { #![cfg(test)] } fn g() { log::a() }",
        "impl base::T { #![cfg(test)] } impl S { fn g() { log::a() } }",
        "fn f() -> impl base::T { log::a() }",
        "mod base { #![cfg(test)] } fn f() { ::base::a(); log::a() }",
        // Expressions.
        "fn f() { if n > ::base::N && m < ::log::N { } }",
        "fn f() { <base::T>::a(); <base::T<u8>>::a(); <T as log::A>::a(); <T as ::log::A<u8>>::a() }",
        "struct S { a: <T as base::A>::B, b: <base::T>::B } fn f(a: <T as log::A>::B) { S { a: <T as log::A>::a() } }",
        "fn f() { a::<<T as base::A>::B>(); a = <T as log::A>::a() }",
        "fn f() { Vec::<base::T>::a(); base::T::<log::T>::a::<u8>() }",
        "fn f() { a.base.b(); a..base::N; |a: base::T| -> log::T { b } }",
        "fn f() { return ::base::a(); }",
        "fn f() -> impl Fn(base::T) -> ::log::T { &mut ::log::a }",
    ] {
        is_read_as_code(code);
    }
}

#[test]
fn what_is_read_through_a_use_in_a_macro_is_what_is_read_as_code() {
    for code in [
        "use base::b; § use b::c; use log::d; fn f() { d::e(b::g()) }",
        "use base::{b as c, T}; § fn f() -> c::A { T::new() } impl T { type E = log::E; fn g() { T::E() } }",
        "use log::E; § impl A for B { type F = E; fn f() { E::new() } } trait C { type G; fn f() { E::a() } }",
        "fn f() { use base::b; § b::c(); } fn g() { use log as b; b::c() }",
        "mod m { use base::b; § fn f() { b::c() } } mod n { use log as b; fn f() { b::c() } }",
        "#[cfg(unix)] use base::b as i; #[cfg(windows)] use log as i; § fn f() { i::c() }",
        "use base::b; use log::c; § fn f<b: c::A>() { b::d() } fn g() { c::B::e() }",
        "use crate::y; § fn f() { y::log::Mine::new() } fn g() { log::a() }",
        "use log::{log, E}; § fn f() { E::new() } fn g() { log::a() }",
    ] {
        is_read_as_code(code);
    }
}

/// `use a::a;` leaves the crate its name, and so does what only a test declares or what only names a type.
#[test]
fn a_crate_is_hidden_by_what_binds_its_name_and_by_nothing_else() {
    for (body, expected) in [
        ("use base::base;", &["base base as base"][..]),
        (
            "use base::{base, a}; base::T",
            &["base base as base", "base a as a", "base T"],
        ),
        (
            "use base::b as base; base::T",
            &["base::b * as base", "base::b T"],
        ),
        ("struct base::T { a: u8 } base::a()", &["base T", "base a"]),
        (
            "trait base::T; enum crate::y::S {} mod base::b {}",
            &["base T", "crate::y S", "base::b *"],
        ),
        ("#[cfg(test)] mod base {} base::a", &["base a"]),
        ("#[cfg(test)] struct base; base::a", &["base a"]),
        ("#[cfg(test)] use crate::y as base; base::a", &["base a"]),
        ("mod base {} base::a", &[]),
        (
            "use crate::y as base; base::S",
            &["crate::y * as base", "crate::y S"],
        ),
        // The same in another module of the body is in no way.
        ("mod m { struct base; } base::a", &["base a"]),
        (
            "mod m { use crate::y as base; } base::a",
            &["crate::y * as base", "base a"],
        ),
        ("struct base; mod m { base::a }", &["base a"]),
        // A parameter hides none, since how far its item goes is not told.
        ("fn f<base>() {} fn g() { base::a }", &["base a"]),
        ("fn f() -> A<base::T> { base::a }", &["base T", "base a"]),
        // Any `type` is one of the module.
        ("fn f() -> &mut impl A { type base = u8; base::a }", &[]),
        ("trait X = A; fn f() { type base = u8; base::a }", &[]),
        ("impl A for B { type base = u8; fn f() { base::a } }", &[]),
        // What a glob may bring in from the body is not known to the index.
        (
            "use crate::y::base; mod k { use super::*; base::a }",
            &["crate::y base as base"],
        ),
        ("struct base; mod k { use super::*; base::a }", &[]),
        (
            "mod q { pub mod base {} } mod k { use super::q::*; base::a }",
            &[],
        ),
        ("impl A for B { fn f() { type base = u8; } } base::a", &[]),
        ("trait A { } { type base = u8; } base::a", &[]),
    ] {
        holds(body, expected);
    }
}

#[test]
fn a_path_from_two_colons_is_read_where_one_starts() {
    for (body, expected) in [
        ("impl<T> ::base::T for S<T> {}", &["base T"][..]),
        ("struct R<'a>(&'a ::base::T);", &["base T"]),
        ("dyn for<'a> ::base::T<'a>", &["base T"]),
        ("if n > ::base::N {}", &["base N"]),
        ("a && b > ::base::N", &["base N"]),
        ("yield ::base::a;", &["base a"]),
        ("|a| -> ::base::T { a => ::base::a }", &["base T", "base a"]),
        // It goes on.
        ("Vec<T>::base::a a::<T>::base::a", &[]),
        // A word that is none of Rust's is taken for the start of the path.
        ("word ::base::a", &[]),
    ] {
        holds(body, expected);
    }
}

#[test]
fn an_import_whose_end_is_not_written_out_is_one_of_what_is() {
    for (text, expected) in [
        (
            "m! { @ use base::{a, T} }",
            &["base a as a", "base T as T"][..],
        ),
        (
            "m! { @ use base::{a, $x, b::$y, $(c),*}; }",
            &["base a as a", "base *", "base::b *", "base c as c"],
        ),
        (
            "macro_rules! m { ($x:ident) => { use $crate::y::log::{$x, Mine}; } }",
            &["crate::y::log *", "crate::y::log Mine as Mine"],
        ),
        (
            "macro_rules! m { ($x:ident) => { $crate::y::log::$x() } }",
            &["crate::y::log *"],
        ),
        // `y` holds a module in a file of its own, and `$x` may be that.
        ("macro_rules! m { ($x:ident) => { $crate::y::$x() } }", &[]),
        (
            "macro_rules! m { ($x:ident) => { use $crate::y::{$x, S}; } }",
            &["crate::y S as S"],
        ),
    ] {
        let mut seen = pulled(&read(text));
        let mut expected = expected.to_vec();
        seen.sort();
        expected.sort_unstable();
        assert_eq!(seen, expected, "{text}");
    }
}

#[test]
fn a_macro_called_by_its_path_reads_its_arguments_as_by_its_name() {
    for (body, expected) in [
        ("quote::quote! { use base::a; } serde::A", &["serde A"][..]),
        ("std::stringify!(base::a 3)", &["std stringify"]),
        (
            "std::cfg_select! { test => { base::a() } _ => { base::T } }",
            &["base T", "std cfg_select"],
        ),
    ] {
        let mut seen = pulled(&read(&format!("m! {{ @ {body} }}")));
        seen.sort();
        assert_eq!(seen, expected, "{body}");
    }
    let rules = "macro_rules! m { () => { quote::quote! { $crate::y::S } } }";
    assert_eq!(pulled(&read(rules)), Vec::<String>::new());
}

#[test]
fn an_arm_of_a_cfg_select_without_braces_is_test_code_where_it_asks_for_test() {
    for (select, expected) in [
        ("test => base::a(), _ => log::a()", &["log a"][..]),
        ("not(test) => log::a(), _ => base::a()", &["log a"]),
        (
            "test => base::a(b, |c, d| e), unix => log::a(), _ => log::b()",
            &["log a", "log b"],
        ),
        ("unix => base::a(), _ => log::a()", &["base a", "log a"]),
    ] {
        for text in [
            format!("fn f() {{ let x = cfg_select! {{ {select} }}; }}"),
            format!("m! {{ @ cfg_select! {{ {select} }} }}"),
        ] {
            let mut seen = pulled(&read(&text));
            seen.sort();
            assert_eq!(seen, expected, "{text}");
        }
    }
}

/// The tokens of an item or a body that a `$x` stands for are not there, and what follows is another item.
#[test]
fn an_attribute_on_a_fragment_ends_with_it() {
    for rules in [
        "($i:item) => { #[cfg(test)] $i pub fn f() { $crate::y::S } }",
        "($i:item) => { #[cfg(test)] $i fn f() { $crate::y::S } }",
        "($b:block) => { #[cfg(test)] fn a() $b pub fn f() { $crate::y::S } }",
        "($v:vis) => { #[cfg(test)] $v fn a() { $crate::y::a } fn f() { $crate::y::S } }",
        "($t:ty, $e:expr) => { S(#[cfg(test)] $t, $crate::y::S) }",
        "($a:expr, $b:expr) => { g(#[cfg(test)] $a < $b, $crate::y::S > $a) }",
        "($($a:ident: $t:ty),*) => { #[cfg(test)] fn a($($a: $t),*) {} fn f() { $crate::y::S } }",
        "($(#[$m:meta])*) => { #[cfg(test)] $(#[$m])* fn a() { $crate::y::a } fn f() { $crate::y::S } }",
        "($i:item) => { macro_rules! n { ($e:expr) => { #[cfg(test)] $i fn f() { $crate::y::S } } } }",
    ] {
        let facts = read(&format!("macro_rules! m {{ {rules} }}"));
        assert_eq!(pulled(&facts), ["crate::y S"], "{rules}");
    }
}

/// The name of one is no plain word where another macro makes it.
#[test]
fn a_macro_defined_by_another_is_read_as_a_definition() {
    for name in ["mx", "[<m x>]", "$n"] {
        for (arms, expected) in [
            ("() => { base::a }", &[][..]),
            ("(base::a) => { 1 }", &[]),
            ("() => { base::a $crate::y::S }", &["crate::y S"]),
        ] {
            holds(&format!("macro_rules! {name} {{ {arms} }}"), expected);
        }
    }
}

#[test]
fn two_colons_after_two_values_start_a_path() {
    for (body, expected) in [
        ("h(a < b, c > ::base::N)", &["base N"][..]),
        ("h(a, c > ::base::N)", &["base N"]),
        ("a::<b, c>::base::N", &[]),
        ("A<B>::base::N", &[]),
        ("<T as $crate::y::A>::f", &["crate::y A A::f"]),
        ("<T as crate::y::A>::f", &["crate::y A A::f"]),
        ("a() as base::T > ::log::N", &["base T", "log N"]),
    ] {
        holds(body, expected);
    }
}

/// A type of more than `most` tokens, with `path` within its innermost `<…>`.
fn type_of(most: usize, path: &str) -> String {
    let mut out = format!("HashMap<String, {path}>");
    for _ in 0..most / 5 {
        out = format!("Pad<u8, {out}>");
    }
    out
}

/// The type is one with a comma in its `<…>`, which the parser can take for two comparisons where the type is
/// cut, or where a syntax of the macro's own follows it.
#[test]
fn an_attribute_on_a_type_with_a_comma_in_it_ends_after_the_type() {
    let callback = |path: &str| {
        format!(
            "HashMap<String, Box<dyn Fn(&str) -> Result<{path}, Box<dyn std::error::Error + Send + Sync>> \
             + Send + Sync>>"
        )
    };
    let shifted = |path: &str| format!("HashMap<<T as A<{path}>>::B, {path}>");
    let types: [&dyn Fn(&str) -> String; 7] = [
        &|path| type_of(0, path),
        &|path| type_of(32, path),
        &|path| type_of(256, path),
        &|path| format!("HashMap<&&{path}, {path}>"),
        &|path| format!("Triple<K, V, {path}>"),
        &callback,
        &shifted,
    ];
    for body in [
        // As code would have it.
        "pub struct R { § fakes: TYPE, #[pin] live: NEXT }",
        "if #[cfg(unix)] { pub struct R { § fakes: TYPE, live: NEXT } }",
        "if #[cfg(unix)] { fn f(§ fakes: TYPE, live: NEXT) {} }",
        "@ pub struct R(§ TYPE, NEXT);",
        // In a syntax of the macro's own.
        "§ a: TYPE = x(), b: NEXT = 1",
        "struct C { § a: TYPE = HashMap::new(), b: NEXT = 1, }",
        "§ A => TYPE, B => NEXT",
        "§ A: TYPE; B: NEXT;",
        "§ a: TYPE => y, b: NEXT => z",
        "§ a: TYPE name, b: NEXT name",
        "§ A => TYPE name, B => NEXT name",
        "§ a = TYPE, b = NEXT",
        "§ TYPE -> f, NEXT -> g",
        "§ a: TYPE -> f, b: NEXT -> g",
        "§ a = TYPE -> f, b = NEXT -> g",
    ] {
        for of in types {
            let one = |attribute: &str| {
                let body = body
                    .replace('§', attribute)
                    .replace("TYPE", &of("base::T"))
                    .replace("NEXT", "log::T");
                (pulled(&read(&format!("m! {{ {body} }}"))), body)
            };
            let (gated, text) = one("#[cfg(test)]");
            assert_eq!(gated, ["log T"], "{text}");
            let (all, text) = one("");
            assert!(all.iter().any(|one| one == "base T"), "{text}");
        }
    }
}

/// As code the second is read. As tokens each can be the end of a type too, so it is in doubt.
#[test]
fn of_two_values_the_second_is_in_doubt_where_a_type_can_go_on() {
    for (after, expected) in [
        ("d", &["log a"][..]),
        ("-d", &["log a"]),
        ("{ d }", &[]),
        ("::std::f64::MAX", &[]),
        ("<T>::N", &[]),
        ("|d| e", &[]),
        ("'d: { 1 }", &[]),
    ] {
        let body = format!("m! {{ @ g(#[cfg(test)] a < b, log::a() > {after}) }}");
        let found = pulled(&read(&body));
        assert_eq!(found, expected, "{body}");
    }
}

/// What has a bound in its `<…>` reads as a field. Right after the first `,` it is taken for one, and later on
/// only where a value is before the `>`.
#[test]
fn a_bound_in_a_type_is_taken_for_a_field_right_after_the_first_comma() {
    let (read_too, unread) = (&["log T"][..], &[][..]);
    for (body, expected) in [
        (
            "get: get<K, V, Q: log::T>(&self) -> V, len: len(&self) -> usize",
            unread,
        ),
        ("get: get<K, V, Q: log::T>(&self), len: len(&self)", unread),
        ("a: A<K, V, I: log::T> \"b\", c: u8 \"d\"", unread),
        ("a: A<K, V, I: log::T> \"b\"", unread),
        ("a: A<K, V, I: log::T> b, c: u8", unread),
        ("a: A<K, V, I: B + log::T> b, c: u8", unread),
        ("a: A<K, #[x] I: log::T> b, c: u8 d", unread),
        ("a: A<K, I: base::T> b, c: log::T d", &["base T", "log T"]),
        // Test code that is read.
        (
            "get: get<K, Q: log::T>(&self) -> V, len: len(&self) -> usize",
            read_too,
        ),
        ("a: A<K, I: log::T> b, c: u8 d", read_too),
        ("a: A<K, V, F: Fn(log::T)> b, c: u8", read_too),
        ("a: A<K, V, F: Fn(log::T)> b, c: u8 d", unread),
    ] {
        let body = format!("m! {{ @ #[cfg(test)] {body} }}");
        assert_eq!(pulled(&read(&body)), expected, "{body}");
    }
}

/// A field with its name right after the `,` is one whatever comes later. After a name alone or an attribute the
/// parser has to take all that follows.
#[test]
fn a_field_after_one_that_compares_is_read() {
    let many = |one: &str, times: usize| one.repeat(times);
    let (found, unread) = (&["log a"][..], &[][..]);
    for (body, expected) in [
        ("d: log::a() > f, c d".to_owned(), found),
        ("d: log::a() > f; c: 1".to_owned(), found),
        ("d: log::a() > f, p { }".to_owned(), found),
        ("pub d: bool = log::a() > f, c: bool = d".to_owned(), found),
        (format!("d: log::a() > z {}", many("+ z ", 124)), found),
        (format!("d: log::a() > z {}", many("+ z ", 500)), found),
        (format!("{} d: log::a() > z", many("b: 1, ", 62)), found),
        (format!("{} d: log::a() > z", many("b: 1, ", 100)), found),
        ("d, e: log::a() > f, g".to_owned(), found),
        ("d, e: log::a() > f, ..g".to_owned(), found),
        ("d, e: 1, f: log::a()[0] > g, h: i".to_owned(), found),
        // In doubt.
        ("d, e: log::a() > f, g h".to_owned(), unread),
        ("d, e: log::a > f".to_owned(), unread),
        (format!("d, e: log::a() > z {}", many("+ z ", 124)), unread),
    ] {
        let body = format!("m! {{ @ S {{ #[cfg(test)] a: b < c, {body} }} }}");
        assert_eq!(pulled(&read(&body)), expected, "{body}");
    }
}

/// A `$x` may be the name of a field, as it is where the macro is expanded.
#[test]
fn a_fragment_beside_a_field_does_not_hide_it() {
    for (pattern, rest) in [
        ("$b:ident", "b, c: PATH"),
        ("$b:ident", "$b, c: PATH"),
        ("$b:ident", "$b: PATH"),
        ("$($b:ident),*", "$($b,)* c: PATH"),
        ("$q:block", "b: PATH, c: if e $q else $q"),
        ("$l:lifetime", "b: PATH, c: $l: loop { break $l 1 }"),
        ("$o:tt", "b: PATH, c: 1 $o 2"),
        ("$($p:ident)::+", "b: PATH, c: $($p)::+"),
        ("$($p:expr),+", "b: PATH, c: $($p)&&+"),
        ("$($k:ident: $v:expr),+", "b: PATH, $($k: $v),+, d: 1"),
        (
            "$($k:ident: $v:expr),+",
            "b: PATH, $($k: $v),+, ..Default::default()",
        ),
        ("$v:expr", "b: PATH, c: $v"),
    ] {
        for a in ["x < y", "1"] {
            let rest = rest.replace("PATH", "$crate::y::a() > z");
            let body = format!("S {{ #[cfg(test)] a: {a}, {rest} }}");
            let text = format!("macro_rules! m {{ ({pattern}) => {{ {body} }} }}");
            assert_eq!(pulled(&read(&text)), ["crate::y a"], "{text}");
        }
    }
}

/// Each row is code of the file, the body of a macro in a function after it, and what the body imports. What is read
/// is what the same code outside the macro is.
#[test]
fn a_path_through_a_name_that_a_use_binds_is_read_as_in_code() {
    for (above, body, expected) in [
        (
            "use std::time;",
            "time::SystemTime::now()",
            &["std time time::SystemTime::now"][..],
        ),
        (
            "use std::{fs as files};",
            "files::read(x)",
            &["std fs fs::read"],
        ),
        ("use base::b::{self as c};", "c::c()", &["base::b c"]),
        ("use base::b::{self};", "b::c()", &["base::b c"]),
        ("extern crate base as c;", "c::T", &["base T"]),
        ("extern crate self as me;", "me::y::S", &["crate::y S"]),
        // Another file than the `use` is of.
        ("use crate::y;", "y::log::Mine", &["crate::y::log Mine"]),
        (
            "use crate::y as z; use z::log as w;",
            "w::Mine",
            &["crate::y::log Mine"],
        ),
        // A type, a trait or an enum.
        ("use crate::y::S;", "S::new()", &["crate::y S S::new"]),
        (
            "use serde::Serialize;",
            "<A as Serialize>::f()",
            &["serde Serialize Serialize::f"],
        ),
        (
            "use serde::Serialize;",
            "Serialize::f()",
            &["serde Serialize Serialize::f"],
        ),
        // Each that a `cfg` picks between.
        (
            "#[cfg(unix)] use base::b as i; #[cfg(windows)] use crate::y as i;",
            "i::f()",
            &["base::b f", "crate::y f"],
        ),
        ("#[cfg(test)] use base::b;", "b::c()", &[]),
        ("use base::b as _;", "b::c()", &[]),
        // What is nearer, or has the name too.
        ("use std::time; struct time;", "time::A", &[]),
        ("use base::b; mod b { pub fn c() {} }", "b::c()", &[]),
        ("use base::b; fn b() {}", "b::c()", &["base::b c"]),
        // By something else than a `use`, in code only the first is an import.
        ("struct Own;", "Own::f()", &[]),
        // A `use` of a module that is not there loses nothing.
        ("use gone::b;", "b::c()", &[]),
        // The name of a crate is the one the `use` binds.
        ("use base::b as log;", "log::c()", &["base::b c"]),
        (
            "use std::alloc; extern crate alloc as a;",
            "alloc::dealloc()",
            &["std alloc alloc::dealloc"],
        ),
    ] {
        let of = |text: &str| {
            let (mut all, before) = (pulled(&read(text)), pulled(&read(above)));
            all.retain(|one| !before.contains(one));
            all.sort();
            all
        };
        let wrapped = format!("{above} fn f() {{ m! {{ @ {body} }} }}");
        assert_eq!(of(&wrapped), expected, "{wrapped}");
        assert_eq!(
            of(&format!("{above} fn f() {{ {body}; }}")),
            expected,
            "{above} {body}"
        );
        assert_eq!(
            of(&format!("{above} m! {{ @ {body} }}")),
            expected,
            "{above} {body}"
        );
        // A module and a macro's expansion see none of it, and the lost imports are those of the file above.
        for hidden in [
            format!("{above} mod n {{ m! {{ @ {body} }} }}"),
            format!("{above} macro_rules! n {{ () => {{ {body} }} }}"),
        ] {
            let crates = ["log::", "alloc::"].iter().any(|one| body.starts_with(one));
            if !crates || hidden.contains("macro_rules") {
                assert_eq!(of(&hidden), Vec::<String>::new(), "{hidden}");
            }
        }
        let lost = |text: &str| read(text).limits.iter().filter(|one| one.lost_path).count();
        assert_eq!(lost(&wrapped), lost(above), "{wrapped}");
    }
}

/// What the text is an import of, in any order, and that no import is lost.
#[track_caller]
fn same(text: &str, expected: &[&str]) {
    let facts = read(text);
    let (mut seen, mut expected) = (pulled(&facts), expected.to_vec());
    seen.sort();
    expected.sort_unstable();
    assert_eq!(seen, expected, "{text}");
    assert!(facts.limits.iter().all(|one| !one.lost_path), "{text}");
}

#[test]
fn the_nearest_scope_around_a_macro_gives_the_name() {
    for (text, expected) in [
        // Before the macro or after it, and in a block around it.
        (
            "fn f() { m! { @ b::c } use base::b; }",
            &["base::b * as b", "base::b c"][..],
        ),
        (
            "fn f() { use base::b; { m! { @ b::c } } }",
            &["base::b * as b", "base::b c"],
        ),
        (
            "fn f() { { use base::b; } m! { @ b::c } }",
            &["base::b * as b"],
        ),
        (
            "use base::b; fn f() { use crate::y as b; m! { @ b::S } }",
            &["base::b * as b", "crate::y * as b", "crate::y S"],
        ),
        (
            "mod n { use base::b; fn f() { m! { @ b::c } } }",
            &["base::b * as b", "base::b c"],
        ),
        // What hides a `use` further out. A `let` does not.
        (
            "use base::b; fn f() { struct b; m! { @ b::c } }",
            &["base::b * as b"],
        ),
        (
            "use base::b; fn f<b>() { m! { @ b::c } }",
            &["base::b * as b"],
        ),
        (
            "use base::b; fn f() { let b = 1; m! { @ b::c } }",
            &["base::b * as b", "base::b c"],
        ),
        // A module of the file, and what only a glob brings, are not read.
        ("use crate::y::*; m! { @ S::c }", &["crate::y * glob"]),
        // In a file that is test code as a whole a `use` binds, save one that is gated by itself.
        (
            "#![cfg(test)] use base::b; m! { @ b::c }",
            &["base::b * as b", "base::b c"],
        ),
        ("#![cfg(test)] #[cfg(test)] use base::b; m! { @ b::c }", &[]),
        // No import of inline test code is read, in a macro or out of it.
        ("#[cfg(test)] mod t { use base::b; m! { @ b::c } }", &[]),
        ("#[cfg(test)] mod t { use base::b; fn f() { b::c } }", &[]),
    ] {
        same(text, expected);
    }
    let through_a_module = pulled(&read("mod b; m! { @ b::c }"));
    assert_eq!(through_a_module, Vec::<String>::new());
}

#[test]
fn a_use_in_a_body_gives_the_name_to_its_group() {
    for (body, expected) in [
        (
            "{ use base::b; b::c (b::d) }",
            &["base::b * as b", "base::b c", "base::b d"][..],
        ),
        ("{ b::c use base::b; }", &["base::b c", "base::b * as b"]),
        (
            "use base::b; use b::c;",
            &["base::b * as b", "base::b c as c"],
        ),
        (
            "mod m { use base::b; fn f() { b::c } self::b::d }",
            &["base::b * as b", "base::b c", "base::b d"],
        ),
        ("extern crate self as me; me::y::S", &["crate::y S"]),
        // Its braces may be a block or an arm, so whether what is beside it sees it is not known.
        ("{ use base::b; } b::c", &["base::b * as b"]),
        ("{ use base::b as log; } log::c", &["base::b * as log"]),
        ("{ use log::log; } log::c", &["log log as log", "log c"]),
        // No module sees into another.
        ("use base::b; mod m { b::c }", &["base::b * as b"]),
        // The nearest.
        (
            "use base::b; { use crate::y as b; b::S }",
            &["base::b * as b", "crate::y * as b", "crate::y S"],
        ),
        ("use base::b; fn f<b>() { b::c }", &["base::b * as b"]),
        (
            "fn f<b>() { use base::b; b::c }",
            &["base::b * as b", "base::b c"],
        ),
        ("use base::b; { struct b; } b::c", &["base::b * as b"]),
        // A parameter puts a bound name in doubt beside its item too, and a crate's name nowhere.
        (
            "use base::T; struct W<T>(T); fn f() { T::new() }",
            &["base T as T"],
        ),
        (
            "use log::log; fn f<log>() { log::c }",
            &["log log as log", "log c"],
        ),
        // A glob that gives the name too, in the group of the path or beside it.
        (
            "use base::b as S; { use crate::y::*; S::c }",
            &["base::b * as S", "crate::y * glob"],
        ),
        (
            "use base::b as S; { use crate::y::*; } S::c",
            &["base::b * as S", "crate::y * glob"],
        ),
        // A crate's name it gives to its own group, and puts in doubt beside that.
        (
            "{ use crate::y::*; log::Mine }",
            &["crate::y * glob", "crate::y::log Mine"],
        ),
        ("{ use crate::y::*; } log::Mine", &["crate::y * glob"]),
        // One that does not, and one beside the `use`.
        (
            "use base::b; { use crate::y::*; b::c }",
            &["base::b * as b", "crate::y * glob", "base::b c"],
        ),
        (
            "use base::b as S; use crate::y::*; S::c",
            &["base::b * as S", "crate::y * glob", "base::b c"],
        ),
        // What leads through a name that the body declares is no more known than the name.
        (
            "mod key { } use base::key; use key::Key; Key::new",
            &["base key as key"],
        ),
        ("mod log { } use log::a; use a::b; a::c b::d", &[]),
        (
            "mod log { } use ::log::a; a::c",
            &["log a as a", "log a a::c"],
        ),
        (
            "mod m { mod log { } } use log::a; a::c",
            &["log a as a", "log a a::c"],
        ),
        ("#[cfg(test)] use base::b; b::c", &[]),
        // Each that a `cfg` picks between.
        (
            "#[cfg(unix)] pub(crate) use base::b; #[cfg(windows)] use crate::y as b; b::S",
            &[
                "base::b * as b",
                "crate::y * as b",
                "base::b S",
                "crate::y S",
            ],
        ),
        // #437: a name that a `use` binds comes before the crate.
        (
            "use alloc::alloc; alloc::dealloc",
            &["alloc alloc as alloc", "alloc alloc alloc::dealloc"],
        ),
        (
            "use base::b; b::{c, d} b::#x",
            &["base::b * as b", "base::b c", "base::b d", "base::b *"],
        ),
        // No function is below the part that is written.
        (
            "use alloc::alloc::alloc; alloc::#x",
            &["alloc alloc alloc::alloc", "alloc *"],
        ),
    ] {
        same(&format!("m! {{ @ {body} }}"), expected);
    }
    let arms = "cfg_select! { unix => { use base::b; b::c } _ => { use crate::y as b; b::S } }";
    let expected = [
        "base::b * as b",
        "base::b c",
        "crate::y * as b",
        "crate::y S",
    ];
    same(arms, &expected);
}

/// What is in this crate and not written out may be in the file of a module below.
#[test]
fn an_open_path_through_a_use_is_read_as_far_as_it_is_sure() {
    for (body, expected) in [
        ("y::#x", &["crate::y * as y"][..]),
        ("y::log::#x", &["crate::y * as y", "crate::y::log *"]),
        (
            "y::{S, log::Mine}",
            &["crate::y * as y", "crate::y S", "crate::y::log Mine"],
        ),
    ] {
        same(&format!("use crate::y; m! {{ @ {body} }}"), expected);
    }
}

/// Past the bounds nothing is read, and below them all is.
#[test]
fn names_that_very_many_uses_bind_are_read_as_far_as_it_is_sure() {
    let found = |text: &str| {
        let all = pulled(&read(text)).into_iter();
        all.filter(|one| one.ends_with("end")).count()
    };
    let many = |count: usize| {
        let one = |at: usize| format!("#[cfg(a{at})] use crate::y::m{at} as b;");
        format!(
            "m! {{ @ {} b::end }}",
            (0..count).map(one).collect::<String>()
        )
    };
    assert_eq!((found(&many(32)), found(&many(33))), (32, 0));
    // Those of the file count as well, and one that is gone through twice counts twice.
    let of_the_file = |count: usize| {
        let one = |at: usize| format!("#[cfg(a{at})] use crate::y::m{at} as b;");
        let uses = (0..count).map(one).collect::<String>();
        format!("{uses} m! {{ @ b::end }}")
    };
    assert_eq!((found(&of_the_file(32)), found(&of_the_file(33))), (32, 0));
    let chain = |links: usize| {
        let one = |at: usize| {
            let next = at + 1;
            format!("#[cfg(a)] use n{next}::p as n{at}; #[cfg(b)] use n{next}::q as n{at};")
        };
        let uses = (0..links).map(one).collect::<String>();
        format!("m! {{ @ use crate::y as n{links}; {uses} n0::end }}")
    };
    assert_eq!((found(&chain(1)), found(&chain(200))), (2, 0));
    let deep = |count: usize, path: &str| {
        let open = "{ use base::b; ".repeat(count);
        format!("m! {{ @ {open} {path}::end {} }}", "}".repeat(count))
    };
    assert_eq!((found(&deep(64, "b")), found(&deep(65, "b"))), (1, 0));
    // What starts at a crate is read at any depth.
    for path in ["base", "::base", "crate::y"] {
        assert_eq!(found(&deep(65, path)), 1, "{path}");
    }
}
