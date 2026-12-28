//! The strings of a file (ADR 7), each by its value, its kind and the attribute that holds it.
#![forbid(unsafe_code)]

use goodbones_core::kernel::facts::MemberSubject;
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::load::{LoadPolicyInput, load_policy};
use goodbones_core::ports::{FactExtractor, Language};
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::rust_language;

const FILE: &str = "src/lib.rs";

fn over<T>(text: &str, read: impl Fn(&dyn FactExtractor) -> T) -> T {
    let manifest = "[package]\nname = \"app\"\n";
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[("Cargo.toml", manifest), (FILE, text)],
    );
    read(rust_language(&fs).extractor())
}

/// `kind value`, with ` in x` and ` test`.
fn strings(text: &str) -> Vec<String> {
    let read = over(text, |one| one.read_with_literals(FILE, text));
    assert!(!read.unparsed, "{text}");
    let sites = read.facts.sites.iter();
    sites
        .filter(|one| one.subject == MemberSubject::Literals)
        .map(|one| {
            let kind = one.kind.map_or("-", |kind| kind.as_str());
            let holder = one.in_.as_ref();
            let holder = holder.map_or_else(String::new, |holder| format!(" in {holder}"));
            let test = if one.test { " test" } else { "" };
            format!("{kind} {}{holder}{test}", one.name)
        })
        .collect()
}

const CASES: &[(&str, &[&str])] = &[
    ("const A: &str = \"a\\n\\u{62}\";", &["code a\nb"]),
    ("const A: &str = r#\"a\"b\\n\"#;", &["code a\"b\\n"]),
    ("const A: &[u8] = b\"a\";", &[]),
    ("const A: &[u8] = br\"a\";", &[]),
    ("const A: &std::ffi::CStr = c\"a\";", &[]),
    ("fn f(a: char) { a == 'b'; }", &[]),
    (
        "fn f(a: &str) { match a { \"x\" => {} _ => {} } }",
        &["code x"],
    ),
    ("extern \"C\" fn f() {}", &["code C"]),
    // A macro's strings are read once, whether or not its arguments are expressions.
    (
        "fn f() { p!(\"a\", g!(\"b\"), h(\"c\")); }",
        &["code a", "code b", "code c"],
    ),
    ("fn f() { p!{ a => \"a\"; [b\"b\"] } }", &["code a"]),
    ("fn f() { include!(\"a.rs\"); }", &["code a.rs"]),
    (
        "macro_rules! m { (\"a\") => { \"b\" } }",
        &["code a", "code b"],
    ),
    (
        "m! { #[a(\"b\")] /// c\n struct S; }",
        &["code b", "code  c"],
    ),
    (
        "/// a\n/// b\nstruct S;",
        &["doc  a in doc", "doc  b in doc"],
    ),
    (
        "#[link_section = \"a\"] #[unsafe(link_section = \"b\")] #[unsafe(c::d(\"e\"))] fn f() {}",
        &[
            "nameValue a in link_section",
            "list b in link_section",
            "list e in c::d",
        ],
    ),
    ("#[unsafe(= \"a\")] fn f() {}", &["list a in unsafe"]),
    ("//! a\n", &["doc  a in doc"]),
    ("// a\n/* b */\n", &[]),
    (
        "#[doc = concat!(\"a\", \"b\")] struct S;",
        &["doc a in doc", "doc b in doc"],
    ),
    (
        "#[deprecated = \"a\"] struct S;",
        &["nameValue a in deprecated"],
    ),
    (
        "#[a::b(c = \"d\", e(\"f\"))] struct S;",
        &["list d in a::b", "list f in a::b"],
    ),
    (
        "#[cfg_attr(unix, doc = \"a\")] struct S;",
        &["list a in cfg_attr"],
    ),
    (
        "#[cfg_attr(test, doc = \"a\")] struct S;",
        &["list a in cfg_attr test"],
    ),
    (
        "#[cfg_attr(unix, a = \"b\", cfg_attr(test, doc = \"c\", unsafe(d = \"e\")))] struct S;",
        &[
            "list b in cfg_attr",
            "list c in cfg_attr test",
            "list e in cfg_attr test",
        ],
    ),
    (
        "#[cfg_attr(test, cfg_attr(unix, doc = \"a\"))] struct S;",
        &["list a in cfg_attr test"],
    ),
    ("struct S { #[a(\"b\")] c: u8 }", &["list b in a"]),
    (
        "#[cfg(test)] mod t { const A: &str = \"a\"; }",
        &["code a test"],
    ),
    (
        "fn f() { #[cfg(test)] let a = \"a\"; g(\"b\"); }",
        &["code a test", "code b"],
    ),
    // Syntax that syn keeps as it is written.
    ("pub macro m() { \"a\" }", &["code a"]),
];

#[test]
fn each_string_once_with_its_kind() {
    for (text, expected) in CASES {
        assert_eq!(strings(text), *expected, "{text}");
    }
}

#[test]
fn a_reading_that_does_not_ask_has_none_and_is_else_the_same() {
    for (text, _) in CASES {
        let plain = over(text, |one| one.read(FILE, text)).facts;
        let mut full = over(text, |one| one.read_with_literals(FILE, text)).facts;
        let is_literal = |subject| subject == MemberSubject::Literals;
        assert!(!plain.sites.iter().any(|one| is_literal(one.subject)));
        full.sites.retain(|one| !is_literal(one.subject));
        assert_eq!(plain, full, "{text}");
    }
}

/// A policy reads them for a rule over them, and for no other.
#[test]
fn a_policy_reads_them_only_where_a_rule_asks() {
    let source = "const A: &str = \"@a\";";
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n"),
            (FILE, source),
        ],
    );
    let rust = rust_language(&fs);
    let languages: Vec<&dyn Language> = vec![&rust];
    let over_strings = r#"subject: literals, extract: { find: { regex: "@a", as: "@a" } }, probe: { source: 'const A: &str = "@a";', name: "@a" }"#;
    for (rule, asks) in [("subject: calls", false), (over_strings, true)] {
        let text = format!(
            "resolve: {{ scopes: [{{ files: \"\", language: rust }}] }}\ntree: {{ src/: {{ layout: open, members: [{{ message: m, {rule} }}] }} }}\n"
        );
        let manifest = parse_yaml(&text).unwrap().value;
        let policy = load_policy(&LoadPolicyInput {
            repo_root: "/repo",
            config_path: "/repo/architecture.yaml",
            manifest: &manifest,
            locate: None,
            languages: &languages,
            file_system: &fs,
            extensions: &[],
            uninstalled: &[],
            now: 0.0,
        });
        let policy = policy.unwrap_or_else(|error| panic!("{error}"));
        let sites = policy.extractor().read(FILE, source).facts.sites;
        assert_eq!(!sites.is_empty(), asks, "{rule}");
    }
}
