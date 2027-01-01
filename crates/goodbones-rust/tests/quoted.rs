//! The bodies of `quote!`, `quote_spanned!`, `parse_quote!`, `parse_quote_spanned!` and `stringify!` (#415): code for
//! where it is expanded, or text. The same tokens say the same whether or not they parse as expressions.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::{MemberSubject, SourceFacts};
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const FILE: &str = "src/lib.rs";
const MANIFEST: &str = "[package]\nname = \"app\"\nedition = \"2024\"\n[dependencies]\nbase = \"1\"\nlog = \"1\"\nquote = \"1\"\nsyn = \"1\"\n";

const NAMES: [&str; 5] = [
    "quote",
    "quote_spanned",
    "parse_quote",
    "parse_quote_spanned",
    "stringify",
];

/// Each parses as comma-separated expressions.
const BODIES: [&str; 8] = [
    "base::a(), x.unwrap(), base::A, <base::T>::b",
    "#[base::attr] #[allow(x)] { unsafe { g() } }, #[cfg(unix)] g(\"s\")",
    "#[cfg(test)] #[allow(x)] { mod t {} \"s\" }",
    "#[cfg_attr(test, allow(x))] { #[cfg(test)] mod t {} }",
    "{ mod x; struct S { a: u8 } trait T { fn t(); } impl T for S { fn t() {} } use base::b; }",
    "{ macro_rules! m { ($crate::a) => { #[b] $crate::a } } }",
    "async { 1 }, async move |x| x, println!(\"a {}\", y.unwrap()), include!(\"z.rs\"), cfg!(unix)",
    "cfg_select! { unix => { base::a() } _ => { mod u {} } }, vec![base::a(); 3]",
];

fn read(text: &str) -> SourceFacts {
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[("Cargo.toml", MANIFEST), (FILE, text)],
    );
    let read = rust_language(&fs).extractor().read(FILE, text);
    assert!(!read.unparsed, "{text}");
    read.facts
}

/// All that is read but where it stands, and that the file does as it is written.
fn all(facts: &SourceFacts) -> String {
    let limits: Vec<_> = facts.limits.iter().map(|one| &one.reason).collect();
    format!(
        "{:?}\n{:?}\n{:?}\n{:?}\n{limits:?}",
        facts.specifiers, facts.bindings, facts.member_sites, facts.sites
    )
}

fn calls(facts: &SourceFacts) -> Vec<&str> {
    let of = facts.member_sites.iter().map(|one| one.name.as_str());
    of.collect()
}

#[test]
fn the_same_tokens_say_the_same_whether_or_not_they_parse() {
    for name in NAMES {
        for body in BODIES {
            for around in [
                "fn f() { @ }",
                "#[cfg(test)] fn f() { @ }",
                "fn f() { vec![@] }",
            ] {
                let with = |body: &str| {
                    let call = format!("{name}!({body})");
                    read(&around.replace('@', &call))
                };
                // A `;` at the start is on nothing, and no expression begins with it.
                let (parses, does_not) = (with(body), with(&format!("; {body}")));
                assert_eq!(all(&parses), all(&does_not), "{name} {around} {body}");
            }
        }
    }
}

#[test]
fn no_path_no_call_and_no_value_is_read_and_the_macro_is_a_call() {
    for name in NAMES {
        for body in BODIES {
            let facts = read(&format!("fn f() {{ {name}!({body}); }}"));
            assert_eq!(calls(&facts), [format!("{name}!")], "{body}");
            assert!(facts.specifiers.is_empty(), "{body} {:?}", facts.specifiers);
            let mut of_calls = facts.sites.iter();
            assert!(
                !of_calls.any(|one| matches!(
                    one.subject,
                    MemberSubject::Calls | MemberSubject::Members
                )),
                "{body}"
            );
            let [limit] = facts.limits.as_slice() else {
                panic!("{body} {:?}", facts.limits);
            };
            let why = "so the paths and the calls in it are not read";
            assert!(limit.reason.ends_with(why), "{}", limit.reason);
            assert!(!limit.lost_path);
        }
    }
    // The same outside of it.
    let facts = read("fn f() { base::a(); x.unwrap(); }");
    assert_eq!(calls(&facts), ["a", "unwrap"]);
    assert_eq!(facts.specifiers, ["base"]);
}

#[test]
fn keywords_attributes_predicates_modules_and_strings_are_read() {
    let of = |text: &str| {
        let facts = read(text);
        let sites = facts.sites.iter();
        sites
            .map(|one| (one.subject, one.name.clone(), one.test))
            .collect::<Vec<_>>()
    };
    let found = of(
        "fn f() { quote!({ #[allow(x)] #[cfg(unix)] mod a { unsafe {} } \"s\" }, #[cfg(test)] #[b] { mod t {} }) }",
    );
    for (subject, name, test) in [
        (MemberSubject::Keywords, "unsafe", false),
        (MemberSubject::Attributes, "allow", false),
        (MemberSubject::Cfg, "unix", false),
        (MemberSubject::Modules, "a", false),
        // As among any tokens that do not parse, a `#[cfg(test)]` is on a `mod` and on nothing else.
        (MemberSubject::Attributes, "b", false),
        (MemberSubject::Modules, "t", true),
    ] {
        let one = (subject, name.to_owned(), test);
        assert!(found.contains(&one), "{one:?} in {found:?}");
    }
    assert!(!found.iter().any(|(_, name, _)| name == "async"));
}

#[test]
fn a_macro_goes_by_the_last_segment_of_its_path() {
    for (path, pulled) in [
        ("quote::quote", &["quote"][..]),
        ("::quote::quote", &["quote"]),
        ("syn::parse_quote", &["syn"]),
        ("std::stringify", &["std"]),
        ("r#quote", &[]),
        ("mine::quote", &[]),
    ] {
        let facts = read(&format!("fn f() {{ {path}!(base::a()); }}"));
        assert_eq!(facts.specifiers, pulled, "{path}");
        assert_eq!(calls(&facts).len(), 1, "{path}");
        // In the arguments of another that are no expressions.
        let facts = read(&format!(
            "fn f() {{ m! {{ @ {path}!(base::a()) log::b }} }}"
        ));
        let (last, before) = facts.specifiers.split_last().unwrap();
        assert_eq!(
            (before, last.as_str()),
            (pulled_owned(pulled).as_slice(), "log"),
            "{path}"
        );
    }
    // Under another name it is any macro.
    let facts = read("use quote::quote as q;\nfn f() { q!(base::a()); }");
    assert_eq!(facts.specifiers, ["quote", "base"]);
}

fn pulled_owned(of: &[&str]) -> Vec<String> {
    of.iter().map(|one| (*one).to_owned()).collect()
}

#[test]
fn one_in_the_arguments_of_another_macro_hides_only_its_own_body() {
    let facts = read("fn f() { vec![quote!(base::a()), log::c()]; }");
    assert_eq!(calls(&facts), ["vec!", "quote!", "c"]);
    assert_eq!(facts.specifiers, ["log"]);
    let facts = read("fn f() { vec![quote!(base::a()); log::n()]; }");
    assert_eq!(calls(&facts), ["vec!", "quote!", "n"]);
    assert_eq!(facts.specifiers, ["log"]);
}

/// The span runs where it is written. It is a limit that it is not read (#433).
#[test]
fn the_span_of_a_quote_spanned_is_not_read() {
    for name in ["quote_spanned", "parse_quote_spanned"] {
        let facts = read(&format!(
            "fn f() {{ {name}!(base::span().unwrap()=> log::a()); }}"
        ));
        assert_eq!(calls(&facts), [format!("{name}!")]);
        assert!(facts.specifiers.is_empty());
        assert_eq!(facts.limits.len(), 1);
    }
}

#[test]
fn an_empty_body_leaves_nothing_unread() {
    assert!(read("fn f() { quote!(); quote! {} }").limits.is_empty());
}

/// The body is not parsed, so only the parser of the file meets its depth.
#[test]
fn a_deep_body_is_read() {
    let body = format!("{}base::a(){}", "(".repeat(100), ")".repeat(100));
    let facts = read(&format!("fn f() {{ quote!({body}); }}"));
    assert!(facts.specifiers.is_empty());
}
