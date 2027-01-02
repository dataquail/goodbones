//! The calls in a macro whose arguments are no expressions (#407): the methods, the paths and the macros that the same
//! code gives outside of it, and no bare name.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::{MemberSubject, SiteKind, SourceFacts};
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const FILE: &str = "src/lib.rs";
const MANIFEST: &str = "[package]\nname = \"app\"\nedition = \"2024\"\n";

fn read(text: &str) -> SourceFacts {
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[("Cargo.toml", MANIFEST), (FILE, text)],
    );
    let read = rust_language(&fs).extractor().read(FILE, text);
    assert!(!read.unparsed, "{text}");
    read.facts
}

/// Each call as `.name`, `::name` or `name!`, and `name` and `=name` for a bare one and a value. One in test code
/// starts with a `t `.
fn calls(facts: &SourceFacts) -> Vec<String> {
    let of_code = facts.member_sites.iter();
    let of_code = of_code.map(|one| (one.subject, &one.name, one.kind, false));
    let others = facts.sites.iter();
    let others = others.map(|one| (one.subject, &one.name, one.kind, one.test));
    of_code
        .chain(others)
        .filter(|(subject, ..)| *subject == MemberSubject::Calls)
        .map(|(_, name, kind, test)| {
            let test = if test { "t " } else { "" };
            let before = match kind {
                Some(SiteKind::Method) => ".",
                Some(SiteKind::Path) => "::",
                Some(SiteKind::Value) => "=",
                _ => "",
            };
            format!("{test}{before}{name}")
        })
        .collect()
}

/// Those in the arguments of `m!`, after an `@` that no expression begins with.
fn within(body: &str) -> Vec<String> {
    let mut found = calls(&read(&format!("fn f() {{ m! {{ @ {body} }} }}")));
    assert_eq!(found.remove(0), "m!", "{body}");
    found
}

fn check(cases: &[(&str, &[&str])]) {
    for (body, expected) in cases {
        assert_eq!(within(body), *expected, "{body}");
    }
}

#[test]
fn a_method_a_path_and_a_macro_are_calls() {
    check(&[
        ("x.a()", &[".a"]),
        ("x.a::<T>()", &[".a"]),
        ("x.a::<Vec<fn() -> T>>()", &[".a"]),
        ("x.r#match()", &[".match"]),
        ("$x.a()", &[".a"]),
        ("1.max(2)", &[".max"]),
        ("x.0.a()", &[".a"]),
        ("x?.a()?.b()", &[".a", ".b"]),
        ("a::b(1)", &["::b"]),
        ("::a::b(1)", &["::b"]),
        ("::b(1)", &["::b"]),
        (
            "self::b(1), super::c(1), crate::d(1)",
            &["::b", "::c", "::d"],
        ),
        ("$crate::b(1)", &["::b"]),
        ("$x::b(1)", &["::b"]),
        ("Self::b(1)", &["::b"]),
        ("a::<T>::b(1)", &["::b"]),
        ("a::b::<T, U>(1)", &["::b"]),
        ("<T as A>::b(1)", &["::b"]),
        ("<[T]>::b(1)", &["::b"]),
        ("..a::b(1)", &["::b"]),
        ("a!(), b![], c! {}", &["a!", "b!", "c!"]),
        ("a::b!()", &["b!"]),
        ("try!(x)", &["try!"]),
        ("a::b(x.c(d::e!(f::g())))", &["::b", ".c", "e!", "::g"]),
    ]);
}

/// A bare name need be no call in a syntax of the macro's own, and a path that is passed no value.
#[test]
fn what_need_be_no_call_is_none() {
    check(&[
        ("a(1), ..b(2), c::<T>(3)", &[]),
        ("x.map(a::b), a::C", &[".map"]),
        ("x.await, x.await(1), (x.a)(1), x.0(1), (a::b)(1)", &[]),
        ("a != (b), if !(a) {} else !(b), return !(a), a ! = b", &[]),
        ("break 'a !(x), &!(x), x && !(y)", &[]),
        ("x.$a(), a::$b(1), $a!(), #a!(), x.#a()", &[]),
        ("x.match(), a::if(1), _!()", &[]),
        ("x.a, x.a[0], a::b { c: 1 }, a::b [1]", &[]),
        ("#[a(x.b())] struct S;", &[]),
        ("#[a::b(c::d())] struct S;", &[]),
        ("\"x.a()\"", &[]),
    ]);
}

#[test]
fn the_arms_of_a_macro_and_what_is_quoted_are_not_read() {
    check(&[
        (
            "macro_rules! a { ($x:tt) => { x.b(); $crate::c(); d!() } } e::f()",
            &["::f"],
        ),
        ("macro a($x:tt) { x.b() } e::f()", &["::f"]),
        ("macro_rules! a { () => { #[cfg(test)] x.b(); } }", &[]),
        (
            "quote!(x.a()); stringify!(x.a()); syn::parse_quote!(x.a())",
            &["quote!", "stringify!", "parse_quote!"],
        ),
    ]);
}

/// The same three kinds, whether or not the arguments of the inner macro are expressions, and each once.
#[test]
fn a_macro_in_a_macro_is_read_by_the_same_rules() {
    check(&[
        ("vec![a(), x.b(), c::d(), e::f]", &["vec!", ".b", "::d"]),
        ("vec![a(), x.b(), c::d(); 3]", &["vec!", ".b", "::d"]),
        ("n!(n!(n!(x.a())))", &["n!", "n!", "n!", ".a"]),
    ]);
    // Where the whole body is expressions, nothing changes: each kind is read.
    let facts = read("fn f() { m!(a(), x.b(), c::d(), e::f, n!(g())); }");
    assert_eq!(calls(&facts), ["m!", "a", ".b", "::d", "n!", "g", "=f"]);
}

#[test]
fn what_is_surely_a_pattern_or_a_type_is_no_call() {
    for body in [
        "; Some(a::B(x)) = y => z",
        "; a::B(x) = y",
        "; #[c] a::B(x) = y",
        "; | a::B(x) | a::C(x) = y",
        "; a::B(ref x, mut y, a::C(&z), 1..=2, ..) = y",
        "; a::S { b: a::B(x), .. } = y",
        "; [a::B(x), y @ a::C(_)] = y",
        "; a::B(x) if y => z",
        "if let a::B(x) = y {}",
        "if let a::B(x) = y && let a::C(z) = y {}",
        "while let Some(a::B(x)) = y {}",
        "let a::B(x) = y else { return };",
        "let a::B(x): T = y;",
        "let b::<T>::B(x) = y;",
        "for a::B(x) in y {}",
        "for (i, a::B(x)) in y {}",
        "match x { a::B(x) => 1, a::C(a::D(x)) if y => 2, _ => 3 }",
        "match x { a::B(x) => {} a::C(x) | a::D(x) => {} }",
        "match x { #[c] a::B(x) => 1, #[cfg(test)] a::C(x) => 2, _ => 3 }",
        "match (a { b: 1 }) { a::B(x) => 1 }",
        "x = |a::B(x)| x",
        "x = |#[c] a::B(x): T, (y, a::C(z))| x",
        "x => |a::B(x)| x",
        "fn g(a::B(x): a::B, mut b: T, a::C(y): a::C<D, E>) {}",
        "fn g<T: A<B>>(&self, #[c] a::B(x): a::B) -> T {}",
        // A closure after what ends no operand.
        "y(&mut |a::B(x)| x)",
        "x = |y| |a::B(x)| x",
        "x = || |a::B(x)| x",
        "x = |a::B(x)| |a::C(y)| x",
        "x = for<'a> |a::B(x): &'a T| -> u8 { x }",
        "y(#[c] |a::B(x)| x)",
        "; |a::B(x)| x, |a::C(x)| -> u8 { x | 1 }; |a::D(x)| |y| x == y || z",
        "; |a::B(x)| if let C | D = x { 1 } else { 2 }",
        "x = |a::B(x)| x | y",
        // A `..=` is no assignment.
        "if let 1..=5 | a::B(x) = y {}",
        "if let z @ 1..=5 | a::B(x) = y {}",
        "; ..=5 | a::B(x) = y => z",
        "F: a::ops::Fn(u8), G: std::ops::AsyncFnMut()",
        "x: Box<dyn a::FnMut(u8, T) -> u8>",
    ] {
        assert_eq!(within(body), [""; 0], "{body}");
    }
}

/// What cannot be told is read as a call.
#[test]
fn what_may_be_a_pattern_or_a_type_is_a_call() {
    check(&[
        // An arm of a macro like `match`, or a key and its value.
        ("; a::B(x) => y", &["::B"]),
        // The parser does not take all of it for a pattern.
        ("; a::B(x.y()) = z", &["::B", ".y"]),
        ("; a::B(f(1) + 1) = z", &["::B"]),
        ("let a::B($x) = y;", &["::B"]),
        // No pattern stands there.
        ("a::B(x) = y", &["::B"]),
        ("; a::B(x) == y", &["::B"]),
        ("; c = a::B(x) => y", &["::B"]),
        ("; x => a::B(y), a::C(z)", &["::B", "::C"]),
        ("a | a::B(x) | b", &["::B"]),
        ("x.y(|| a::B(1), |c| a::C(c) | d)", &[".y", "::B", "::C"]),
        ("x.y(|(k, v)| (a::b(k), a::c(v)),)", &[".y", "::b", "::c"]),
        ("match a::B(x) { c => a::D(c), }", &["::B", "::D"]),
        ("S { b: a::B(x) }", &["::B"]),
        ("let b = a::B(x);", &["::B"]),
        ("let a::B(m!(c::D(x))) = y;", &["m!", "::D"]),
        // The cells of a table.
        ("; | a::B(1) | 2 |", &["::B"]),
        ("; | a::B(1) | a::C(2) |", &["::B", "::C"]),
        ("; | a::B(1) | 2 | 3", &["::B"]),
        ("; | 1 | | a::B(2) | 3 |", &["::B"]),
        ("; |a::B(x)| x | y", &["::B"]),
        // With no third `|` it is a closure.
        ("; | a::B(1) | 2", &[]),
        ("x | a::B(1) |", &["::B"]),
        // A `!` may be an operator of the macro.
        ("requires !(a)", &["requires!"]),
        // A type only by what is around it, and a variant of that name.
        ("F: a::Fn(u8), a::Fn(x)", &["::Fn", "::Fn"]),
        ("a::f(x) -> y", &["::f"]),
    ]);
    let long = format!("let a::B({}) = y;", "x, ".repeat(300));
    assert_eq!(within(&long), ["::B"]);
}

/// Its second argument is one, up to an `if`, a `=>` or a `,`, whatever it holds.
#[test]
fn what_a_matches_takes_is_a_pattern() {
    check(&[
        ("matches!(x, a::B(y))", &["matches!"]),
        ("matches!(x.c(), Some(a::B(ref y)))", &["matches!", ".c"]),
        ("matches!(x, a::B(y @ 1..))", &["matches!"]),
        ("matches!(x, | a::B(_) | a::C::<D, E>(_),)", &["matches!"]),
        ("matches!(x, a::B($y))", &["matches!"]),
        (
            "matches!(c::d::<E, F>(x), a::B(y) if a::f(y))",
            &["matches!", "::d", "::f"],
        ),
        (
            "matches!(x, a::B(y) if z.any(|a::C(c)| a::D(c) == y))",
            &["matches!", ".any", "::D"],
        ),
        ("std::matches!(x, a::B(y))", &["matches!"]),
        (
            "assert_matches!(x, a::B(ref y), \"{}\", a::f(z))",
            &["assert_matches!", "::f"],
        ),
        // Another one of that name, and none.
        ("c::matches!(x, a::B(y))", &["matches!", "::B"]),
        ("c::matches(x, a::B(y))", &["::matches", "::B"]),
    ]);
    let long = format!("matches!(x, {} a::C(x))", "a::B(x) | ".repeat(300));
    assert_eq!(within(&long), ["matches!"]);
    // What the `=>` of an assertion leads to is none.
    check(&[
        (
            "assert_matches!(r, Ok(v) => a::f(v))",
            &["assert_matches!", "::f"],
        ),
        (
            "assert_matches!(r, a::B(v) => { a::f(v); v.g(|a::C(z)| a::h(z)) })",
            &["assert_matches!", "::f", ".g", "::h"],
        ),
        (
            "assert_matches!(r, a::B(v) if v.c() => a::f(v))",
            &["assert_matches!", ".c", "::f"],
        ),
    ]);
    for (body, expected) in [
        ("Ok(v) => a::f(v)", &["assert_matches!", "::f"][..]),
        (
            "a::B(v) => { a::f(v).unwrap() }",
            &["assert_matches!", "::f", ".unwrap"],
        ),
        (
            "a::B(v) if v.c() => a::f(v)",
            &["assert_matches!", ".c", "::f"],
        ),
    ] {
        let facts = read(&format!("fn f() {{ assert_matches!(r, {body}); }}"));
        assert_eq!(calls(&facts), expected, "{body}");
    }
    // Outside of any macro too, where its arguments are no expressions.
    let facts = read("fn f() { assert_matches!(x.c(), Some(a::B(ref y)) if y.d()); }");
    assert_eq!(calls(&facts), ["assert_matches!", ".c", ".d"]);
}

/// The parser is given no more than 256 tokens to tell a closure from the cells of a table.
#[test]
fn a_closure_with_a_long_body_is_one() {
    for count in [1, 60, 82, 83, 84, 85, 86, 90, 500] {
        let chain = ".c(1)".repeat(count);
        for end in ["", ", 1", "; 1"] {
            let found = within(&format!("x(|a::B(y)| y{chain}{end})"));
            assert_eq!(found, vec![".c"; count], "{count} {end}");
        }
    }
}

#[test]
fn what_is_under_test_is_a_call_in_test_code() {
    check(&[
        // What is around it says that it is a parameter.
        ("|#[cfg(test)] a::B(x): T| y", &[]),
        (
            "match x { _ => 1, #[cfg(test)] a::B(x) if y => a::C(x) }",
            &["t ::C"],
        ),
        ("#[cfg(test)] x.a(); x.b()", &[".b", "t .a"]),
        (
            "#[cfg(all(test, unix))] fn g() { x.a() } x.b()",
            &[".b", "t .a"],
        ),
        ("#[cfg(not(test))] x.a(); x.b()", &[".a", ".b"]),
        (
            "{ #![cfg(test)] x.a(); { y!() } } x.b()",
            &[".b", "t .a", "t y!"],
        ),
        (
            "mod t { #![cfg(test)] fn g() { x.a() } } x.b()",
            &[".b", "t .a"],
        ),
        ("fn g() { #![cfg(test)] x.a() } x.b()", &[".b", "t .a"]),
        (
            "#[cfg(test)] mod t { #[cfg(test)] fn g() { x.a() } #[cfg(unix)] fn h() { x.c() } }",
            &["t .a", "t .c"],
        ),
        (
            "match x { #[cfg(test)] a::B(x) => a::C(x), _ => a::D(x) }",
            &["::D", "t ::C"],
        ),
        (
            "#[cfg(test)] { macro_rules! n { () => { x.a() } } quote!(x.b()) }",
            &["t quote!"],
        ),
    ]);
    let of = |text: &str| calls(&read(text));
    assert_eq!(
        of(
            "fn f() { cfg_if! { if #[cfg(test)] { x.a() } else if #[cfg(unix)] { x.b() } else { x.c() } } }"
        ),
        ["cfg_if!", ".b", ".c", "t .a"]
    );
    assert_eq!(
        of("fn f() { cfg_if! { if #[cfg(not(test))] { x.a() } else { x.b() } } }"),
        ["cfg_if!", ".a", "t .b"]
    );
    for around in ["fn f() { @ }", "fn f() { m! { ; @ } }"] {
        let select = "cfg_select! { test => { x.a() } unix => x.b(), not(test) => { x.c() } _ => { x.d() } }";
        let mut found = of(&around.replace('@', select));
        found.retain(|one| !one.ends_with('!'));
        assert_eq!(found, [".b", ".c", "t .a", "t .d"], "{around}");
    }
    // In test code all of it is.
    assert_eq!(
        of("#[cfg(test)] mod t { fn f() { m! { @ x.a() #[cfg(test)] b::c(); } } }"),
        ["t m!", "t .a", "t ::c"]
    );
}

/// Each in code and in the arguments of a macro. The kinds are the three that a macro's are read by.
#[test]
fn the_same_code_gives_the_same_calls() {
    const CODE: &str = r#"
use std::rc::Rc;
impl<T: Fn(u8) -> u8> S<T> {
    const A: u8 = a::b();
    pub(crate) async fn f<'a, U>(&'a self, a::W(x): a::W<U>, y: &dyn std::ops::Fn(u8) -> u8) -> [u8; c::size()] {
        let Some(a::B(x, ..)) = self.g::<Vec<U>>(1.0_f32.max(2.)).await? else { panic!("no {}", x.y()) };
        let z = match x.kind() {
            a::K::A(one) | a::K::B(one) if one.is_ok() => a::k(one),
            a::K::C { d: a::D(d), .. } => { d.unwrap() }
            k => vec![k.e(), Rc::clone(&k)].into_iter().map(|a::P(p)| p.q()).sum::<u8>(),
        };
        for (i, a::I(j)) in z.iter().enumerate() { if !(i.h()) || i != (j) { continue; } }
        while let a::N(n) = n.next() { println!("{:?}", n.expect("one")); }
        #[cfg(test)]
        let w = z.t().u();
        x.v[a::ix(1)].w = <T as a::Tr>::new(S { a: a::S::new(), b: |o: &a::O| o.r#try() });
        a::<T>::b::<U>(1) < c::d() && e::f(2) > ::g::h(3)
    }
}
#[cfg(test)]
mod tests {
    fn t() { super::S::f().unwrap(); assert!(matches!(x, Some(a::B(ref y)))); }
}
"#;
    let kinds = |found: Vec<String>| {
        let mut found: Vec<String> = found
            .into_iter()
            .filter(|one| {
                let one = one.trim_start_matches("t ");
                one.starts_with(['.', ':']) || one.ends_with('!')
            })
            .collect();
        found.sort();
        found
    };
    let code = kinds(calls(&read(CODE)));
    let mut body = kinds(calls(&read(&format!("m! {{ @ {CODE} }}"))));
    let own = body.iter().position(|one| one == "m!").unwrap();
    body.remove(own);
    assert_eq!(body, code);
    assert!(code.len() > 35, "{code:?}");
}

#[test]
fn a_call_stands_where_its_name_does_and_in_the_order_written() {
    let facts = read("fn f() { m! { @ c::d(a.b(1)); { e!() } x.f() } }");
    assert_eq!(calls(&facts), ["m!", "::d", ".b", "e!", ".f"]);
}
