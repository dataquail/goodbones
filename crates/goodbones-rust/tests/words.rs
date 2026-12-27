//! What a file says in words (ADR 7): its `unsafe`s and `async`s, its attributes, and the paths in the
//! pattern of a `matches!`.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::{MemberSubject, SourceFacts};
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;
use proc_macro2::{TokenStream, TokenTree};

const FILE: &str = "src/lib.rs";

fn read(text: &str) -> SourceFacts {
    let manifest = "[package]\nname = \"app\"\n\n[dependencies]\nother = \"1\"\n";
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[("Cargo.toml", manifest), (FILE, text)],
    );
    let read = rust_language(&fs).extractor().read(FILE, text);
    assert!(!read.unparsed, "{text}");
    read.facts
}

/// `name kind`, and `test` for one in test code.
fn words(text: &str, subject: MemberSubject) -> Vec<String> {
    let facts = read(text);
    assert!(facts.member_sites.iter().all(|one| one.subject != subject));
    let of_subject = facts.sites.iter().filter(|one| one.subject == subject);
    of_subject
        .map(|one| {
            let kind = one.kind.map_or("-", |kind| kind.as_str());
            let test = if one.test { " test" } else { "" };
            format!("{} {kind}{test}", one.name)
        })
        .collect()
}

fn unsafe_tokens(tokens: TokenStream) -> usize {
    let count = |token| match token {
        TokenTree::Ident(ident) => usize::from(ident == "unsafe"),
        TokenTree::Group(group) => unsafe_tokens(group.stream()),
        TokenTree::Punct(_) | TokenTree::Literal(_) => 0,
    };
    tokens.into_iter().map(count).sum()
}

const KEYWORDS: &[(&str, &[&str])] = &[
    ("fn f() { unsafe {} }", &["unsafe block"]),
    ("unsafe fn f() {}", &["unsafe function"]),
    ("trait T { unsafe fn f(); }", &["unsafe function"]),
    ("impl T for S { unsafe fn f() {} }", &["unsafe function"]),
    ("unsafe trait T {}", &["unsafe trait"]),
    ("unsafe impl T for S {}", &["unsafe impl"]),
    ("unsafe extern \"C\" {}", &["unsafe extern"]),
    (
        "unsafe extern \"C\" { unsafe fn f(); }",
        &["unsafe extern", "unsafe function"],
    ),
    ("type F = unsafe fn();", &["unsafe type"]),
    ("fn f(g: unsafe extern \"C\" fn()) {}", &["unsafe type"]),
    ("#[unsafe(no_mangle)] fn f() {}", &["unsafe attribute"]),
    (
        "#[cfg_attr(unix, unsafe(no_mangle))] fn f() {}",
        &["unsafe attribute"],
    ),
    ("#[doc = m!(unsafe)] fn f() {}", &["unsafe attribute"]),
    (
        "macro_rules! m { (unsafe) => { unsafe {} } }",
        &["unsafe macro", "unsafe macro"],
    ),
    // Once, whether or not the arguments parse.
    (
        "fn f() { m!(unsafe { 1 }, #[a] unsafe { 2 }); }",
        &["unsafe macro", "unsafe macro"],
    ),
    ("m! { a => unsafe }", &["unsafe macro"]),
    ("fn f() { m!(n!(unsafe {})); }", &["unsafe macro"]),
    ("fn f() { m!(1); unsafe {} }", &["unsafe block"]),
    (
        "fn f() { matches!(x, _ if unsafe { g() }); }",
        &["unsafe macro"],
    ),
    ("include!(unsafe);", &["unsafe macro"]),
    // No kind of the list is one of these.
    ("unsafe mod m {}", &["unsafe -"]),
    ("unsafe mod m;", &["unsafe -"]),
    ("extern \"C\" { unsafe static S: u8; }", &["unsafe -"]),
    ("#[cfg(test)] unsafe mod m;", &["unsafe - test"]),
    (
        "#[cfg(test)] mod t { fn f() { unsafe {} m!(unsafe); } }",
        &["unsafe block test", "unsafe macro test"],
    ),
    (
        "impl S { #[cfg(test)] unsafe fn f() {} }",
        &["unsafe function test"],
    ),
    ("#[cfg(not(test))] unsafe fn f() {}", &["unsafe function"]),
    ("/// unsafe\nconst S: &str = \"unsafe\";", &[]),
    ("fn f(r#unsafe: u8) {}", &[]),
    ("async fn f() {}", &["async function"]),
    ("trait T { async fn f(); }", &["async function"]),
    ("impl S { async fn f() {} }", &["async function"]),
    ("fn f() { fn g() { async fn h() {} } }", &["async function"]),
    (
        "fn f() { async {}; async move {}; }",
        &["async block", "async block"],
    ),
    ("fn f() { async || 1; }", &["async closure"]),
    (
        "async unsafe fn f() {}",
        &["async function", "unsafe function"],
    ),
    (
        "#[cfg(test)] mod t { async fn f() {} }",
        &["async function test"],
    ),
    (
        "#[cfg_attr(test, unsafe(no_mangle))] fn f() {}",
        &["unsafe attribute test"],
    ),
    (
        "#[cfg_attr(unix, cfg_attr(all(test, true), unsafe(no_mangle)), a(unsafe))] fn f() {}",
        &["unsafe attribute test", "unsafe attribute"],
    ),
    // syn keeps these as they are written.
    (
        "impl const T for S { async fn k() {} }",
        &["async function"],
    ),
    (
        "impl const T for S { async unsafe fn k() {} }",
        &["unsafe -", "async function"],
    ),
    (
        "impl const T for S { fn k() { async {}; async move |a| a; m!(async {}); } }",
        &["async block", "async closure"],
    ),
    (
        "unsafe extern \"C\" { #[cfg(test)] unsafe static S: u8; safe fn z(); }",
        &["unsafe extern", "unsafe - test"],
    ),
    (
        "#[cfg(any())] #[foo = unsafe { 1 }] fn a() {}",
        &["unsafe attribute"],
    ),
    (
        "#[cfg_attr(unix, foo = unsafe { 1 })] fn a() {}",
        &["unsafe attribute"],
    ),
    (
        "#[foo = { m!(unsafe {}); unsafe fn g() {} }] fn a() {}",
        &["unsafe attribute", "unsafe attribute"],
    ),
    (
        "#[cfg_attr(false, unsafe(no_mangle))] fn a() {}",
        &["unsafe attribute"],
    ),
    // omni's own reading of `async` does not enter a macro.
    ("macro_rules! m { () => { async fn f() {} } }", &[]),
    ("fn f() { vec![{ async fn g() {} }]; }", &[]),
];

#[test]
fn a_keyword_has_the_kind_of_what_it_is_of() {
    for (text, expected) in KEYWORDS {
        assert_eq!(words(text, MemberSubject::Keywords), *expected, "{text}");
    }
}

/// The syntax tree is read by kinds and the tokens by none, so that a place nobody thought of shows.
#[test]
fn every_unsafe_among_the_tokens_is_read_once() {
    for (text, _) in KEYWORDS {
        let read = words(text, MemberSubject::Keywords);
        let read = read.iter().filter(|one| one.starts_with("unsafe"));
        assert_eq!(read.count(), unsafe_tokens(text.parse().unwrap()), "{text}");
    }
}

#[test]
fn an_attribute_goes_by_its_path_wherever_it_is() {
    for (text, expected) in [
        ("#![allow(x)]", &["allow inner"][..]),
        ("mod m { #![allow(x)] }", &["allow inner"]),
        ("//! a\n\n/// b\nfn f() {}", &["doc inner", "doc outer"]),
        (
            "#[tracing::instrument(skip_all)] fn f() {}",
            &["tracing::instrument outer"],
        ),
        (
            "#[::tracing::instrument] fn f() {}",
            &["tracing::instrument outer"],
        ),
        ("#[r#doc = \"x\"] fn f() {}", &["doc outer"]),
        ("#[a] use std::fmt;", &["a outer"]),
        ("#[a] extern crate std;", &["a outer"]),
        ("#[a] macro_rules! m { () => {} }", &["a outer"]),
        ("#[a] m! {}", &["a outer"]),
        ("#[a] mod m;", &["a outer"]),
        ("struct S { #[a] b: u8 }", &["a outer"]),
        ("enum E { #[a] B }", &["a outer"]),
        ("fn f(#[a] b: u8) {}", &["a outer"]),
        ("fn f<#[a] T>() {}", &["a outer"]),
        (
            "impl S { #[a] fn f(#[b] &self) {} }",
            &["a outer", "b outer"],
        ),
        ("extern \"C\" { #[a] fn f(); }", &["a outer"]),
        (
            "fn f() { #[a] let b = 1; #[c] g(); }",
            &["a outer", "c outer"],
        ),
        ("fn f() { match b { #[a] _ => {} } }", &["a outer"]),
        ("fn f() { vec![#[a] { 1 }]; }", &["a outer"]),
        (
            "#[unsafe(no_mangle)] fn f() {}",
            &["unsafe outer", "no_mangle outer"],
        ),
        (
            "#[cfg_attr(unix, allow(x), cfg_attr(b, c::d))] fn f() {}",
            &[
                "cfg_attr outer",
                "allow outer",
                "cfg_attr outer",
                "c::d outer",
            ],
        ),
        (
            "#[cfg_attr(test, derive(Debug))] struct S;",
            &["cfg_attr outer", "derive outer test"],
        ),
        (
            "#[cfg_attr(unix, unsafe(no_mangle))] fn f() {}",
            &["cfg_attr outer", "unsafe outer", "no_mangle outer"],
        ),
        (
            "#[cfg(test)] #[a] struct S;",
            &["cfg outer test", "a outer test"],
        ),
        (
            "#[cfg(test)] #[a] mod m;",
            &["cfg outer test", "a outer test"],
        ),
        (
            "struct S { #[cfg(test)] #[a] b: u8 }",
            &["cfg outer test", "a outer test"],
        ),
        (
            "#[cfg(any(test, unix))] #[a] struct S;",
            &["cfg outer", "a outer"],
        ),
    ] {
        assert_eq!(words(text, MemberSubject::Attributes), expected, "{text}");
    }
}

const AMONG_TOKENS: &[(&str, &[&str])] = &[
    // No attribute applies in the pattern of a macro.
    (
        "macro_rules! lint { (#[allow($l:ident)] $i:item) => { $i } }",
        &[],
    ),
    (
        "macro_rules! m { (#![a]) => { #[b] fn f() {} }; (#[c] => $x:tt) => ( #[d] fn g() {} ) }",
        &["b outer", "d outer"],
    ),
    (
        "macro_rules! m { () => { macro_rules! n { (#[a]) => { #[b] fn f() {} } } #[c] fn g() {} } }",
        &["b outer", "c outer"],
    ),
    ("pub macro m { (#[a]) => { #[b] fn f() {} } }", &["b outer"]),
    ("pub macro m(#[a] $x:tt) { #[b] fn f() {} }", &["b outer"]),
    ("css! { #[id] {} }", &["id outer"]),
    ("m! { #![allow(x)] fn q() {} }", &["allow inner"]),
    (
        "macro_rules! m { () => { mod x { #![allow(x)] #[a::b] fn f() {} } } }",
        &["allow inner", "a::b outer"],
    ),
    (
        "macro_rules! m { ($(#[$a:meta])*) => { $(#[$a])* #[doc = $b] struct S; } }",
        &["doc outer"],
    ),
    ("fn f() { m!(x => #[a] y); }", &["a outer"]),
    (
        "fn f() { m!(#[a] x, n!(#[b] y => z)); }",
        &["a outer", "b outer"],
    ),
    (
        "#[cfg(test)] m! { #[a] => }",
        &["cfg outer test", "a outer test"],
    ),
    ("fn f() { m!(a # [1], # b); }", &[]),
    (
        "unsafe extern \"C\" { #[allow(unused)] pub safe fn z(); }",
        &["allow outer"],
    ),
    (
        "unsafe extern \"C\" { #[cfg(test)] #[a] pub safe static Z: u8; }",
        &["cfg outer test", "a outer test"],
    ),
    ("impl const T for S { #[a] fn k() {} }", &["a outer"]),
];

#[test]
fn an_attribute_among_tokens_is_read_as_one_in_the_syntax_tree() {
    for (text, expected) in AMONG_TOKENS {
        assert_eq!(words(text, MemberSubject::Attributes), *expected, "{text}");
    }
}

#[test]
fn what_a_cfg_attr_applies_is_read_whatever_it_asks() {
    for (asked, test) in [
        ("true", ""),
        ("any(true, unix)", ""),
        ("any(test, false)", " test"),
        ("all(test, true)", " test"),
        ("a b", ""),
    ] {
        for (text, kind) in [
            (format!("#![cfg_attr({asked}, allow(x))]"), "inner"),
            (
                format!("mod q {{ #![cfg_attr({asked}, allow(x))] }}"),
                "inner",
            ),
            (
                format!("#[cfg_attr({asked}, allow(x))] fn f() {{}}"),
                "outer",
            ),
        ] {
            let expected = [format!("cfg_attr {kind}"), format!("allow {kind}{test}")];
            assert_eq!(words(&text, MemberSubject::Attributes), expected, "{text}");
        }
    }
    // One that cannot be read hides no other.
    assert_eq!(
        words(
            "#[cfg_attr(unix, a b, c::d)] fn f() {}",
            MemberSubject::Attributes
        ),
        ["cfg_attr outer", "a outer", "c::d outer"]
    );
}

#[test]
fn what_cannot_be_read_is_a_limit() {
    let limits = |text: &str| -> Vec<String> {
        read(text)
            .limits
            .into_iter()
            .map(|one| one.reason)
            .collect()
    };
    for text in [
        "#[cfg_attr(a b, allow(x))] fn f() {}",
        "struct S { #[cfg_attr(unix, a b)] c: u8 }",
        "#[cfg_attr()] fn f() {}",
    ] {
        let found = limits(text);
        assert!(
            found.iter().any(|one| one.contains("do not parse")),
            "{text}: {found:?}"
        );
    }
    for text in [
        "#[cfg_attr(true, allow(x))] fn f() {}",
        "#[cfg_attr(any(true, unix), allow(x))] fn f() {}",
    ] {
        assert_eq!(limits(text), Vec::<String>::new(), "{text}");
    }
    for text in [
        "impl const T for S {}",
        "unsafe extern \"C\" { safe fn z(); }",
    ] {
        let found = limits(text);
        assert!(
            found
                .iter()
                .any(|one| one.contains("newer than the parser")),
            "{text}: {found:?}"
        );
    }
}

#[test]
fn the_path_that_a_cfg_attr_applies_is_an_edge_whatever_it_asks() {
    for asked in ["true", "any(true, unix)", "unix"] {
        let text = format!("#[cfg_attr({asked}, other::A)] fn f() {{}}");
        assert_eq!(symbols(&text), ["A"], "{text}");
    }
}

/// An attribute on a `use` is a name, and its path no edge, as before (ADR 7).
#[test]
fn an_attribute_on_a_use_makes_no_edge() {
    assert_eq!(read("#[other::a] use std::fmt;").specifiers, ["std"]);
}

fn symbols(text: &str) -> Vec<String> {
    let facts = read(text);
    assert!(
        facts
            .limits
            .iter()
            .all(|one| !one.reason.contains("matches!"))
    );
    let bound = facts.bindings.get("other").into_iter().flatten();
    bound.map(|one| one.symbol.clone()).collect()
}

#[test]
fn the_paths_of_a_matches_pattern_are_edges() {
    for pattern in [
        "other::A",
        "other::A(_)",
        "other::A { .. }",
        "other::A | _",
        // None of these is an expression.
        "| other::A",
        "b @ other::A",
        "other::A(ref b)",
        "other::A if true",
        "Some(ref b) if *b == other::A",
        "1 if other::A,",
        "other::A(b @ 1..=9) if b > 2",
    ] {
        for call in ["matches!", "std::matches!"] {
            let text = format!("fn f() {{ {call}(x, {pattern}); }}");
            assert_eq!(symbols(&text), ["A"], "{text}");
        }
    }
    assert_eq!(
        symbols("fn f() { matches!(other::A, other::B(ref b) if other::C); }"),
        ["A", "B", "C"]
    );
}

#[test]
fn a_matches_that_is_another_macro_stays_a_limit() {
    for text in [
        "fn f() { mine::matches!(x, | other::A); }",
        "fn f() { matches!(x => other::A); }",
        "fn f() { matches!(x, | other::A, \"why\"); }",
    ] {
        let facts = read(text);
        assert!(facts.bindings.is_empty(), "{text}");
        let mut limits = facts.limits.iter();
        assert!(
            limits.any(|one| one.reason.contains("does not parse as")),
            "{text}"
        );
    }
}

/// What was read of a body that parses as expressions is what it was, a pattern that looks like a call
/// among it.
#[test]
fn a_pattern_that_parses_as_expressions_is_read_as_before() {
    let facts = read("fn f() { matches!(x, other::A(_)); }");
    let calls: Vec<&str> = facts
        .member_sites
        .iter()
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(calls, ["matches!", "A"]);
}

#[test]
fn a_cfg_attr_that_never_applies_holds_no_attribute() {
    for asked in [
        "false",
        "all(unix, false)",
        "any(false, false)",
        "not(true)",
    ] {
        let text = format!("#[cfg_attr({asked}, other::A)] fn f() {{}}");
        assert_eq!(
            words(&text, MemberSubject::Attributes),
            ["cfg_attr outer"],
            "{text}"
        );
        assert_eq!(symbols(&text), Vec::<String>::new(), "{text}");
    }
    for asked in ["not(false)", "any(false, unix)", "any()", "all(true, unix)"] {
        let text = format!("#[cfg_attr({asked}, other::A)] fn f() {{}}");
        assert_eq!(symbols(&text), ["A"], "{text}");
    }
}
