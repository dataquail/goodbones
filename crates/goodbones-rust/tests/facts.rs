//! The Rust pack's facts and resolution, rule by rule (ADR 3, "The fact model"), over a small
//! workspace held in memory.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::{
    Binding, BindingKind, DeclarationKind, MemberSubject, SiteKind, SourceFacts,
};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::ports::{DependencyKind, Language, ResolveScope, StatedTarget};
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const ROOT: &str = "[workspace]\nmembers = [\"crates/*\"]\n";

const APP: &str = r#"[package]
name = "app"

[dependencies]
todos-domain = { path = "../domain" }
gb = { package = "todos-domain", path = "../domain" }
serde = "1"
tokio-util = "0.7"
"#;

fn workspace() -> FileSystemFake {
    FileSystemFake::new(
        Vec::<String>::new(),
        &[
            ("Cargo.toml", ROOT),
            (
                "crates/domain/Cargo.toml",
                "[package]\nname = \"todos-domain\"\n",
            ),
            (
                "crates/domain/src/lib.rs",
                "pub mod todo;\npub mod ports;\n",
            ),
            (
                "crates/domain/src/todo/mod.rs",
                "pub mod root_ops;\npub mod id;\n",
            ),
            ("crates/domain/src/todo/root_ops.rs", "pub fn create() {}\n"),
            ("crates/domain/src/todo/id.rs", "pub struct TodoId;\n"),
            ("crates/domain/src/ports.rs", "pub mod acl;\n"),
            ("crates/domain/src/ports/acl.rs", ""),
            ("crates/app/Cargo.toml", APP),
            (
                "crates/app/src/lib.rs",
                "pub mod queries;\npub mod util;\npub mod inline { pub struct Thing; }\n#[path = \"elsewhere.rs\"] mod moved;\n",
            ),
            ("crates/app/src/util.rs", "pub struct Ledger;\n"),
            ("crates/app/src/queries.rs", "pub mod list;\n"),
            ("crates/app/src/queries/list.rs", ""),
            ("crates/app/src/stray.rs", ""),
            ("crates/app/notes/loose.rs", ""),
        ],
    )
}

const LIST: &str = "crates/app/src/queries/list.rs";

fn facts_of(fs: &FileSystemFake, file: &str, text: &str) -> SourceFacts {
    rust_language(fs).extractor().facts_of(file, text)
}

/// Every binding as `specifier symbol kind local`, in order.
fn edges(facts: &SourceFacts) -> Vec<String> {
    let mut out = Vec::new();
    for specifier in &facts.specifiers {
        let bindings = facts.bindings.get(specifier).cloned().unwrap_or_default();
        if bindings.is_empty() {
            out.push(specifier.clone());
        }
        for binding in bindings {
            let kind = match binding.kind {
                BindingKind::Named => "named",
                BindingKind::Namespace => "namespace",
                BindingKind::Default => "default",
            };
            out.push(format!(
                "{specifier} {} {kind}{}",
                binding.symbol,
                binding.local.map_or_default(|local| format!(" {local}"))
            ));
        }
    }
    out
}

fn reasons(facts: &SourceFacts) -> Vec<String> {
    facts.limits.iter().map(|one| one.reason.clone()).collect()
}

fn read(text: &str) -> SourceFacts {
    facts_of(&workspace(), LIST, text)
}

// The issue's five cases, which omni-template's xtask pins.

#[test]
fn a_fully_qualified_path_with_no_use_is_an_edge() {
    let facts = read("pub fn h() { todos_domain::todo::root_ops::create(); }\n");
    assert_eq!(edges(&facts), ["todos_domain::todo::root_ops create named"]);
    assert!(facts.limits.is_empty());
}

#[test]
fn an_alias_expands_to_what_it_names() {
    let facts = read("use todos_domain as d;\npub fn h() { d::todo::root_ops::create(); }\n");
    assert_eq!(
        edges(&facts),
        [
            "todos_domain * namespace d",
            "todos_domain::todo::root_ops create named"
        ]
    );
}

#[test]
fn a_glob_import_is_one_namespace_edge_and_what_it_brings_is_no_edge() {
    let facts = read("use todos_domain::todo::*;\npub fn h() { Unknown::new(); }\n");
    assert_eq!(edges(&facts), ["todos_domain::todo * namespace"]);
    assert!(facts.limits.is_empty());
}

#[test]
fn a_path_inside_vec_is_read() {
    let facts = read("pub fn h() { let _ = vec![todos_domain::todo::id::TodoId]; }\n");
    assert_eq!(edges(&facts), ["todos_domain::todo::id TodoId named"]);
}

#[test]
fn super_from_a_nested_module_climbs_from_the_module_at_the_position() {
    let facts = read(
        "use super::super::util::Ledger;\nmod inner { pub fn f() { super::super::super::util::Ledger::open(); } }\n",
    );
    assert_eq!(
        edges(&facts),
        [
            "crate::util Ledger named Ledger",
            "crate::util Ledger named"
        ]
    );
}

// ADR 3's binding table, row by row.

#[test]
fn the_binding_table() {
    let facts = read(
        "use crate::util::Ledger as L;\n\
         use crate::util::Ledger::new as mk;\n\
         use crate::util::{self as u};\n\
         use crate::util::*;\n\
         use crate::util::Ledger::*;\n\
         use serde::de::Deserialize;\n\
         use serde::Serialize;\n\
         extern crate serde as s;\n",
    );
    assert_eq!(
        edges(&facts),
        [
            "crate::util Ledger named L",
            "crate::util Ledger named",
            "crate::util * namespace u",
            "crate::util * namespace",
            "crate::util Ledger named",
            "serde de named",
            "serde Serialize named Serialize",
            "serde * namespace s",
        ]
    );
}

#[test]
fn a_mod_declaration_is_an_edge_parent_to_child() {
    let fs = workspace();
    let facts = facts_of(&fs, "crates/app/src/queries.rs", "pub mod list;\n");
    assert_eq!(edges(&facts), ["crate::queries::list * namespace list"]);
}

#[test]
fn a_renamed_dependency_is_spelled_by_its_identity() {
    let facts =
        read("use gb::todo::id::TodoId;\npub fn h() { todos_domain::todo::id::TodoId::new(); }\n");
    assert_eq!(
        edges(&facts),
        [
            "todos_domain::todo::id TodoId named TodoId",
            "todos_domain::todo::id TodoId named"
        ]
    );
}

#[test]
fn a_foreign_crate_is_split_at_its_root_by_its_package_name() {
    let facts = read(
        "pub fn h() { std::sync::Arc::new(1); tokio_util::sync::Token::new(); ::serde::Serialize::x(); }\n",
    );
    assert_eq!(
        edges(&facts),
        [
            "std sync named",
            "tokio_util sync named",
            "serde Serialize named"
        ]
    );
}

#[test]
fn a_module_held_in_this_file_is_no_edge() {
    let fs = workspace();
    let lib = facts_of(
        &fs,
        "crates/app/src/lib.rs",
        "pub struct Foo;\npub enum Kind { A }\nuse self::Kind::*;\npub fn f() { crate::Foo::new(); }\nmod inner { use super::Foo; }\n",
    );
    assert_eq!(edges(&lib), Vec::<String>::new());
    assert!(lib.limits.is_empty(), "{:?}", lib.limits);
}

#[test]
fn prelude_tool_and_primitive_names_are_no_edges() {
    let facts = read(
        "#[rustfmt::skip]\n#[expect(clippy::too_many_arguments)]\npub fn h(b: &[u8]) { let _ = Vec::<u8>::new(); let _ = String::from(\"x\"); let _ = Option::Some(1); let _ = u32::MAX; let _ = str::from_utf8(b); }\n",
    );
    assert!(edges(&facts).is_empty());
    assert!(facts.limits.is_empty(), "{:?}", facts.limits);
}

#[test]
fn self_and_generic_parameters_are_no_edges() {
    let facts = read(
        "pub struct S;\nimpl S { pub fn a() -> Self { Self::b() } fn b() -> Self { S } }\npub fn g<T: Default>() -> T { T::default() }\n",
    );
    assert!(edges(&facts).is_empty());
    assert!(facts.limits.is_empty(), "{:?}", facts.limits);
}

#[test]
fn scopes_follow_rust_not_source_order() {
    let facts = read(
        "pub fn f() { use crate::util::Ledger; Ledger::open(); }\n\
         pub fn g() { Ledger::close(); }\n\
         pub fn h() { Later::new(); }\n\
         use crate::util::Ledger as Later;\n\
         use crate::util::Ledger as Outer;\n\
         mod fresh { pub fn k() { Outer::x(); } }\n",
    );
    assert_eq!(
        edges(&facts),
        [
            "crate::util Ledger named Ledger",
            "crate::util Ledger named",
            "crate::util Ledger named",
            "crate::util Ledger named Later",
            "crate::util Ledger named Outer",
        ]
    );
    let limits = reasons(&facts);
    assert_eq!(limits.len(), 2, "{limits:?}");
    assert!(limits[0].contains("`Ledger::close`"));
    assert!(limits[1].contains("`Outer::x`"));
}

#[test]
fn an_unattributable_name_is_a_limit_never_an_edge() {
    let facts = read("pub fn h() { Mystery::call(); }\n");
    assert!(edges(&facts).is_empty());
    assert_eq!(facts.limits.len(), 1);
    assert_eq!((facts.limits[0].line, facts.limits[0].column), (1, 14));
}

#[test]
fn super_past_the_crate_root_is_a_limit() {
    let facts = read("pub fn h() { super::super::super::x::f(); }\n");
    assert!(edges(&facts).is_empty());
    assert!(reasons(&facts)[0].contains("climbs past the crate root"));
}

#[test]
fn cfg_test_items_are_skipped_but_an_out_of_line_test_module_is_still_an_edge() {
    let text =
        "#[cfg(test)]\nmod tests { use crate::util::Ledger; }\n#[cfg(test)]\nmod list_test;\n";
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            ("Cargo.toml", "[package]\nname = \"a\"\n"),
            ("src/lib.rs", text),
            ("src/list_test.rs", ""),
        ],
    );
    let facts = facts_of(&fs, "src/lib.rs", text);
    assert_eq!(edges(&facts), ["crate::list_test * namespace list_test"]);
    assert_eq!(
        reasons(&facts),
        ["an item under `#[cfg(test)]` is read only by a rule with `tests: true`"]
    );
}

#[test]
fn path_modules_and_include_are_unresolved_edges() {
    let fs = workspace();
    let language = rust_language(&fs);
    let lib = language.extractor().facts_of(
        "crates/app/src/lib.rs",
        "#[path = \"elsewhere.rs\"] mod moved;\ninclude!(\"generated.rs\");\n",
    );
    assert_eq!(
        edges(&lib),
        ["crate::moved * namespace moved", "generated.rs"]
    );
    let resolver = language
        .make_resolver("", &scope(JsRegex::new(r"\.rs$").unwrap()))
        .unwrap();
    let moved = resolver
        .resolve("crates/app/src/lib.rs", "crate::moved")
        .unwrap_err();
    assert!(moved.detail.contains("#[path]"), "{}", moved.detail);
    let included = resolver
        .resolve("crates/app/src/lib.rs", "generated.rs")
        .unwrap_err();
    assert!(included.detail.contains("include!"), "{}", included.detail);
}

#[test]
fn an_unparseable_macro_body_and_a_proc_macro_are_limits() {
    let facts = read(
        "#[derive(Debug, serde::Serialize)]\n#[serde(rename_all = \"camelCase\")]\npub struct S { pub a: u8 }\n#[tokio_util::main]\nasync fn main() {}\npub fn h() -> Vec<u8> { vec![0; 3] }\n",
    );
    let limits = reasons(&facts);
    assert_eq!(limits.len(), 3, "{limits:?}");
    assert!(limits[0].contains("derive `serde::Serialize`"));
    assert!(limits[1].contains("`#[tokio_util::main]`"));
    assert!(limits[2].contains("`vec!`"));
    // The attribute paths themselves are still read.
    assert_eq!(
        edges(&facts),
        ["serde Serialize named", "tokio_util main named"]
    );
}

#[test]
fn a_file_that_does_not_parse_has_empty_facts_and_a_limit() {
    let facts = read("pub fn (\n");
    assert!(facts.specifiers.is_empty());
    assert!(reasons(&facts)[0].starts_with("the file does not parse"));
    let fs = workspace();
    let language = rust_language(&fs);
    let unparsed = |text: &str| language.extractor().read(LIST, text).unparsed;
    assert!(unparsed("pub fn (\n"));
    // A macro is not looked into, which is a limit of the pack and no refusal.
    assert!(!unparsed("fn f() { odd![=> 1 1]; }\n"));
    assert!(!unparsed(""));
}

#[test]
fn an_orphan_takes_its_layout_path_and_a_file_under_no_root_none() {
    let fs = workspace();
    let orphan = facts_of(&fs, "crates/app/src/stray.rs", "use crate::util::Ledger;\n");
    assert_eq!(edges(&orphan), ["crate::util Ledger named Ledger"]);
    assert!(reasons(&orphan)[0].contains("no `mod` declaration reaches this file"));
    let loose = facts_of(
        &fs,
        "crates/app/notes/loose.rs",
        "use crate::util::Ledger;\nuse serde::Serialize;\n",
    );
    assert_eq!(edges(&loose), ["serde Serialize named Serialize"]);
    let limits = reasons(&loose);
    assert!(limits[0].contains("under no target root"));
    assert!(limits[1].contains("cannot be made crate-absolute"));
}

#[test]
fn export_sites_are_the_non_private_top_level_items() {
    let facts = read(
        "pub fn f() {}\npub(crate) struct S;\ntrait Private {}\npub trait T {}\npub enum E { A }\npub type A = u8;\npub const C: u8 = 1;\npub static V: u8 = 1;\npub mod m {}\npub use crate::util::Ledger as L;\npub use crate::util::*;\nimpl S { pub fn g() {} }\n",
    );
    let sites: Vec<(String, BindingKind, DeclarationKind, bool)> = facts
        .export_sites
        .iter()
        .map(|one| (one.name.clone(), one.kind, one.declares, one.reexport))
        .collect();
    let named = BindingKind::Named;
    assert_eq!(
        sites,
        [
            ("f".to_owned(), named, DeclarationKind::Function, false),
            ("S".to_owned(), named, DeclarationKind::Class, false),
            ("T".to_owned(), named, DeclarationKind::Interface, false),
            ("E".to_owned(), named, DeclarationKind::Enum, false),
            ("A".to_owned(), named, DeclarationKind::Type, false),
            ("C".to_owned(), named, DeclarationKind::Variable, false),
            ("V".to_owned(), named, DeclarationKind::Variable, false),
            ("m".to_owned(), named, DeclarationKind::Other, false),
            ("L".to_owned(), named, DeclarationKind::Other, true),
            (
                "*".to_owned(),
                BindingKind::Namespace,
                DeclarationKind::Other,
                true
            ),
        ]
    );
}

#[test]
fn member_sites_are_fields_trait_items_and_impl_items_and_calls_name_what_they_call() {
    let facts = read(
        "pub struct S { pub a: u8, b: u8 }\npub trait T { fn run(&self); type Out; const N: u8; }\nimpl S { pub fn new() -> Self { todo!() } }\nimpl T for Vec<u8> { fn run(&self) { self.len(); helper(); crate::util::make(); } type Out = u8; const N: u8 = 1; }\nfn helper() {}\n",
    );
    let members: Vec<String> = facts
        .member_sites
        .iter()
        .map(|one| {
            format!(
                "{} {}{}{}",
                match one.subject {
                    MemberSubject::Members => "member",
                    MemberSubject::Calls => "call",
                    MemberSubject::Keywords
                    | MemberSubject::Attributes
                    | MemberSubject::Cfg
                    | MemberSubject::Modules
                    | MemberSubject::Implementations
                    | MemberSubject::MacroNames
                    | MemberSubject::Literals => "word",
                },
                one.name,
                one.in_.as_ref().map_or_default(|in_| format!(" in {in_}")),
                one.declares
                    .map_or_default(|kind| format!(" {}", kind.as_str()))
            )
        })
        .collect();
    assert_eq!(
        members,
        [
            "member a in S class",
            "member b in S class",
            "member run in T interface",
            "member Out in T interface",
            "member N in T interface",
            "member new in S class",
            "call todo!",
            "member run in Vec other",
            "member Out in Vec other",
            "member N in Vec other",
            "call len",
            "call helper",
            "call make",
        ]
    );
}

fn scope(files: JsRegex) -> ResolveScope {
    ResolveScope {
        files,
        language: "rust".to_owned(),
        options: None,
    }
}

#[test]
fn it_resolves_each_kind_of_specifier() {
    let fs = workspace();
    let language = rust_language(&fs);
    let resolver = language
        .make_resolver("", &scope(JsRegex::new(r"\.rs$").unwrap()))
        .unwrap();
    let local = |specifier: &str| {
        resolver
            .resolve(LIST, specifier)
            .map(|one| (one.path, one.kind))
    };
    assert_eq!(
        local("crate::util"),
        Ok(("crates/app/src/util.rs".to_owned(), DependencyKind::Local))
    );
    assert_eq!(
        local("todos_domain::todo"),
        Ok((
            "crates/domain/src/todo/mod.rs".to_owned(),
            DependencyKind::Local
        ))
    );
    assert_eq!(
        local("std"),
        Ok(("std".to_owned(), DependencyKind::Builtin))
    );
    let external = resolver.resolve(LIST, "tokio_util").unwrap();
    assert_eq!(external.kind, DependencyKind::External);
    assert_eq!(external.package.as_deref(), Some("tokio-util"));
    assert_eq!(external.path, "tokio-util");
    assert!(resolver.resolve(LIST, "nowhere").is_err());
}

#[test]
fn a_scope_option_it_does_not_know_is_refused() {
    let fs = workspace();
    let language = rust_language(&fs);
    let mut bad = scope(JsRegex::new(r"\.rs$").unwrap());
    bad.options = Some(serde_json::json!({ "tsconfig": "x" }));
    assert!(language.make_resolver("", &bad).is_err());
    let mut missing = scope(JsRegex::new(r"\.rs$").unwrap());
    missing.options = Some(serde_json::json!({ "manifest": "nope/Cargo.toml" }));
    assert!(language.make_resolver("", &missing).is_err());
}

/// Each item as `kind name visibility`, a private one and an `impl` among them.
#[test]
fn items_are_every_top_level_item_with_its_visibility() {
    let facts = read(
        "pub fn f() {}\npub(crate) struct S;\nunion U { a: u8 }\nenum E {}\npub(super) trait T {}\ntype A = u8;\nconst _: () = ();\nstatic V: u8 = 1;\nmod m { fn inner() {} }\nuse a::{b, c as d, e as _, f::*};\npub use std::{};\nimpl T for &crate::S {}\nimpl [u8; 2] {}\nstd::thread_local! {}\nmacro_rules! n { () => {} }\n#[macro_export]\nmacro_rules! x { () => {} }\nextern crate alloc as z;\nextern {}\nextern \"system\" {}\nfn r#raw() {}\n#[cfg(test)]\nmod tests {}\n#[cfg(not(test))]\nfn real() {}\n",
    );
    let items: Vec<String> = facts
        .items
        .iter()
        .map(|one| {
            let visibility = one.visibility.map_or("-", |own| own.as_str());
            let test = if one.test { " test" } else { "" };
            format!("{} {} {visibility}{test}", one.item.as_str(), one.name)
        })
        .collect();
    assert_eq!(
        items,
        [
            "function f public",
            "struct S restricted",
            "union U private",
            "enum E private",
            "trait T restricted",
            "type A private",
            "constant _ private",
            "static V private",
            "module m private",
            "use b private",
            "use d private",
            "use _ private",
            "use * private",
            "use _ public",
            "impl S -",
            "impl _ -",
            "macro thread_local! -",
            "macroDefinition n private",
            "macroDefinition x public",
            "externCrate z private",
            "externBlock C -",
            "externBlock system -",
            "function raw private",
            "module tests private test",
            "function real private",
        ]
    );
}

/// `subject in.name kind`, for the names outside test code and those in it.
fn names(facts: &SourceFacts) -> (Vec<String>, Vec<String>) {
    let line = |subject: &str, in_: &Option<String>, name: &str, kind: Option<&str>| {
        let holder = in_.as_ref().map_or_default(|one| format!("{one}."));
        format!("{subject} {holder}{name} {}", kind.unwrap_or("-"))
    };
    let written = facts.member_sites.iter().map(|one| {
        let kind = one.kind.map(SiteKind::as_str);
        line(one.subject.as_str(), &one.in_, &one.name, kind)
    });
    // `values` has those.
    let sites = facts.sites.iter();
    let sites = sites.filter(|one| one.kind != Some(SiteKind::Value));
    let of_tests = sites.filter(|one| match one.subject {
        MemberSubject::Members | MemberSubject::Calls => true,
        MemberSubject::Keywords
        | MemberSubject::Attributes
        | MemberSubject::Cfg
        | MemberSubject::Modules
        | MemberSubject::Implementations
        | MemberSubject::MacroNames
        | MemberSubject::Literals => false,
    });
    let of_tests = of_tests.map(|one| {
        assert!(one.test);
        let kind = one.kind.map(SiteKind::as_str);
        line(one.subject.as_str(), &one.in_, &one.name, kind)
    });
    (written.collect(), of_tests.collect())
}

#[test]
fn a_name_has_the_kind_of_what_declares_or_calls_it() {
    let facts = read(
        "struct S { a: u8 }\ntrait T { type O; const N: u8; fn m(); }\nimpl S { const K: u8 = 1; fn g(&self) { f(); self.h(); S::i(); <S>::j(); ::std::k(); vec![]; } }\n",
    );
    let (written, of_tests) = names(&facts);
    assert_eq!(
        written,
        [
            "members S.a field",
            "members T.O type",
            "members T.N constant",
            "members T.m function",
            "members S.K constant",
            "members S.g function",
            "calls f function",
            "calls h method",
            "calls i path",
            "calls j path",
            "calls k path",
            "calls vec! macro",
        ]
    );
    assert!(of_tests.is_empty());
}

#[test]
fn test_code_gives_its_names_apart_and_no_edge() {
    let facts = read(
        "struct S { #[cfg(test)] a: u8, b: u8 }\ntrait T { #[cfg(test)] fn only() { x(); } }\nfn f() { #[cfg(test)] y(todos_domain::todo::id::TodoId); z(); }\n#[cfg(test)]\nmod tests {\n    use todos_domain::todo::*;\n    struct In { c: u8 }\n    fn g() { todos_domain::todo::root_ops::create(); include!(\"q.rs\"); }\n    mod deep;\n}\n",
    );
    let (written, of_tests) = names(&facts);
    assert_eq!(written, ["members S.b field", "calls z function"]);
    assert_eq!(
        of_tests,
        [
            "members S.a field",
            "members T.only function",
            "calls x function",
            "calls y function",
            "members In.c field",
            "calls create path",
            "calls include! macro",
        ]
    );
    assert!(
        edges(&facts)
            .iter()
            .all(|one| !one.contains("todos_domain"))
    );
    assert!(!edges(&facts).contains(&"q.rs".to_owned()));
}

/// The paths that are passed and not called, and `test` for one in test code.
fn values(facts: &SourceFacts) -> Vec<String> {
    let is_value = |kind: Option<SiteKind>| kind == Some(SiteKind::Value);
    assert!(!facts.member_sites.iter().any(|one| is_value(one.kind)));
    let sites = facts.sites.iter().filter(|one| is_value(one.kind));
    sites
        .map(|one| {
            assert_eq!(one.subject, MemberSubject::Calls);
            let test = if one.test { " test" } else { "" };
            format!("{}{test}", one.name)
        })
        .collect()
}

#[test]
fn a_qualified_path_that_is_no_callee_is_a_value() {
    for (text, expected) in [
        ("x.map(Option::unwrap);", &["unwrap"][..]),
        ("x.map(<Option<u8>>::unwrap);", &["unwrap"]),
        ("x.map(<T as Tr>::unwrap);", &["unwrap"]),
        ("x.map(::unwrap);", &["unwrap"]),
        ("x.map(Vec::<u8>::r#try);", &["try"]),
        ("let f = std::mem::swap;", &["swap"]),
        ("S { a: Self::x }; &W::v; return R::r;", &["x", "v", "r"]),
        // What is called is no value, but for one in parentheses, which is no call either.
        ("Option::unwrap(x); <A>::f(); ::k(); m::n!();", &[]),
        ("(Option::unwrap)(x);", &["unwrap"]),
        ("a::b(c::d)(e::f);", &["d", "f"]),
        ("x.map(drop::<u8>); (drop)(x);", &[]),
        // A bare name is nearly always a variable.
        ("f(x); x.map(swap); let y = x; <u8>::MAX.pow(x);", &["MAX"]),
        // So is a variant or a constant.
        ("let c = Color::Red; [0u8; S::LEN];", &["Red", "LEN"]),
        ("Color::Red.go();", &["Red"]),
        // A pattern, a type and the path of a literal are none.
        (
            "match c { Color::Red => {} S::MIN..=S::MAX => {} _ => {} }",
            &[],
        ),
        ("if let Some(Color::Red) = A::B {}", &["B"]),
        ("let x: a::T = a::T { b: 1 };", &[]),
        // In a macro they are read where the arguments parse as expressions.
        ("m!(\"\", A::a, n = B::b);", &["a", "b"]),
        ("vec![A::b; 3];", &[]),
        ("matches!(A::a, Color::Red);", &["a"]),
        ("matches!(x, Color::Red | S::MIN..=S::MAX);", &[]),
        ("std::matches!(x, Some(Color::Red));", &[]),
        ("matches!(A::a, Color::Red if x.map(B::b));", &["a", "b"]),
        ("matches!(x, Color::Red); f(A::a);", &["a"]),
        ("mine::matches!(x, Color::Red);", &["Red"]),
        ("assert_matches!(A::a, Color::Red);", &["a"]),
        (
            "std::debug_assert_matches!(x, Color::Red | Color::Blue);",
            &[],
        ),
        // The message of one is code.
        ("assert_matches!(x, Color::Red, \"{}\", B::b);", &["b"]),
        // Test code is told apart.
        ("#[cfg(test)] f(A::a); g(B::b);", &["a test", "b"]),
    ] {
        let facts = read(&format!("fn f() {{ {text} }}\n"));
        assert_eq!(values(&facts), expected, "{text}");
    }
    for (text, expected) in [
        ("const X: fn() = A::b;\n", &["b"][..]),
        ("enum E { A = V::W }\n", &["W"]),
        ("fn f() -> [u8; L::M] { [0; 2] }\n", &["M"]),
        (
            "#[a(Option::unwrap)]\n#[b = Option::unwrap]\nstruct S;\n",
            &[],
        ),
        ("use std::mem::swap;\n", &[]),
    ] {
        assert_eq!(values(&read(text)), expected, "{text}");
    }
}

/// The calls of a file are what they were, with what is written on one and in one.
#[test]
fn a_value_moves_no_call() {
    let facts = read(
        "fn f() { #[a] g(#[b] A::a(), x.h(B::b)); #[cfg(test)] C::c(D::d); matches!(x, Some(Color::Red)); (E::e)(i()); }\n",
    );
    let (written, of_tests) = names(&facts);
    assert_eq!(
        written,
        [
            "calls g function",
            "calls a path",
            "calls h method",
            "calls matches! macro",
            "calls Some function",
            "calls i function",
        ]
    );
    assert_eq!(of_tests, ["calls c path"]);
    assert_eq!(values(&facts), ["b", "d test", "e"]);
    let attributes = facts
        .sites
        .iter()
        .filter(|one| one.subject == MemberSubject::Attributes);
    let attributes: Vec<&str> = attributes.map(|one| one.name.as_str()).collect();
    assert_eq!(attributes, ["a", "b", "cfg"]);
}

/// Each name pulled from a foreign crate or a builtin, by its whole path.
fn pulled(text: &str) -> Vec<String> {
    let facts = read(text);
    let named = |specifier: &str| {
        let pulled = facts.pulled(specifier);
        let paths = pulled.bindings.iter().map(Binding::whole_path);
        let paths = paths.map(|path| format!("{specifier}#{path}"));
        paths.collect::<Vec<_>>()
    };
    let mut out: Vec<String> = Vec::new();
    for specifier in &facts.specifiers {
        for one in named(specifier) {
            if !out.contains(&one) {
                out.push(one);
            }
        }
    }
    out
}

#[test]
fn a_name_from_a_foreign_crate_has_its_whole_path() {
    for (text, expected) in [
        ("use std::fs;", vec!["std#fs"]),
        ("use std::fs::read as r;", vec!["std#fs::read"]),
        ("use std::io::{self, Read};", vec!["std#io", "std#io::Read"]),
        ("use std::fs::*;", vec![r"std#fs::\*"]),
        ("use std::*;", vec![r"std#\*"]),
        ("use std as s;", vec!["std#*"]),
        (
            "use serde::de as d;\nfn f() { d::value::Error::new(); }",
            vec!["serde#de", "serde#de::value::Error::new"],
        ),
    ] {
        assert_eq!(pulled(text), expected, "{text}");
    }
}

/// The modules of `std` are in no file of the repository, and it is known which names are ones.
#[test]
fn a_module_of_std_in_scope_is_what_a_path_begins_with() {
    for (text, expected) in [
        (
            "use std::time;\nfn f() { time::Instant::now(); }",
            vec!["std#time", "std#time::Instant::now"],
        ),
        (
            "use std::os::unix::fs;\nfn f() { fs::symlink(); }",
            vec!["std#os::unix::fs", "std#os::unix::fs::symlink"],
        ),
    ] {
        assert_eq!(pulled(text), expected, "{text}");
    }
}

/// A name is refused for its form alone, or for what the repository's own `Cargo.toml` files say,
/// and never because nothing depends on the package.
#[test]
fn a_package_that_no_import_can_name_is_misnamed() {
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            ("Cargo.toml", ROOT),
            (
                "crates/one/Cargo.toml",
                "[package]\nname = \"one\"\n[dependencies]\nrand = { package = \"rand_core\", version = \"1\" }\nold = { package = \"tokio-util\", version = \"1\" }\n",
            ),
            ("crates/one/src/lib.rs", ""),
            (
                "crates/two/Cargo.toml",
                "[package]\nname = \"two\"\n[dependencies]\nrand = \"1\"\n",
            ),
            ("crates/two/src/lib.rs", ""),
        ],
    );
    let language = rust_language(&fs);
    let everywhere = scope(JsRegex::new("").unwrap());
    let resolver = language.make_resolver("", &everywhere).unwrap();
    let misnamed = |package| {
        let named = StatedTarget::External {
            package,
            path: None,
        };
        resolver.misnamed("crates/one/src/lib.rs", named)
    };
    for package in ["rand", "rand_core", "tokio-util", "nothing-takes-it"] {
        assert_eq!(misnamed(package), None, "{package}");
    }
    for (package, why) in [
        ("tokio_util", "is `tokio-util`"),
        ("old", "is `tokio-util`"),
        ("two", "Write `match: crates/two/src/lib.rs`"),
        ("std", "comes with the compiler"),
        ("a*", "is not a package's name"),
    ] {
        let said = misnamed(package).unwrap_or_default();
        assert!(said.contains(why), "{package}: {said}");
    }
}

#[test]
fn a_macro_in_test_code_that_is_not_read_is_a_limit_as_elsewhere() {
    let body = "fn k() { tokio::select! { x = secret() => {}, } include!(\"q.rs\"); }\nmacro_rules! m { () => { secret() } }\n";
    let elsewhere = reasons(&read(body));
    let in_test = reasons(&read(&format!("#[cfg(test)]\nmod tests {{\n{body}}}\n")));
    assert_eq!(
        in_test,
        [
            "an item under `#[cfg(test)]` is read only by a rule with `tests: true`",
            "the body of `select!` does not parse as comma-separated expressions, so the paths in it are not read, and of its calls no bare `name(..)` is",
            "`include!` in test code is not followed",
            "`macro_rules! m` is a pattern: what its arms name is not read",
        ]
    );
    // Elsewhere they are the same two, but that some paths are read.
    for start in [
        "the body of `select!` does not",
        "`macro_rules! m` is a pattern: ",
    ] {
        for limits in [&elsewhere, &in_test] {
            assert_eq!(
                limits.iter().filter(|one| one.starts_with(start)).count(),
                1
            );
        }
    }
}

#[test]
fn an_item_that_the_parser_keeps_as_written_may_be_in_test_code() {
    let facts = read("#[cfg(test)]\npub macro m() {}\npub macro n() {}\n");
    let items: Vec<_> = facts
        .items
        .iter()
        .map(|one| (one.item.as_str(), one.test))
        .collect();
    assert_eq!(items, [("other", true), ("other", false)]);
}

/// What a file of its own crate pulls and cannot say, where the index has read that very text.
fn pulled_on_disk(text: &str) -> (Vec<String>, Vec<String>) {
    pulled_beside(text, text)
}

/// The same, where the root holds `root` and the text is read as a file that nothing declares.
fn pulled_undeclared(text: &str) -> (Vec<String>, Vec<String>) {
    pulled_beside("macro_rules! feat { () => { mod o; } }\nfeat!();", text)
}

fn pulled_beside(root: &str, text: &str) -> (Vec<String>, Vec<String>) {
    let file = if root == text {
        "src/lib.rs"
    } else {
        "src/o.rs"
    };
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"one\"\n[dependencies]\nserde = \"1\"\ntokio = \"1\"\n",
            ),
            ("src/lib.rs", root),
            ("src/o.rs", text),
            ("src/zz/child.rs", "pub struct Leaf;\n"),
        ],
    );
    let facts = facts_of(&fs, file, text);
    let mut out = Vec::new();
    for specifier in &facts.specifiers {
        for binding in facts.pulled(specifier).bindings {
            out.push(format!("{specifier}#{}", binding.whole_path()));
        }
    }
    (out, reasons(&facts))
}

#[test]
fn a_path_into_the_file_itself_is_what_the_use_it_lands_on_names() {
    for (text, expected) in [
        (
            "use serde::de as d;\nmod zz { use super::*; fn a() { d::X::new(); } }",
            vec!["serde#de", "serde#de::X::new"],
        ),
        (
            "use serde::de as d;\nmod zz { use super::d as e; fn a() { e::X::new(); } }",
            vec!["serde#de", "serde#de", "serde#de::X::new"],
        ),
        // A `use` that is written under a `cfg` is one of several.
        (
            "#[cfg(a)]\nuse serde::de as d;\n#[cfg(b)]\nuse tokio::io as d;\nfn a() { self::d::x(); }",
            vec!["serde#de", "serde#de::x", "tokio#io", "tokio#io::x"],
        ),
        // Into the file of a module that is declared in one written here.
        (
            "mod zz { pub mod child; }\nfn a() { zz::child::Leaf::new(); }",
            vec!["crate::zz::child#*", "crate::zz::child#Leaf::new"],
        ),
        // What is declared here is of no other file.
        (
            "struct T;\nmod zz { use super::*; pub struct U; fn a() { T::new(); super::T::new(); } }\nfn b() { zz::U::new(); }",
            vec![],
        ),
        // Two that name each other name nothing.
        (
            "use self::b as a;\nuse self::a as b;\nfn f() { self::a::c(); }",
            vec![],
        ),
    ] {
        assert_eq!(pulled_on_disk(text).0, expected, "{text}");
    }
}

/// A module that a macro makes up is in no tree, and the file says all that it says in one.
#[test]
fn a_file_that_no_declaration_reaches_is_followed_through_its_own_uses() {
    for (text, expected) in [
        (
            "mod drop;\npub use std::mem::drop;\nfn f() { self::drop::Q::n(); }",
            vec!["std#mem::drop"],
        ),
        (
            "mod time { pub use std::time::Instant; pub fn time() {} }\npub use self::time::time;\nfn f() { self::time::Instant::now(); }",
            vec!["std#time::Instant", "std#time::Instant::now"],
        ),
        (
            "pub use std::time as t;\nmod zz { use super::*; fn f() { t::Instant::now(); mod yy { use super::super::*; fn g() { t::a(); } } } }",
            vec!["std#time", "std#time::Instant::now", "std#time::a"],
        ),
    ] {
        let (edges, limits) = pulled_undeclared(text);
        assert_eq!(edges, expected, "{text}");
        let (own, rest): (Vec<_>, Vec<_>) = limits
            .into_iter()
            .partition(|one| one.contains("one that a macro makes up is not seen"));
        assert_eq!(own.len(), 1);
        assert!(
            rest.iter().all(|one| one.contains("`mod drop;`")),
            "{rest:?}"
        );
    }
    let (edges, limits) = pulled_undeclared(
        "mod time;\npub use self::time::time;\nfn f() { time(); time::Q::n(); self::time::Q::n(); }",
    );
    assert_eq!(edges, Vec::<String>::new());
    assert!(
        !limits.iter().any(|one| one.contains("too many")),
        "{limits:?}"
    );
}

/// A module and a value of one name are two names, unless a `cfg` picks between them.
#[test]
fn a_module_leaves_the_use_beside_it_the_name_of_a_value() {
    for (text, expected) in [
        (
            "mod now { pub struct Q; }\npub use std::mem::drop as now;\nfn f() { now::Q::n(); self::now::Q::n(); }",
            vec!["std#mem::drop"],
        ),
        (
            "#[cfg(a)]\nmod t { pub struct Instant; }\n#[cfg(b)]\nuse std::time as t;\nfn f() { self::t::Instant::now(); }",
            vec!["std#time", "std#time::Instant::now"],
        ),
        (
            "mod o {\n#[cfg(a)]\npub mod t { pub mod u {} }\n#[cfg(b)]\npub use std::time as t;\n}\nfn f() { o::t::u::now(); }",
            vec!["std#time", "std#time::u::now"],
        ),
    ] {
        assert_eq!(pulled_on_disk(text).0, expected, "{text}");
    }
}

#[test]
fn a_module_written_in_a_body_is_followed_and_hides_no_other() {
    let now = "std#time::Instant::now";
    let whole = "std#time::Instant";
    for (text, expected) in [
        (
            "fn f() { mod m { pub use std::time::Instant as I; } m::I::now(); }",
            vec![whole, now],
        ),
        (
            "fn f() { mod m { pub use std::time as t; } use m::*; t::Instant::now(); }",
            vec!["std#time", now],
        ),
        (
            "mod m { pub use std::time::Instant as I; }\nfn f() { mod m { pub struct I; } m::I::now(); }",
            vec![whole],
        ),
        (
            "mod m { pub use std::time::Instant as I; }\nfn f() { mod m { pub struct I; } self::m::I::now(); }",
            vec![whole, now],
        ),
        (
            "mod m { pub struct I; }\nfn f() { mod m { pub use std::time::Instant as I; } }\nfn g() { m::I::now(); }",
            vec![whole],
        ),
    ] {
        assert_eq!(pulled_on_disk(text).0, expected, "{text}");
    }
}

#[test]
fn what_leads_to_one_crate_or_to_no_name_is_no_limit() {
    for text in [
        "extern crate alloc;\nmod m { use super::*; fn f() { alloc::vec::Vec::new(); } }",
        "use serde;\nmod m { use super::*; fn f() { serde::a::b(); } }",
        "pub use std;\nmod m { use super::*; mod n { use super::*; fn f() { std::time::now(); } } }",
        "pub use dec::Foo;\nmod dec { use super::*; make_type!(Foo); fn f() { super::Foo::new(); } }",
        "feat! { mod time; }\npub use self::time::time;\nfn f() { self::time::Q::n(); }",
    ] {
        let limits = pulled_on_disk(text).1;
        let doubts = ["either the crate", "too many"];
        let is_doubt = |one: &&String| doubts.iter().any(|doubt| one.contains(doubt));
        assert_eq!(limits.iter().find(is_doubt), None, "{text}");
    }
}

#[test]
fn a_name_that_a_glob_of_the_file_or_a_crate_may_be_is_a_limit() {
    let text = "use serde::x as tokio;\nmod zz { use super::*; fn a() { tokio::y::z(); } }";
    let (edges, limits) = pulled_on_disk(text);
    assert_eq!(edges, ["serde#x", "tokio#y::z"]);
    assert_eq!(limits.len(), 1, "{limits:?}");
    assert!(limits[0].contains("either the crate `tokio` or the name"));
}

#[test]
fn a_module_in_a_file_is_part_of_the_path_and_not_of_the_name() {
    let bindings = |text: &str| {
        let facts = read(text);
        let of = facts.bindings.values().flatten().cloned();
        of.map(|one| (one.symbol.clone(), one.whole_path(), one.declares))
            .collect::<Vec<_>>()
    };
    let said = |symbol: &str, path: &str, declares| (symbol.to_owned(), path.to_owned(), declares);
    assert_eq!(
        bindings("use crate::inline::Thing;"),
        [said("Thing", "inline::Thing", false)]
    );
    assert_eq!(bindings("use crate::inline;"), [said("*", "inline", false)]);
    assert_eq!(
        bindings("use crate::inline::*;"),
        [said("*", r"inline::\*", false)]
    );
}
