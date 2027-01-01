//! What a file says in words (ADR 7): its `unsafe`s and `async`s, its attributes, its `cfg`s, and the paths in the
//! pattern of a `matches!`.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::{MemberSubject, SourceFacts};
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;
use proc_macro2::{Ident, TokenStream, TokenTree};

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

fn idents(tokens: TokenStream, is_wanted: fn(&Ident) -> bool) -> usize {
    let count = |token| match token {
        TokenTree::Ident(ident) => usize::from(is_wanted(&ident)),
        TokenTree::Group(group) => idents(group.stream(), is_wanted),
        TokenTree::Punct(_) | TokenTree::Literal(_) => 0,
    };
    tokens.into_iter().map(count).sum()
}

fn unsafe_tokens(tokens: TokenStream) -> usize {
    idents(tokens, |one| one == "unsafe")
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

/// `specifier symbol` of each edge.
fn pulled(facts: &SourceFacts) -> Vec<String> {
    let of = |one: &String| {
        let bound = facts.bindings.get(one).into_iter().flatten();
        let named = bound.map(|bound| format!("{one} {}", bound.symbol));
        named.collect::<Vec<_>>()
    };
    facts.specifiers.iter().flat_map(of).collect()
}

/// The attributes of a `use`, an `extern crate` and a `macro_rules!` are read as those of a `fn` (#377).
#[test]
fn an_attribute_is_the_same_import_on_every_item() {
    let attributes: &[(&str, &[&str])] = &[
        ("#[other::a]", &["other a"]),
        ("#[::other::a]", &["other a"]),
        ("#[derive(Debug, other::A)]", &["other A"]),
        (
            "#[cfg_attr(unix, other::a, derive(other::B))]",
            &["other a", "other B"],
        ),
        ("#[cfg(unix)] #[other::a]", &["other a"]),
        // What only a test applies is not read.
        ("#[cfg_attr(test, other::a)]", &[]),
        ("#[cfg_attr(false, other::a)]", &[]),
        ("#[cfg(test)] #[other::a]", &[]),
        // No path that leads to a crate.
        ("#[allow(unused_imports)]", &[]),
        ("#[expect(clippy::all)]", &[]),
        ("#[rustfmt::skip]", &[]),
        ("#[diagnostic::do_not_recommend]", &[]),
        ("#[unsafe(no_mangle)]", &[]),
        ("#[doc(hidden)]", &[]),
        ("#[macro_use] #[macro_export]", &[]),
        ("#[instrument]", &[]),
        ("#[kani::proof]", &[]),
    ];
    for (attribute, expected) in attributes {
        let on_a_fn = read(&format!("{attribute} fn f() {{}}"));
        assert_eq!(pulled(&on_a_fn), *expected, "{attribute}");
        for (item, its_own) in [
            ("use std::fmt;", 0),
            ("use std::{};", 0),
            ("extern crate self as me;", 0),
            ("macro_rules! m { () => {} }", 1),
        ] {
            for around in ["{}", "mod n { {} }", "fn g() { {} }"] {
                let text = around.replace("{}", &format!("{attribute} {item}"));
                let facts = read(&text);
                let mut edges = pulled(&facts);
                edges.retain(|one| one != "std fmt");
                assert_eq!(edges, *expected, "{text}");
                // The same limits as well, but the one that a `macro_rules!` has of its own.
                assert_eq!(facts.limits.len(), on_a_fn.limits.len() + its_own, "{text}");
                let names = |facts: &SourceFacts| {
                    let sites = facts.sites.iter();
                    let sites = sites.filter(|one| one.subject == MemberSubject::Attributes);
                    sites.map(|one| one.name.clone()).collect::<Vec<_>>()
                };
                assert_eq!(names(&facts), names(&on_a_fn), "each once: {text}");
            }
        }
    }
}

#[test]
fn an_attribute_on_a_use_is_looked_up_in_its_scope() {
    for (text, expected) in [
        (
            "use other as o; #[o::a] use std::fmt;",
            &["other *", "other a", "std fmt"][..],
        ),
        (
            "#[o::a] use std::fmt; use other as o;",
            &["other a", "other *", "std fmt"],
        ),
        // By the `use` that it stands on.
        ("#[other::a] use other::a;", &["other a", "other a"]),
        ("#[other::a] use other;", &["other a", "other *"]),
        (
            "fn f() { use other as o; #[o::a] extern crate std; }",
            &["other *", "other a", "std *"],
        ),
    ] {
        assert_eq!(pulled(&read(text)), expected, "{text}");
    }
}

#[test]
fn an_attribute_in_the_body_of_a_macro_rules_is_no_import() {
    let facts = read("macro_rules! m { () => { #[other::a] use std::fmt; } }");
    assert_eq!(pulled(&facts), Vec::<String>::new());
    assert_eq!(facts.limits.len(), 1);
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
        // What starts at a crate is read all the same, as in any macro (#372).
        assert_eq!(pulled(&facts), ["other A"], "{text}");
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

const PREDICATES: &[(&str, &[&str])] = &[
    ("#[cfg(unix)] fn f() {}", &["unix predicate"]),
    ("#![cfg(target_os = \"x\")]", &["target_os predicate"]),
    (
        "#[cfg(r#target_os = \"x\")] fn f() {}",
        &["target_os predicate"],
    ),
    (
        "#[cfg(all(unix, not(target_os = \"x\"), any(feature = \"a\", target_env = \"y\",)))] fn f() {}",
        &[
            "unix predicate",
            "target_os predicate",
            "feature predicate",
            "target_env predicate",
        ],
    ),
    ("#[cfg(all())] fn f() {}", &[]),
    ("#[cfg(false)] fn f() {}", &["false predicate"]),
    (
        "#[cfg(target(os = \"x\"))] fn f() {}",
        &["target predicate"],
    ),
    (
        "#[cfg(version(\"1.90\"))] fn f() {}",
        &["version predicate"],
    ),
    // Each place that an attribute may stand in.
    ("#[cfg(target_os)] use std::fmt;", &["target_os predicate"]),
    (
        "#[cfg(target_os)] extern crate std;",
        &["target_os predicate"],
    ),
    (
        "#[cfg(target_os)] macro_rules! m { () => {} }",
        &["target_os predicate"],
    ),
    ("#[cfg(target_os)] m! {}", &["target_os predicate"]),
    ("#[cfg(target_os)] mod m;", &["target_os predicate"]),
    ("mod m { #![cfg(target_os)] }", &["target_os predicate"]),
    (
        "struct S { #[cfg(target_os)] a: u8 }",
        &["target_os predicate"],
    ),
    ("struct S(#[cfg(target_os)] u8);", &["target_os predicate"]),
    ("enum E { #[cfg(target_os)] A }", &["target_os predicate"]),
    ("fn f(#[cfg(target_os)] a: u8) {}", &["target_os predicate"]),
    ("fn f<#[cfg(target_os)] T>() {}", &["target_os predicate"]),
    (
        "trait T { #[cfg(target_os)] fn f(); }",
        &["target_os predicate"],
    ),
    (
        "impl S { #[cfg(target_os)] fn f() {} }",
        &["target_os predicate"],
    ),
    (
        "extern \"C\" { #[cfg(target_os)] fn f(); }",
        &["target_os predicate"],
    ),
    (
        "extern \"C\" { #[cfg(target_os)] unsafe static S: u8; }",
        &["target_os predicate"],
    ),
    (
        "fn f() { #[cfg(target_os)] let a = 1; }",
        &["target_os predicate"],
    ),
    (
        "fn f() { #[cfg(target_os)] g(); }",
        &["target_os predicate"],
    ),
    (
        "fn f() { #[cfg(target_os)] { g() } }",
        &["target_os predicate"],
    ),
    (
        "fn f() { match a { #[cfg(target_os)] _ => {} } }",
        &["target_os predicate"],
    ),
    (
        "fn f() { S { #[cfg(target_os)] a: 1 }; }",
        &["target_os predicate"],
    ),
    // syn keeps such an item as it is written.
    (
        "unsafe extern \"C\" { #[cfg(target_os)] safe fn f(); #[cfg_attr(target_env, a)] safe static S: u8; }",
        &["target_os predicate", "target_env predicate"],
    ),
    (
        "#[cfg_attr(true, cfg(target_os))] #[cfg(any(true, unix))] fn f() {}",
        &[
            "true predicate",
            "target_os predicate",
            "true predicate",
            "unix predicate",
        ],
    ),
    // `cfg_attr`: what it asks, and what it applies.
    (
        "#[cfg_attr(target_os = \"x\", inline)] fn f() {}",
        &["target_os predicate"],
    ),
    (
        "#[cfg_attr(all(unix, windows), cfg_attr(target_os, a), cfg(target_env))] fn f() {}",
        &[
            "unix predicate",
            "windows predicate",
            "target_os predicate",
            "target_env predicate",
        ],
    ),
    (
        "#[cfg_attr(test, cfg(target_os))] fn f() {}",
        &["test predicate", "target_os predicate test"],
    ),
    // An attribute that is a macro, and rustdoc's.
    (
        "#[only::on(target_os = \"x\")] fn f() {}",
        &["target_os macro"],
    ),
    (
        "#[doc(cfg(target_os = \"x\"))] fn f() {}",
        &["target_os predicate"],
    ),
    ("#[target_feature(enable = \"a\")] fn f() {}", &[]),
    // The macros of the language.
    (
        "fn f() { cfg!(target_os = \"x\"); }",
        &["target_os predicate"],
    ),
    ("fn f() { std::cfg!(not(unix)); }", &["unix predicate"]),
    (
        "fn f() { mine::cfg!(unix, target_os); }",
        &["target_os macro"],
    ),
    (
        "fn f() { assert!(cfg!(target_os = \"x\"), \"a\"); }",
        &["target_os predicate"],
    ),
    (
        "fn f() { if cfg!(unix) && cfg!(target_os) {} }",
        &["unix predicate", "target_os predicate"],
    ),
    (
        "cfg_select! { target_os = \"x\" => { fn f() { cfg!(windows); } } any(unix, target_env) => g!(target_arch), _ => {} }",
        &[
            "target_os predicate",
            "windows predicate",
            "unix predicate",
            "target_env predicate",
            "target_arch macro",
        ],
    ),
    (
        "fn f() { m!(cfg_select! { unix => 1, target_os => 2, _ => 3 }); }",
        &["unix predicate", "target_os predicate"],
    ),
    // What a macro is handed, and what is in one.
    ("only!(target_os = \"x\");", &["target_os macro"]),
    ("only!(target_os, \"x\");", &["target_os macro"]),
    ("only!(unix);", &[]),
    (
        "fn f(target_os: u8) { println!(\"{}\", target_os); }",
        &["target_os macro"],
    ),
    (
        "m! { if #[cfg(target_os = \"x\")] { a } else { b } }",
        &["target_os predicate"],
    ),
    (
        "m! { #[cfg_attr(target_os, a(target_env))] }",
        &["target_os predicate", "target_env macro"],
    ),
    ("m! { #[target_feature(enable = \"a\")] fn f() {} }", &[]),
    ("m! { a.cfg(target_os) }", &["target_os macro"]),
    ("m! { fn cfg(target_os: u8) {} }", &["target_os macro"]),
    (
        "fn f() { m!(n!(#[cfg(target_os)] { 1 })); }",
        &["target_os predicate"],
    ),
    (
        "macro_rules! m { ($a:expr, $($c:tt)*) => { #[cfg(target_os = $a)] #[cfg($($c)*)] fn f() {} } }",
        &["target_os predicate"],
    ),
    (
        "macro_rules! m { ($($a:expr)*) => { #[cfg(any($(target_os = $a),*, unix))] fn f() {} } }",
        &["target_os predicate", "unix predicate"],
    ),
    (
        "macro_rules! m { ($target_os:tt) => { #[cfg($target_os = \"x\")] fn f() {} } }",
        &["target_os macro", "target_os macro"],
    ),
    // `cfg` of another name, or in another place.
    ("#[r#cfg(windows)] fn f() {}", &["windows predicate"]),
    ("#[cfg(r#not(windows))] fn f() {}", &["windows predicate"]),
    (
        "m! { #[r#cfg(windows)] #![cfg(unix)] }",
        &["windows predicate", "unix predicate"],
    ),
    (
        "#[doc = cfg_select! { windows => \"a\", target_os = \"x\" => \"b\", _ => \"c\" }] fn f() {}",
        &["windows predicate", "target_os predicate"],
    ),
    (
        "#[doc = concat!(\"a\", target_os)] fn f() {}",
        &["target_os macro"],
    ),
    ("fn f(debug: bool) { assert!(cfg(debug)); }", &[]),
    ("fn f() { assert!(cfg(target_os)); }", &["target_os macro"]),
    ("m! { cfg(windows); m![cfg(unix)] }", &[]),
    (
        "#[only(cfg(windows), a.cfg(unix))] fn f() {}",
        &["windows predicate"],
    ),
    ("fn f() { m!(cfg!(windows)); }", &["windows predicate"]),
    ("g!(cfg_attr(unix, inline));", &["unix predicate"]),
    (
        "g!(cfg_attr(test, cfg(target_os)));",
        &["test predicate", "target_os predicate test"],
    ),
    ("g!(cfg(unix));", &[]),
    ("g!(cfg(target_os = \"x\"));", &["target_os macro"]),
    ("m! { a.cfg_attr(unix, b); fn cfg_attr(unix: u8) {} }", &[]),
    // The arm of a `cfg_select!` ends where its expression does.
    (
        "fn f() { cfg_select! { unix => HashMap::<u8, bool>::new().len(), _ => 1 }; }",
        &["unix predicate"],
    ),
    (
        "fn f() { cfg_select! { unix => |p, q| p + q, windows => |p, q| p, _ => g(a, b) }; }",
        &["unix predicate", "windows predicate"],
    ),
    (
        "macro_rules! m { ($a:expr) => { cfg_select! { unix => $a, all(windows, test) => $a, _ => 1 } } }",
        &["unix predicate", "windows predicate", "test predicate"],
    ),
    // The pattern of a `macro_rules!`.
    (
        "macro_rules! m { ($(#[cfg($c:meta)])* fn) => { $(#[cfg($c)])* fn f() {} } }",
        &[],
    ),
    ("macro_rules! m { (#[cfg(windows, $($c:tt)*)]) => {} }", &[]),
    (
        "macro_rules! m { (#[cfg(target_os = \"x\")]) => { macro_rules! n { (cfg!(unix)) => { cfg!(windows) } } } }",
        &["target_os macro", "windows predicate"],
    ),
    (
        "#[cfg_attr(false, cfg(unix), cfg(target_os))] fn f() {}",
        &["false predicate", "target_os macro"],
    ),
    (
        "#[cfg(unix)] #[a = { cfg!(windows) }] fn f() {}",
        &["unix predicate", "windows predicate"],
    ),
    // None of these is one.
    ("fn f(target_os: u8) { target_os; g(target_os); }", &[]),
    ("/// target_os\nconst S: &str = \"target_os\";", &[]),
    ("m!(target_user, target_oss);", &[]),
    // Test code.
    ("#[cfg(test)] fn f() {}", &["test predicate test"]),
    (
        "#[cfg(test)] mod t { fn f() { #[cfg(target_os)] g(); only!(target_env); } }",
        &[
            "test predicate test",
            "target_os predicate test",
            "target_env macro test",
        ],
    ),
    (
        "#[cfg(test)] #[cfg(target_os)] mod m;",
        &["test predicate test", "target_os predicate test"],
    ),
];

#[test]
fn a_cfg_names_each_predicate_of_it() {
    for (text, expected) in PREDICATES {
        assert_eq!(words(text, MemberSubject::Cfg), *expected, "{text}");
    }
}

/// Each that rustc has, but where it is only a name: once, and never as both kinds.
#[test]
fn every_target_among_the_tokens_is_read_once() {
    for (text, expected) in PREDICATES {
        let is_a_plain_name = text.starts_with("fn f(target_os");
        let is_wanted = |one: &Ident| {
            let one = one.to_string();
            let one = one.trim_start_matches("r#");
            ["target_os", "target_env", "target_arch"].contains(&one)
        };
        let read = expected.iter().filter(|one| one.starts_with("target_"));
        if !is_a_plain_name {
            let written = idents(text.parse().unwrap(), is_wanted);
            assert_eq!(read.count(), written, "{text}");
        }
    }
}

const MODULES: &[(&str, &[&str])] = &[
    ("mod a;", &["a file"]),
    ("pub(crate) mod a {}", &["a inline"]),
    ("mod r#type;", &["type file"]),
    (
        "mod a { mod b; mod c {} }",
        &["a inline", "b file", "c inline"],
    ),
    ("fn f() { mod a {} }", &["a inline"]),
    ("#[path = \"x.rs\"] mod a;", &["a file"]),
    ("#[cfg(unix)] mod a;", &["a file"]),
    ("#[cfg(not(test))] mod a;", &["a file"]),
    ("#[cfg(test)] mod a;", &["a file test"]),
    (
        "#[cfg(test)] mod a { mod b; mod c { mod d; } }",
        &[
            "a inline test",
            "b file test",
            "c inline test",
            "d file test",
        ],
    ),
    // A whole file under test is told apart by its path, and read as any other.
    ("#![cfg(test)] mod a;", &["a file"]),
    // So is one among the tokens of a macro, but in what a macro matches.
    ("macro_rules! m { () => { mod a; } }", &["a file"]),
    ("macro_rules! m { (mod b;) => { mod a {} } }", &["a inline"]),
    ("macro_rules! m { ($a:ident) => { mod $a {} } }", &[]),
    (
        "macro_rules! m { ($b:tt) => { #[cfg(test)] mod a $b mod c $b } }",
        &["a inline test", "c inline"],
    ),
    ("m! { #[b(mod a {})] struct S; }", &[]),
    // One that a macro of its own takes for an arm says nothing of test.
    ("m! { test => { mod a {} } }", &["a inline"]),
    (
        "m! { cfg_select! { test => { mod a; } } mod b; }",
        &["a file test", "b file"],
    ),
    (
        "cfg_select! { not(test) => {} _ => { mod a; } }",
        &["a file test"],
    ),
    (
        "cfg_select! { not(any(test, unix)) => {} _ => { mod a; } }",
        &["a file"],
    ),
    (
        "cfg_select! { unix => f(1, 2), test => { mod a; } }",
        &["a file test"],
    ),
    (
        "m! { mod a { #![b] #![cfg(test)] mod c; } mod d { mod e; #[cfg(test)] fn f() {} } }",
        &["a inline test", "c file test", "d inline", "e file"],
    ),
    (
        "m! { mod a; pub mod r#type { mod b {} } }",
        &["a file", "type inline", "b inline"],
    ),
    (
        "m! { macro_rules! n { (mod b;) => { mod a; } } }",
        &["a file"],
    ),
    ("m! { mod a = 1; r#mod b; }", &[]),
    ("fn f() { m!({ mod a {} }); }", &["a inline"]),
    (
        "m! { #[cfg(test)] mod a; mod b; }",
        &["a file test", "b file"],
    ),
    (
        "m! { #[cfg(test)] pub(crate) mod a { mod b; } mod c; }",
        &["a inline test", "b file test", "c file"],
    ),
    ("m! { #[cfg(unix)] mod a; }", &["a file"]),
    (
        "cfg_if! { if #[cfg(test)] { mod a; } else { mod b; } }",
        &["a file test", "b file"],
    ),
    (
        "cfg_select! { test => { mod a; } unix => { mod b; }, all(test, unix) => { mod c; } _ => { mod d; } }",
        &["a file test", "b file", "c file test", "d file"],
    ),
    ("#[cfg(test)] m! { mod a; }", &["a file test"]),
];

#[test]
fn a_mod_is_a_module_in_a_file_or_inline() {
    for (text, expected) in MODULES {
        assert_eq!(words(text, MemberSubject::Modules), *expected, "{text}");
    }
}

#[test]
fn an_arm_that_is_no_expression_is_a_limit() {
    let limits = |text: &str| -> usize {
        let read = read(text);
        let of_an_arm = read.limits.iter();
        of_an_arm
            .filter(|one| one.reason.contains("an arm of this `cfg_select!`"))
            .count()
    };
    assert_eq!(limits("cfg_select! { unix => a b, windows => 1 }"), 1);
    assert_eq!(
        words(
            "cfg_select! { unix => a b, windows => 1 }",
            MemberSubject::Cfg
        ),
        ["unix predicate", "windows predicate"]
    );
    assert_eq!(limits("cfg_select! { unix => |a, b| a, _ => 1 }"), 0);
}

/// As rustc has it, which ends an arm of a `match` so.
#[test]
fn an_arm_that_is_like_a_block_ends_without_a_comma() {
    for selected in [
        "if a { 1 } else { 0 }",
        "if let Some(b) = a { b }",
        "match a { true => 1, false => 2 }",
        "loop {}",
        "while a {}",
        "for b in a {}",
        "unsafe {}",
        "const {}",
        "'l: { 1 }",
        "'l: loop {}",
        "{ 1 }",
    ] {
        for comma in ["", ","] {
            let text = format!("cfg_select! {{ unix => {selected}{comma} windows => 2, _ => 3 }}");
            assert_eq!(
                words(&text, MemberSubject::Cfg),
                ["unix predicate", "windows predicate"],
                "{text}"
            );
            let limits = read(&text).limits;
            let is_a_guess =
                |one: &goodbones_core::kernel::facts::Limit| one.reason.contains("is a guess");
            assert!(!limits.iter().any(is_a_guess), "{text}: {limits:?}");
        }
    }
}

/// `name in holder`, and `test` for one in test code.
fn held(text: &str, subject: MemberSubject) -> Vec<String> {
    let facts = read(text);
    let of_subject = facts.sites.iter().filter(|one| one.subject == subject);
    of_subject
        .map(|one| {
            assert!(one.kind.is_none() && one.declares.is_none());
            let holder = one.in_.as_deref().unwrap_or("-");
            let test = if one.test { " test" } else { "" };
            format!("{} in {holder}{test}", one.name)
        })
        .collect()
}

#[test]
fn an_impl_of_a_trait_is_the_type_in_the_trait() {
    for (text, expected) in [
        ("impl M for A {}", &["A in M"][..]),
        ("impl a::M<u8> for b::A<T> {}", &["A in M"]),
        ("impl<T> M for T {}", &["T in M"]),
        ("impl M for &'static mut A {}", &["A in M"]),
        ("impl M for (A) {}", &["A in M"]),
        ("impl M for <A as B>::C {}", &["C in M"]),
        ("impl M for (A, B) {}", &["_ in M"]),
        ("impl M for dyn A {}", &["_ in M"]),
        ("impl r#M for r#A {}", &["A in M"]),
        // It names the trait, so what is asked of each type that does is asked of it.
        ("impl !M for A {}", &["A in M"]),
        ("unsafe impl M for A {}", &["A in M"]),
        ("impl M for A {}\nimpl M for A {}", &["A in M", "A in M"]),
        ("fn f() { impl M for A {} }", &["A in M"]),
        ("const _: () = { impl M for A {} };", &["A in M"]),
        ("mod m { impl M for A {} }", &["A in M"]),
        ("#[cfg(test)]\nimpl M for A {}", &["A in M test"]),
        ("#[cfg(test)]\nmod m { impl M for A {} }", &["A in M test"]),
        ("impl A {}", &[]),
        ("#[derive(M)]\nstruct A;", &[]),
        ("make! { impl M for A {} }", &[]),
        ("macro_rules! make { () => { impl M for A {} } }", &[]),
    ] {
        assert_eq!(
            held(text, MemberSubject::Implementations),
            expected,
            "{text}"
        );
    }
}

#[test]
fn a_name_in_a_macro_at_the_top_of_a_file_is_in_the_macro() {
    for (text, expected) in [
        ("g! { A }", &["A in g"][..]),
        ("x::g!(a::A<B>, A);", &["a in g", "A in g", "B in g"]),
        ("g! { a: { [A] } }", &["a in g", "A in g"]),
        ("r#g! { r#A }", &["A in g"]),
        ("g! { \"A\" 'a' 1 /* A */ }", &[]),
        (
            "g! { A }\ng! { A }\nh! { A }",
            &["A in g", "A in g", "A in h"],
        ),
        ("#[cfg(test)]\ng! { A }", &["A in g test"]),
        ("macro_rules! g { (A) => { B } }", &[]),
        ("mod m { g! { A } }", &[]),
        ("fn f() { g! { A } }", &[]),
    ] {
        assert_eq!(held(text, MemberSubject::MacroNames), expected, "{text}");
    }
}

/// How many characters proc-macro2 has lexed in this thread: its spans count on from text to text, and
/// their `Debug` says so.
#[expect(clippy::unwrap_used, reason = "a helper of a test")]
fn lexed() -> usize {
    let tokens: TokenStream = "a".parse().unwrap();
    let span = format!("{:?}", tokens.into_iter().next().unwrap().span());
    let (_, end) = span.trim_end_matches(')').split_once("..").unwrap();
    end.parse().unwrap()
}

#[test]
fn the_values_of_attributes_are_read_again_once_and_alone() {
    for one in [
        "/// Doc.\npub const A: u8 = 1;\n",
        "#[doc = \"Doc.\"]\npub const A: u8 = 1;\n",
        "#[a = b!(unsafe {})]\npub const A: u8 = 1;\n",
        "#[a = { unsafe { cfg!(windows) } }]\npub const A: u8 = 1;\n",
    ] {
        let work = |count: usize| {
            let text = one.repeat(count);
            let before = lexed();
            let facts = read(&text);
            assert!(facts.sites.len() >= count, "{one}");
            (lexed() - before) as f64 / text.len() as f64
        };
        let (few, many) = (work(10), work(1000));
        // Padded with the lines above it, each value cost what stands before it.
        assert!(many < 4.0, "{one}: {many} times the text");
        assert!(many <= few + 0.1, "{one}: {few}, then {many}");
    }
}
