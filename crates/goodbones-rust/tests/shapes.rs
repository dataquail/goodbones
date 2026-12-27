//! Shapes of workspace and source the index, the facts and the resolver must agree on, each a
//! small repository held in memory: every file is read and every edge resolved, as `check` does.

#![forbid(unsafe_code)]

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::ports::{FileSystem, Language, ResolveScope};
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::{decode_rust_scope_options, rust_language};

/// What one file reads as: each edge as `specifier symbol -> target`, then what it could not see.
struct Seen {
    edges: Vec<String>,
    limits: Vec<String>,
    members: Vec<String>,
}

fn see_under(manifest: &str, files: &[(&str, &str)], file: &str) -> Seen {
    let fs = FileSystemFake::new(Vec::<String>::new(), files);
    let language = rust_language(&fs);
    let resolver = JsRegex::new("")
        .map_err(|error| error.to_string())
        .and_then(|any| {
            language
                .make_resolver(
                    "",
                    &ResolveScope {
                        files: any,
                        language: "rust".to_owned(),
                        options: Some(serde_json::json!({ "manifest": manifest })),
                    },
                )
                .map_err(|error| error.to_string())
        });
    let text = fs.read_text(file).unwrap_or_default();
    let facts = language.extractor().facts_of(file, &text);
    let mut edges = Vec::new();
    for specifier in &facts.specifiers {
        let target = match &resolver {
            Ok(resolver) => resolver
                .resolve(file, specifier)
                .map_or_else(|_| "unresolved".to_owned(), |found| found.path),
            Err(error) => error.clone(),
        };
        let symbols: Vec<String> = facts
            .bindings
            .get(specifier)
            .into_iter()
            .flatten()
            .map(|one| one.symbol.clone())
            .collect();
        edges.push(format!("{specifier} {} -> {target}", symbols.join(",")));
    }
    Seen {
        edges,
        limits: facts.limits.iter().map(|one| one.reason.clone()).collect(),
        members: facts
            .member_sites
            .iter()
            .map(|one| one.name.clone())
            .collect(),
    }
}

fn see(files: &[(&str, &str)], file: &str) -> Seen {
    see_under("Cargo.toml", files, file)
}

/// One package `a` depending on `log`, `anyhow`, `serde` and `tracing`, with `lib.rs` as given
/// and modules beside it.
fn package(lib: &str, modules: &[(&str, &str)]) -> Seen {
    let mut files = vec![
        (
            "Cargo.toml",
            "[package]\nname = \"a\"\n[dependencies]\nlog = \"1\"\nanyhow = \"1\"\nserde = \"1\"\ntracing = \"1\"\n",
        ),
        ("src/lib.rs", lib),
    ];
    files.extend(modules.iter().copied());
    see(&files, "src/lib.rs")
}

#[test]
fn an_unrenamed_dependency_is_written_by_its_library_name() {
    let files = |dependency: &'static str, source: &'static str| {
        [
            ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"foo\"]\n"),
            (
                "foo/Cargo.toml",
                "[package]\nname = \"foo-core\"\n[lib]\nname = \"foo\"\n",
            ),
            ("foo/src/lib.rs", "pub mod a;\n"),
            ("foo/src/a.rs", "pub struct X;\n"),
            ("app/Cargo.toml", dependency),
            ("app/src/lib.rs", source),
        ]
    };
    let plain = "[package]\nname = \"app\"\n[dependencies]\nfoo-core = { path = \"../foo\" }\n";
    let seen = see(&files(plain, "use foo::a::X;\n"), "app/src/lib.rs");
    assert_eq!(seen.edges, ["foo::a X -> foo/src/a.rs"]);
    // Renamed, the key is the name, whatever the library is called.
    let renamed = "[package]\nname = \"app\"\n[dependencies]\nbar = { package = \"foo-core\", path = \"../foo\" }\n";
    let seen = see(&files(renamed, "use bar::a::X;\n"), "app/src/lib.rs");
    assert_eq!(seen.edges, ["foo::a X -> foo/src/a.rs"]);
}

#[test]
fn what_a_cfg_attr_applies_is_read() {
    let seen = package(
        "#[cfg_attr(feature = \"serde\", derive(serde::Serialize), cfg_attr(unix, tracing::instrument))]\npub struct S;\n",
        &[],
    );
    assert_eq!(
        seen.edges,
        ["serde Serialize -> serde", "tracing instrument -> tracing"]
    );
    assert_eq!(seen.limits.len(), 2, "{:?}", seen.limits);
    assert!(seen.limits[0].contains("derive `serde::Serialize`"));
    assert!(seen.limits[1].contains("`#[tracing::instrument]`"));
    // Under test alone, it is skipped as a test item is.
    let seen = package(
        "#[cfg_attr(test, derive(serde::Serialize))]\npub struct S;\n",
        &[],
    );
    assert!(seen.edges.is_empty());
    assert_eq!(
        seen.limits,
        ["what `#[cfg_attr(test, …)]` applies is not read"]
    );
}

#[test]
fn self_super_climbs() {
    let seen = see(
        &[
            ("Cargo.toml", "[package]\nname = \"a\"\n"),
            ("src/lib.rs", "mod b;\nmod util;\n"),
            (
                "src/b.rs",
                "use self::super::util::log;\nmod c { use self::super::super::util::x; }\n",
            ),
            ("src/util.rs", ""),
        ],
        "src/b.rs",
    );
    assert_eq!(seen.edges, ["crate::util log,x -> src/util.rs"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn a_target_path_is_normalized() {
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"a\"\n[lib]\npath = \"./src/lib.rs\"\n[[bin]]\nname = \"t\"\npath = \"./src/../src/bin/t.rs\"\n",
        ),
        ("src/lib.rs", "mod b;\nmod c;\n"),
        ("src/b.rs", "use crate::c::X;\n"),
        ("src/c.rs", ""),
        ("src/bin/t.rs", "use a::X;\n"),
    ];
    let seen = see(&files, "src/b.rs");
    assert_eq!(seen.edges, ["crate::c X -> src/c.rs"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
    let seen = see(&files, "src/bin/t.rs");
    assert_eq!(seen.edges, ["a X -> src/lib.rs"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn a_scopes_manifest_path_is_normalized() {
    let files = [
        ("backend/Cargo.toml", "[package]\nname = \"a\"\n"),
        ("backend/src/lib.rs", "mod b;\nmod c;\n"),
        ("backend/src/b.rs", "use crate::c::X;\n"),
        ("backend/src/c.rs", ""),
    ];
    let seen = see_under("./backend/Cargo.toml", &files, "backend/src/b.rs");
    assert_eq!(seen.edges, ["crate::c X -> backend/src/c.rs"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
    let outside = ResolveScope {
        files: JsRegex::new("").unwrap(),
        language: "rust".to_owned(),
        options: Some(serde_json::json!({ "manifest": "../Cargo.toml" })),
    };
    let refused = decode_rust_scope_options(&outside).unwrap_err();
    assert!(refused.detail.contains("not a path inside the repository"));
}

#[test]
fn a_crates_own_dependency_comes_before_an_unrelated_member_of_the_same_name() {
    let seen = see(
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            (
                "crates/app/Cargo.toml",
                "[package]\nname = \"app\"\n[dependencies]\nutil = \"1\"\n",
            ),
            ("crates/app/src/lib.rs", "use util::X;\n"),
            ("crates/util/Cargo.toml", "[package]\nname = \"util\"\n"),
            ("crates/util/src/lib.rs", ""),
        ],
        "crates/app/src/lib.rs",
    );
    assert_eq!(seen.edges, ["util X -> util"]);
}

#[test]
fn what_follows_a_bare_type_is_no_path_of_its_own() {
    let seen = package(
        "pub fn f() { <u8>::log(1); <str>::len(\"x\"); <Vec<log::Level>>::new(); <u8 as serde::Ser>::go(); }\n",
        &[],
    );
    assert_eq!(seen.edges, ["log Level -> log", "serde Ser -> serde"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn a_raw_identifier_is_the_name_it_spells() {
    let files = [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "mod r#type;\nmod b;\n"),
        ("src/type.rs", "pub struct Z;\n"),
        ("src/b.rs", "use crate::r#type::Z;\n"),
    ];
    assert_eq!(
        see(&files, "src/lib.rs").edges,
        ["crate::type * -> src/type.rs", "crate::b * -> src/b.rs"]
    );
    assert_eq!(
        see(&files, "src/b.rs").edges,
        ["crate::type Z -> src/type.rs"]
    );
    let seen = see(&files, "src/type.rs");
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn the_cfg_variants_of_a_module_are_all_read() {
    for lib in [
        "#[cfg(feature = \"x\")]\nmod imp;\n#[cfg(not(feature = \"x\"))]\nmod imp { mod deep; pub fn f() {} }\nmod user;\n",
        "#[cfg(not(feature = \"x\"))]\nmod imp { mod deep; pub fn f() {} }\n#[cfg(feature = \"x\")]\nmod imp;\nmod user;\n",
    ] {
        let files = [
            ("Cargo.toml", "[package]\nname = \"a\"\n"),
            ("src/lib.rs", lib),
            ("src/imp.rs", "pub fn f() {}\n"),
            ("src/imp/deep.rs", ""),
            (
                "src/user.rs",
                "use crate::imp::f;\nuse crate::imp::deep::g;\n",
            ),
        ];
        let mut lib = see(&files, "src/lib.rs");
        lib.edges.sort();
        assert_eq!(
            lib.edges,
            [
                "crate::imp * -> src/imp.rs",
                "crate::imp::deep * -> src/imp/deep.rs",
                "crate::user * -> src/user.rs"
            ]
        );
        assert!(lib.limits.is_empty(), "{:?}", lib.limits);
        assert_eq!(
            see(&files, "src/user.rs").edges,
            [
                "crate::imp f -> src/imp.rs",
                "crate::imp::deep g -> src/imp/deep.rs"
            ]
        );
        assert!(see(&files, "src/imp.rs").limits.is_empty());
    }
}

#[test]
fn a_path_variant_beside_a_file_is_a_limit_and_alone_is_unresolved() {
    let seen = package(
        "#[cfg(unix)]\nmod sys;\n#[cfg(windows)]\n#[path = \"win.rs\"]\nmod sys;\n",
        &[("src/sys.rs", "")],
    );
    assert_eq!(seen.edges, ["crate::sys *,* -> src/sys.rs"]);
    assert!(seen.limits[0].contains("the one `#[path]` names is not followed"));
    let seen = package("#[cfg_attr(unix, path = \"unix.rs\")]\nmod sys;\n", &[]);
    assert_eq!(seen.edges, ["crate::sys * -> unresolved"]);
}

#[test]
fn a_mod_the_tree_does_not_hold_is_a_limit_not_an_unresolved_edge() {
    let files = [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        (
            "src/lib.rs",
            "#[path = \"odd/mounted.rs\"]\nmod mounted;\nmod gone;\n",
        ),
        ("src/odd/mounted.rs", "mod child;\n"),
        ("src/odd/child.rs", ""),
        ("src/stray.rs", "mod child;\n"),
    ];
    for orphan in ["src/odd/mounted.rs", "src/stray.rs"] {
        let seen = see(&files, orphan);
        assert!(seen.edges.is_empty(), "{:?}", seen.edges);
        assert_eq!(seen.limits.len(), 2, "{:?}", seen.limits);
        assert_eq!(
            seen.limits[1],
            "`mod child;` is not in the module tree the workspace index reads"
        );
    }
    let lib = see(&files, "src/lib.rs");
    assert_eq!(lib.edges, ["crate::mounted * -> unresolved"]);
    assert_eq!(lib.limits.len(), 1, "{:?}", lib.limits);
    assert!(lib.limits[0].starts_with("`mod gone;` names no file"));
}

#[test]
fn an_orphan_belongs_to_the_package_whose_folder_holds_it() {
    let seen = see(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"root\"\n[lib]\npath = \"lib.rs\"\n[workspace]\nmembers = [\"crates/a\"]\n",
            ),
            ("lib.rs", "pub mod x;\n"),
            ("x.rs", ""),
            (
                "crates/a/Cargo.toml",
                "[package]\nname = \"a\"\n[dependencies]\nserde = \"1\"\n",
            ),
            ("crates/a/src/lib.rs", "pub mod x;\n"),
            ("crates/a/src/x.rs", ""),
            ("crates/a/src/stray.rs", "use serde::S;\nuse crate::x::Y;\n"),
            ("crates/a/notes/loose.rs", ""),
        ],
        "crates/a/src/stray.rs",
    );
    assert_eq!(
        seen.edges,
        ["serde S -> serde", "crate::x Y -> crates/a/src/x.rs"]
    );
    assert_eq!(seen.limits.len(), 1, "{:?}", seen.limits);
    assert!(seen.limits[0].contains("reaches this file from crates/a/src/lib.rs"));
}

#[test]
fn a_dependency_inherits_from_its_packages_own_workspace() {
    let files = |nest: &'static str| {
        [
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"app\"]\nexclude = [\"other\"]\n[workspace.dependencies]\nanyhow = \"1\"\n",
            ),
            (
                "app/Cargo.toml",
                "[package]\nname = \"app\"\n[dependencies]\nnest = { path = \"../other/nest\" }\nanyhow.workspace = true\n",
            ),
            (
                "app/src/lib.rs",
                "use anyhow::Result;\nuse nest::inner::X;\n",
            ),
            (
                "other/Cargo.toml",
                "[workspace]\nmembers = [\"nest\"]\n[workspace.dependencies]\nserde = \"1\"\nnear = { path = \"near\" }\n",
            ),
            ("other/near/Cargo.toml", "[package]\nname = \"near\"\n"),
            ("other/near/src/lib.rs", ""),
            ("other/nest/Cargo.toml", nest),
            (
                "other/nest/src/lib.rs",
                "pub mod inner;\nuse serde::Serialize;\nuse near::N;\n",
            ),
            ("other/nest/src/inner.rs", ""),
        ]
    };
    let found = "[package]\nname = \"nest\"\n[dependencies]\nserde.workspace = true\nnear.workspace = true\n";
    let named = "[package]\nname = \"nest\"\nworkspace = \"..\"\n[dependencies]\nserde.workspace = true\nnear.workspace = true\n";
    for nest in [found, named] {
        let seen = see(&files(nest), "other/nest/src/lib.rs");
        assert_eq!(
            seen.edges,
            [
                "crate::inner * -> other/nest/src/inner.rs",
                "serde Serialize -> serde",
                "near N -> other/near/src/lib.rs"
            ]
        );
        assert!(seen.limits.is_empty(), "{:?}", seen.limits);
        assert_eq!(
            see(&files(nest), "app/src/lib.rs").edges,
            [
                "anyhow Result -> anyhow",
                "nest::inner X -> other/nest/src/inner.rs"
            ]
        );
    }
}

#[test]
fn a_test_item_inside_a_trait_an_impl_or_an_extern_block_is_skipped() {
    for source in [
        "pub trait T { #[cfg(test)] fn only() { log::warn!(); } }\n",
        "pub struct S;\nimpl S { #[cfg(test)] fn only() { log::warn!(); } }\n",
        "unsafe extern \"C\" { #[cfg(test)] fn only(x: log::Level); }\n",
    ] {
        let seen = package(source, &[]);
        assert!(seen.edges.is_empty(), "{source}: {:?}", seen.edges);
        assert!(seen.members.is_empty(), "{source}: {:?}", seen.members);
        assert_eq!(
            seen.limits,
            ["an item under `#[cfg(test)]` is read only by a rule with `tests: true`"],
            "{source}"
        );
    }
}

// Rust's namespaces: what can start a path of two segments or more.

#[test]
fn a_function_const_static_or_macro_cannot_start_a_longer_path() {
    let util = "pub fn log() {}\npub struct Ledger;\n";
    let lib = "mod util;\nuse crate::util::log;\npub fn f() { log::warn!(); log(); }\n";
    let seen = package(lib, &[("src/util.rs", util)]);
    assert_eq!(
        seen.edges,
        ["crate::util *,log -> src/util.rs", "log warn -> log"]
    );
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);

    // So too when this file declares it, and when it arrives through a re-export.
    for (lib, reexported) in [
        ("pub fn log() {}\npub fn f() { log::warn!(); }\n", ""),
        (
            "macro_rules! log { () => {} }\npub fn f() { log::warn!(); }\n",
            "",
        ),
        (
            "mod inner { pub const log: u8 = 1; }\nuse inner::log;\npub fn f() { log::warn!(); }\n",
            "",
        ),
        (
            "mod util;\nmod more;\nuse util::log;\npub fn f() { log::warn!(); }\n",
            "pub use crate::more::log;\n",
        ),
    ] {
        let seen = package(
            lib,
            &[
                ("src/util.rs", reexported),
                ("src/more.rs", "pub static log: u8 = 1;\n"),
            ],
        );
        assert!(
            seen.edges.contains(&"log warn -> log".to_owned()),
            "{lib}: {:?}",
            seen.edges
        );
        // The path is no limit; a macro's own definition is.
        let limits: Vec<&String> = seen
            .limits
            .iter()
            .filter(|one| !one.contains("`macro_rules! log`"))
            .collect();
        assert!(limits.is_empty(), "{lib}: {limits:?}");
    }
}

#[test]
fn a_type_or_module_of_the_same_name_still_starts_one() {
    for util in [
        "pub struct log;\n",
        "pub mod log {}\n",
        "pub fn log() {}\npub enum log {}\n",
        "pub mod deeper { pub trait log {} }\npub use deeper::log;\n",
    ] {
        let seen = package(
            "mod util;\nuse crate::util::log;\npub fn f() { log::warn(); }\n",
            &[("src/util.rs", util)],
        );
        assert!(
            !seen.edges.iter().any(|one| one.ends_with("-> log")),
            "{util}: {:?}",
            seen.edges
        );
        assert!(seen.limits.is_empty(), "{util}: {:?}", seen.limits);
    }
}

#[test]
fn an_alias_of_a_foreign_name_yields_to_the_crate_both_readings_name() {
    let seen = package(
        "use anyhow::anyhow;\npub fn f() -> anyhow::Result<()> { Err(anyhow!(\"x\")) }\n",
        &[],
    );
    assert_eq!(seen.edges, ["anyhow anyhow,Result -> anyhow"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn an_alias_of_a_foreign_name_that_is_also_another_crate_is_a_limit() {
    let seen = package("use tracing::log;\npub fn f() { log::warn!(); }\n", &[]);
    assert_eq!(seen.edges, ["tracing log -> tracing"]);
    assert_eq!(seen.limits.len(), 1, "{:?}", seen.limits);
    assert!(seen.limits[0].contains("either the name a `use` binds here or the crate `log`"));
    // With no crate by that name there is one reading, and `alloc` is none without `extern crate`.
    let seen = package(
        "use serde::de;\nuse std::alloc;\npub fn f() { de::x(); alloc::y(); }\n",
        &[],
    );
    assert_eq!(
        seen.edges,
        ["serde de,de -> serde", "std alloc,alloc -> std"]
    );
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn a_module_declared_inside_an_inline_test_module_is_still_an_edge() {
    let files = [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "mod tt;\n"),
        (
            "src/tt.rs",
            "#[cfg(test)]\nmod tests { use std::fmt; mod helpers; mod inner { mod deep; } }\n",
        ),
        ("src/tt/tests/helpers.rs", ""),
        ("src/tt/tests/inner/deep.rs", ""),
    ];
    let seen = see(&files, "src/tt.rs");
    assert_eq!(
        seen.edges,
        [
            "crate::tt::tests::helpers * -> src/tt/tests/helpers.rs",
            "crate::tt::tests::inner::deep * -> src/tt/tests/inner/deep.rs"
        ]
    );
    assert_eq!(
        seen.limits,
        ["an item under `#[cfg(test)]` is read only by a rule with `tests: true`"]
    );
}

/// What one file of package `a` reads as, the rest of the package as given.
fn within(files: &[(&str, &str)], file: &str) -> Seen {
    let mut all = vec![(
        "Cargo.toml",
        "[package]\nname = \"a\"\n[dependencies]\nlog = \"1\"\nconfig = \"1\"\nserde = \"1\"\n",
    )];
    all.extend(files);
    see(&all, file)
}

#[test]
fn a_path_into_a_module_with_no_file_is_a_limit() {
    let files = [
        ("src/lib.rs", "mod b;\nmod gone;\nuse gone::Y;\n"),
        (
            "src/b.rs",
            "use crate::gone::X;\nuse crate::gone::deep::Z;\n",
        ),
    ];
    let seen = within(&files, "src/b.rs");
    assert_eq!(seen.edges, Vec::<String>::new());
    assert_eq!(
        seen.limits,
        [
            "`crate::gone::X` goes through `mod gone;`, which has no file",
            "`crate::gone::deep::Z` goes through `mod gone;`, which has no file"
        ]
    );
    let seen = within(&files, "src/lib.rs");
    assert_eq!(seen.edges, ["crate::b * -> src/b.rs"]);
    assert_eq!(seen.limits.len(), 2, "{:?}", seen.limits);
}

#[test]
fn a_path_attribute_on_an_inline_module_is_its_childrens_folder() {
    let files = [
        (
            "src/lib.rs",
            "#[path = \"odd\"] pub mod inl { pub mod leaf; }\npub mod b;\n#[path = \"../..\"] mod out { mod x; }\n",
        ),
        ("src/odd/leaf.rs", "pub struct Z;\n"),
        (
            "src/b.rs",
            "use crate::inl::leaf::Z;\n#[path = \"two\"] mod c { mod d; #[path = \"three\"] mod e { mod f; } }\nmod g { #[path = \"four\"] mod h { mod i; } }\nuse crate::out::x::Y;\n",
        ),
        ("src/two/d.rs", ""),
        ("src/two/three/f.rs", ""),
        ("src/b/g/four/i.rs", ""),
    ];
    let seen = within(&files, "src/b.rs");
    assert_eq!(
        seen.edges,
        [
            "crate::inl::leaf Z -> src/odd/leaf.rs",
            "crate::b::c::d * -> src/two/d.rs",
            "crate::b::c::e::f * -> src/two/three/f.rs",
            "crate::b::g::h::i * -> src/b/g/four/i.rs"
        ]
    );
    assert_eq!(
        seen.limits,
        ["`crate::out::x::Y` goes through `mod x;`, which has no file"]
    );
    assert!(within(&files, "src/odd/leaf.rs").limits.is_empty());
    let root = within(&files, "src/lib.rs");
    assert!(root.limits[0].contains("outside the repository"));
}

#[test]
fn one_file_may_be_two_modules() {
    let files = [
        (
            "src/lib.rs",
            "mod leaf;\n#[path = \".\"] mod again { pub mod leaf; }\nmod b;\n",
        ),
        ("src/leaf.rs", ""),
        ("src/b.rs", "use crate::again::leaf::Z;\n"),
    ];
    let seen = within(&files, "src/b.rs");
    assert_eq!(seen.edges, ["crate::again::leaf Z -> src/leaf.rs"]);
}

#[test]
fn a_glob_over_the_same_module_may_supply_a_type_beside_a_value() {
    let seen = within(
        &[
            ("src/lib.rs", "mod util;\nmod inner;\nmod user;\n"),
            ("src/util.rs", "pub fn log() {}\npub use crate::inner::*;\n"),
            ("src/inner.rs", "pub mod log { pub fn warn() {} }\n"),
            (
                "src/user.rs",
                "use crate::util::log;\nfn f() { log::warn(); }\n",
            ),
        ],
        "src/user.rs",
    );
    assert_eq!(seen.edges, ["crate::util log,log -> src/util.rs"]);
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
    // A private module there is not supplied, so the name is the function's alone.
    let seen = within(
        &[
            ("src/lib.rs", "mod util;\nmod inner;\nmod user;\n"),
            ("src/util.rs", "pub fn log() {}\npub use crate::inner::*;\n"),
            ("src/inner.rs", "mod log { pub fn warn() {} }\n"),
            (
                "src/user.rs",
                "use crate::util::log;\nfn f() { log::warn(); }\n",
            ),
        ],
        "src/user.rs",
    );
    assert_eq!(
        seen.edges,
        ["crate::util log -> src/util.rs", "log warn -> log"]
    );
}

#[test]
fn a_macro_is_followed_through_the_re_exports_that_name_it() {
    let files = [
        (
            "src/lib.rs",
            "mod macros;\nmod util2;\nmod r2b;\nmod c;\nmod d;\n",
        ),
        (
            "src/macros.rs",
            "macro_rules! log { () => {} }\npub(crate) use log;\n",
        ),
        ("src/util2.rs", "pub fn log() {}\n"),
        ("src/r2b.rs", "use crate::util2;\npub use util2::log;\n"),
        (
            "src/c.rs",
            "use crate::macros::log;\nfn f() { log::warn!(); }\n",
        ),
        (
            "src/d.rs",
            "use crate::r2b::log;\nfn f() { log::warn!(); }\n",
        ),
    ];
    let seen = within(&files, "src/c.rs");
    assert_eq!(
        seen.edges,
        ["crate::macros log -> src/macros.rs", "log warn -> log"]
    );
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
    let seen = within(&files, "src/d.rs");
    assert_eq!(
        seen.edges,
        ["crate::r2b log -> src/r2b.rs", "log warn -> log"]
    );
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn a_member_listed_under_an_excluded_folder_is_one() {
    let seen = see(
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"vendor/x\", \"vendor/g*\"]\nexclude = [\"vendor\"]\n",
            ),
            ("vendor/x/Cargo.toml", "[package]\nname = \"x\"\n"),
            ("vendor/x/src/lib.rs", "mod a;\nuse crate::a::X;\n"),
            ("vendor/x/src/a.rs", ""),
            (
                "vendor/globbed/Cargo.toml",
                "[package]\nname = \"globbed\"\n",
            ),
            ("vendor/globbed/src/lib.rs", ""),
        ],
        "vendor/x/src/lib.rs",
    );
    assert_eq!(seen.edges, ["crate::a *,X -> vendor/x/src/a.rs"]);
}

#[test]
fn a_name_a_glob_brings_in_comes_before_the_extern_prelude() {
    let user = |source: &'static str| {
        within(
            &[
                (
                    "src/lib.rs",
                    "mod config;\nmod user;\nmod prelude;\nuse serde;\npub struct S;\n",
                ),
                ("src/config.rs", ""),
                ("src/prelude.rs", "pub use serde::*;\nmod config {}\n"),
                ("src/user.rs", source),
            ],
            "src/user.rs",
        )
    };
    let seen = user("use super::*;\nfn f() { config::own(); }\n");
    assert_eq!(
        seen.edges,
        [
            "crate * -> src/lib.rs",
            "crate::config own -> src/config.rs"
        ]
    );
    // In a block too, and before the names of the module around it.
    let seen = user("use crate::prelude as config;\nfn f() { use super::*; config::own(); }\n");
    assert_eq!(
        seen.edges,
        [
            "crate::prelude * -> src/prelude.rs",
            "crate * -> src/lib.rs",
            "crate::config own -> src/config.rs"
        ]
    );
    // A glob over a foreign crate, behind one over a module that does not show its own, cannot
    // be read, and the declared crate wins.
    let seen = user("use crate::prelude::*;\nfn f() { config::own(); }\n");
    assert_eq!(
        seen.edges,
        ["crate::prelude * -> src/prelude.rs", "config own -> config"]
    );
    // The glob brings in the very crate, or a type its own edge carries.
    let seen = user("use super::*;\nfn f() { serde::x(); S::new(); }\n");
    assert_eq!(seen.edges, ["crate * -> src/lib.rs", "serde x -> serde"]);
    // An import that could be either does not compile, so the crate it is.
    let seen = user("use super::*;\nuse config::own;\n");
    assert_eq!(
        seen.edges,
        ["crate * -> src/lib.rs", "config own -> config"]
    );
}

#[test]
fn a_patched_dependency_is_the_crate_in_the_repository() {
    let files = |patch: &'static str, version: &'static str| {
        [
            ("Cargo.toml", patch),
            (
                "app/Cargo.toml",
                "[package]\nname = \"app\"\n[dependencies]\nconfig = \"1\"\n",
            ),
            ("app/src/lib.rs", "use config::deep::X;\n"),
            ("vendor/config/Cargo.toml", version),
            ("vendor/config/src/lib.rs", "pub mod deep;\n"),
            ("vendor/config/src/deep.rs", ""),
        ]
    };
    let patch = "[workspace]\nmembers = [\"app\"]\n[patch.crates-io]\nconfig = { path = \"vendor/config\" }\n";
    let replace = "[workspace]\nmembers = [\"app\"]\n[replace]\n\"config:1.2.0\" = { path = \"vendor/config\" }\n";
    let one = "[package]\nname = \"config\"\nversion = \"1.2.0\"\n";
    for manifest in [patch, replace] {
        let seen = see(&files(manifest, one), "app/src/lib.rs");
        assert_eq!(seen.edges, ["config::deep X -> vendor/config/src/deep.rs"]);
        // Its own files are read as a crate's.
        let seen = see(&files(manifest, one), "vendor/config/src/lib.rs");
        assert_eq!(seen.edges, ["crate::deep * -> vendor/config/src/deep.rs"]);
    }
    // One whose version the dependency does not take is not used, as Cargo warns.
    let two = "[package]\nname = \"config\"\nversion = \"2.0.0\"\n";
    let seen = see(&files(patch, two), "app/src/lib.rs");
    assert_eq!(seen.edges, ["config deep -> config"]);
    // A member's own scope goes by its workspace's root.
    let seen = see_under("app/Cargo.toml", &files(patch, one), "app/src/lib.rs");
    assert_eq!(seen.edges, ["config::deep X -> vendor/config/src/deep.rs"]);
}

#[test]
fn every_cfg_variant_of_an_alias_gets_its_edge() {
    let seen = within(
        &[
            (
                "src/lib.rs",
                "mod pg;\nmod lite;\n#[cfg(unix)]\nuse crate::pg as db;\n#[cfg(not(unix))]\nuse crate::lite as db;\nfn f() { db::q(); db::deep::r(); }\n",
            ),
            ("src/pg.rs", "pub mod deep;\n"),
            ("src/pg/deep.rs", ""),
            ("src/lite.rs", "pub mod deep;\n"),
            ("src/lite/deep.rs", ""),
        ],
        "src/lib.rs",
    );
    assert_eq!(
        seen.edges,
        [
            "crate::pg *,*,q -> src/pg.rs",
            "crate::lite *,*,q -> src/lite.rs",
            "crate::pg::deep r -> src/pg/deep.rs",
            "crate::lite::deep r -> src/lite/deep.rs"
        ]
    );
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
}

#[test]
fn a_file_headed_cfg_test_is_test_code() {
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"a\"\n[dev-dependencies]\ntl = \"1\"\n",
        ),
        ("src/lib.rs", "mod t;\nmod u;\n"),
        ("src/t.rs", "#![cfg(test)]\nuse tl::X;\nmod below;\n"),
        ("src/t/below.rs", "use tl::Y;\n"),
        ("src/u.rs", "use tl::X;\n"),
    ];
    let seen = see(&files, "src/t.rs");
    assert_eq!(
        seen.edges,
        ["tl X -> tl", "crate::t::below * -> src/t/below.rs"]
    );
    assert!(seen.limits.is_empty(), "{:?}", seen.limits);
    assert_eq!(see(&files, "src/t/below.rs").edges, ["tl Y -> tl"]);
    assert_eq!(see(&files, "src/u.rs").limits.len(), 1);
}

#[test]
fn cfg_test_gates_whatever_it_is_written_on() {
    for source in [
        "fn f() { #[cfg(test)] let _ = serde::y(); }",
        "fn f() { #[cfg(test)] { serde::y(); } }",
        "fn f() { #[cfg(test)] serde::y(); }",
        "fn f() { #[cfg(test)] serde::y!(); }",
        "fn f() { #[cfg(test)] a.b(serde::y()); }",
        "fn f() { g(1, #[cfg(test)] serde::y()); }",
        "fn f() { [#[cfg(test)] serde::y()]; }",
        "fn f() { match 1 { #[cfg(test)] 2 => serde::y(), _ => 3 }; }",
        "fn f() { S { #[cfg(test)] z: serde::y() }; }",
        "fn f() { let S { #[cfg(test)] z: serde::Y, .. } = s; }",
        "fn f(#[cfg(test)] y: serde::Y) {}",
        "fn f<#[cfg(test)] Y: serde::Y>() {}",
        "struct S { #[cfg(test)] z: serde::Y }",
        "struct S(#[cfg(test)] serde::Y);",
        "union U { #[cfg(test)] z: serde::Y, a: u8 }",
        "enum E { #[cfg(test)] Z(serde::Y), A }",
        "enum E { Z(#[cfg(test)] serde::Y), A }",
        "type F = fn(#[cfg(test)] serde::Y);",
    ] {
        let seen = within(&[("src/lib.rs", source)], "src/lib.rs");
        assert!(seen.edges.is_empty(), "{source}: {:?}", seen.edges);
        assert_eq!(
            seen.limits,
            ["code under `#[cfg(test)]` is read only by a rule with `tests: true`"],
            "{source}"
        );
        assert!(!seen.members.contains(&"z".to_owned()), "{source}");
        // Any other `cfg` is read.
        let seen = within(
            &[("src/lib.rs", &source.replace("(test)", "(unix)"))],
            "src/lib.rs",
        );
        assert_eq!(seen.edges.len(), 1, "{source}: {:?}", seen.edges);
    }
}

#[test]
fn an_extern_crate_at_the_root_is_in_every_modules_prelude() {
    let files = [
        (
            "src/lib.rs",
            "extern crate self as app;\nextern crate serde as sd;\nmod b;\nmod c;\nuse app::c::W;\n",
        ),
        ("src/c.rs", ""),
        (
            "src/b.rs",
            "use app::c::X;\nuse sd::Serialize;\nfn f() { ::app::c::g(); ::sd::h(); }\nmod inner { use app::c::Y; extern crate log as lg; }\nmod other { use lg::Z; }\n",
        ),
    ];
    let seen = within(&files, "src/b.rs");
    assert_eq!(
        seen.edges,
        [
            "crate::c X,g,Y -> src/c.rs",
            "serde Serialize,h -> serde",
            "log * -> log"
        ]
    );
    // One below the root binds its name in its own module alone.
    assert_eq!(seen.limits.len(), 1, "{:?}", seen.limits);
    assert!(seen.limits[0].contains("`lg::Z`"));
    let root = within(&files, "src/lib.rs");
    assert_eq!(root.edges[0], "serde * -> serde");
    assert!(root.edges.contains(&"crate::c *,W -> src/c.rs".to_owned()));
}

#[test]
fn a_macro_definition_is_a_limit_naming_it_wherever_it_is_written() {
    let seen = package(
        "macro_rules! one { () => { std::fs::read(\"x\") }; ($a:expr) => { crate::util::f($a) }; }\nfn f() {\n    macro_rules! two { () => {}; }\n}\n#[cfg(test)]\nmacro_rules! three { () => {}; }\n",
        &[("src/util.rs", "")],
    );
    assert!(seen.edges.is_empty(), "{:?}", seen.edges);
    // One per definition and not per arm, in test code too.
    let named: Vec<&String> = seen
        .limits
        .iter()
        .filter(|one| one.contains("macro_rules!"))
        .collect();
    assert_eq!(named.len(), 3, "{:?}", seen.limits);
    assert!(named[0].contains("`macro_rules! one`"));
    assert!(named[1].contains("`macro_rules! two`"));
    assert!(named[2].contains("`macro_rules! three`"));
}
