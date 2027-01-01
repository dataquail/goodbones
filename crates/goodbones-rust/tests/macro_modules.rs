//! A `mod x;` in the arguments of a macro that is called among the items (#418), held to the same in ordinary code.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::Language;
use goodbones_core::testing::FileSystemFake;
use goodbones_rust::{WorkspaceIndex, read_workspace_index_use_case, rust_language};

const ROOT: &str = "src/lib.rs";
const MANIFEST: &str = "[package]\nname = \"app\"\nedition = \"2021\"\n[dependencies]\nlog = \"1\"\n[dev-dependencies]\ntesty = \"1\"\n";

/// `x`, `y::x`, `log` and `both` have files, the last one two.
fn files<'t>(root: &'t str, more: &[(&'t str, &'t str)]) -> FileSystemFake {
    let mut files = vec![
        ("Cargo.toml", MANIFEST),
        (ROOT, root),
        ("src/x.rs", "pub struct S;\npub fn f() {}\nmod below;\n"),
        ("src/x/below.rs", "use super::S;\nuse testy::T;\n"),
        ("src/y/x.rs", "pub struct S;\n"),
        ("src/log.rs", "pub struct Mine;\n"),
        ("src/both.rs", ""),
        ("src/both/mod.rs", ""),
        ("src/far/x.rs", ""),
    ];
    files.extend(more);
    FileSystemFake::new(Vec::<String>::new(), &files)
}

fn read(fs: &FileSystemFake, file: &str) -> SourceFacts {
    let text = goodbones_core::ports::FileSystem::read_text(fs, file).unwrap();
    let read = rust_language(fs).extractor().read(file, &text);
    assert!(!read.unparsed, "{text}");
    read.facts
}

/// `specifier symbol path alias` of each import, `mod` for one that declares, and `lost` for each lost one.
fn pulled(facts: &SourceFacts) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for one in &facts.specifiers {
        for bound in facts.bindings.get(one).into_iter().flatten() {
            let path = bound.path.as_deref().unwrap_or("-");
            let local = bound.local.as_deref().unwrap_or("-");
            let declares = if bound.declares { "mod " } else { "" };
            out.push(format!("{declares}{one} {} {path} {local}", bound.symbol));
        }
    }
    out.sort();
    out.dedup();
    let lost = facts.limits.iter().filter(|one| one.lost_path);
    out.extend(lost.map(|one| format!("lost {}", one.reason)));
    out
}

fn index(fs: &FileSystemFake) -> WorkspaceIndex {
    read_workspace_index_use_case(fs, "Cargo.toml").unwrap()
}

/// Each module of the tree: its path, kind and file, and whether it is under test.
fn tree(fs: &FileSystemFake) -> Vec<String> {
    let index = index(fs);
    let tree = &index.crates[0].targets[0].tree;
    let of = |id: usize| {
        let node = &tree.nodes[id];
        let path = tree.path_of(id).join("::");
        format!("{path} {:?} {} {}", node.kind, node.file, node.test)
    };
    (0..tree.nodes.len()).map(of).collect()
}

#[test]
fn a_mod_in_a_macro_is_what_it_is_as_code() {
    for (body, code) in [
        ("m! { mod x; }", "mod x;"),
        ("m!(mod x;);", "mod x;"),
        ("m![mod x;];", "mod x;"),
        ("a::b::m! { pub(crate) mod x; }", "pub(crate) mod x;"),
        ("m! { mod r#x; }", "mod r#x;"),
        (
            "cfg_if::cfg_if! { if #[cfg(unix)] { mod x; } else { fn g() {} } }",
            "#[cfg(unix)] mod x;",
        ),
        (
            "cfg_if! { if #[cfg(unix)] { mod x; } else if #[cfg(windows)] { mod x; } else { mod x; } }",
            "#[cfg(unix)] mod x; #[cfg(not(unix))] mod x;",
        ),
        (
            "cfg_select! { unix => { mod x; } _ => {} }",
            "#[cfg(unix)] mod x;",
        ),
        ("a! { b! { mod x; } }", "mod x;"),
        ("a! { @ fn g() -> u8 { 1 } mod x; }", "mod x;"),
        ("a! { f: fn(u8) -> u8; mod x; }", "mod x;"),
        // Under test.
        ("m! { #[cfg(test)] mod x; }", "#[cfg(test)] mod x;"),
        ("#[cfg(test)] m! { mod x; }", "#[cfg(test)] mod x;"),
        ("m! { #![cfg(test)] mod x; }", "#[cfg(test)] mod x;"),
        (
            "cfg_if! { if #[cfg(test)] { mod x; } }",
            "#[cfg(test)] mod x;",
        ),
        (
            "cfg_if! { if #[cfg(not(test))] {} else { mod x; } }",
            "#[cfg(test)] mod x;",
        ),
        (
            "cfg_if! { if #[cfg(test)] {} else { mod x; } }",
            "#[cfg(not(test))] mod x;",
        ),
        (
            "cfg_select! { test => { mod x; } _ => {} }",
            "#[cfg(test)] mod x;",
        ),
        ("m! { #[cfg(test)] fn g() {} mod x; }", "mod x;"),
        (
            "m! { #[cfg(test)] type A = M<K, V<W, fn(A<B, C>) -> D<E, F>>>; mod x; }",
            "mod x;",
        ),
        ("m! { #[cfg(test)] a: M<K, V<W, C>>, mod x; }", "mod x;"),
        // A `fn` that is no function.
        ("m! { handler: fn go, mod x; }", "mod x;"),
        ("m! { fn go => 1, mod x; }", "mod x;"),
        ("m! { fn go<T>(_: T) { mod gone; } mod x; }", "mod x;"),
        (
            "#[cfg(test)] mod y { m! { mod x; } }",
            "#[cfg(test)] mod y { mod x; }",
        ),
        (
            "m! { mod y { #![cfg(test)] mod x; } }",
            "mod y { #![cfg(test)] mod x; }",
        ),
        // One in another.
        ("mod y { m! { mod x; } }", "mod y { mod x; }"),
        ("m! { mod y { mod x; } }", "mod y { mod x; }"),
        ("m! { mod y { n! { mod x; } } }", "mod y { mod x; }"),
        (
            "m! { #[path = \"far\"] mod y { mod x; } }",
            "#[path = \"far\"] mod y { mod x; }",
        ),
        // By a path.
        (
            "m! { #[path = \"x.rs\"] mod z; }",
            "#[path = \"x.rs\"] mod z;",
        ),
        (
            "m! { #[path = \"x.rs\"] mod z; } mod z {}",
            "#[path = \"x.rs\"] mod z; mod z {}",
        ),
        (
            "m! { #[cfg_attr(unix, path = \"z.rs\")] mod x; }",
            "#[cfg_attr(unix, path = \"z.rs\")] mod x;",
        ),
        (
            "m! { #[cfg_attr(unix, path = \"x.rs\")] mod z; }",
            "#[cfg_attr(unix, path = \"x.rs\")] mod z;",
        ),
    ] {
        for rest in [
            "",
            " use crate::x::S;",
            " fn h() { x::f(); self::x::f(); }",
            " use self::x::*;",
            " pub use x::S; fn h(_: y::x::S) {}",
            " mod q { use super::*; fn h() { x::f(); } }",
            " fn h() { crate::y::x::f(); z::f(); } use self::y::x::S as T;",
        ] {
            let (body, code) = (format!("{body}{rest}"), format!("{code}{rest}"));
            let (in_macro, as_code) = (files(&body, &[]), files(&code, &[]));
            assert_eq!(tree(&in_macro), tree(&as_code), "{body}");
            let pulled = |fs| {
                let mut all = pulled(&read(fs, ROOT));
                // The path of the macro itself is none of the module.
                all.retain(|one| !one.contains("`cfg_if::") && !one.contains("`a::b::m`"));
                all
            };
            assert_eq!(pulled(&in_macro), pulled(&as_code), "{body}");
            for below in ["src/x.rs", "src/x/below.rs", "src/y/x.rs"] {
                let of = |fs| super_pulled(fs, below);
                assert_eq!(of(&in_macro), of(&as_code), "{below} under {body}");
            }
        }
    }
}

fn super_pulled(fs: &FileSystemFake, file: &str) -> Vec<String> {
    pulled(&read(fs, file))
}

#[test]
fn what_is_in_doubt_is_no_edge_and_no_lost_import() {
    for body in [
        // No file, or two.
        "m! { mod gone; }",
        "m! { mod both; }",
        "m! { mod y { mod gone; } }",
        "m! { mod y { struct S; } }",
        // For whoever expands it, or text.
        "quote! { mod x; }",
        "quote::quote! { mod x; }",
        "stringify!(mod x;);",
        "m! { parse_quote!(mod x;) }",
        "macro_rules! m { () => { mod x; } }",
        "macro_rules! m { (mod x;) => {} }",
        "m! { macro_rules! n { () => { mod x; } } }",
        "m! { macro n() { mod x; } }",
        // Not by its name.
        "m! { mod $x; }",
        "m! { mod #x; }",
        "m! { $mod x; }",
        "m! { mod x }",
        "m! { mod x $body }",
        "m! { mod x {} }",
        // rustc takes none in a body.
        "m! { fn f() { mod x; } }",
        "fn f() { m! { mod x; } }",
        "fn f() { m!({ mod x; }); }",
        "fn f() { mod y { m! { mod x; } } }",
    ] {
        let fs = files(body, &[]);
        let facts = read(&fs, ROOT);
        let all = pulled(&facts);
        let lost: Vec<&String> = all.iter().filter(|one| !one.contains("quote::")).collect();
        assert!(lost.is_empty(), "{body}\n{lost:?}");
        assert_eq!(tree(&fs).len(), 1, "{body}");
        assert!(!index(&fs).reaches("src/x.rs"), "{body}");
    }
    // Under no target, where none can be placed.
    let of_no_crate = "m! { #[path = \"x.rs\"] mod z; mod x; }";
    let all = pulled(&read(&files("", &[("z/a.rs", of_no_crate)]), "z/a.rs"));
    assert!(!all.iter().any(|one| one.contains("mod")), "{all:?}");
    let facts = read(&files("m! { mod gone; }", &[]), ROOT);
    let said = |one: &goodbones_core::kernel::facts::Limit| {
        one.reason.contains("`mod gone;` names no file")
    };
    assert!(facts.limits.iter().any(said), "{:?}", facts.limits);
}

/// Which arm holds is not known, and the crate is there in the others. Where the module is always there, rustc takes
/// it for a path outside a `use`, which is a limit of this.
#[test]
fn a_crate_keeps_its_name_beside_a_module_that_a_macro_declares() {
    let declares = "mod crate::log * - log";
    let of_the_crate = |local: &str| format!("log Record - {local}");
    for (rest, local) in [
        ("use log::Record;", "Record"),
        ("fn f(_: log::Record) {}", "-"),
        ("pub use log::Record as R;", "R"),
        ("m! { @ fn f(_: log::Record) {} }", "-"),
        ("mod q { use super::*; fn f(_: log::Record) {} }", "-"),
    ] {
        let text = format!("m! {{ mod log; }} {rest}");
        let all = pulled(&read(&files(&text, &[]), ROOT));
        assert!(all.contains(&declares.to_owned()), "{text}\n{all:?}");
        assert!(all.contains(&of_the_crate(local)), "{text}\n{all:?}");
        let into_the_module = |one: &&String| one.starts_with("crate::log ");
        assert_eq!(all.iter().filter(into_the_module).count(), 0, "{text}");
    }
    // These can only be of the module.
    for rest in ["use self::log::Mine;", "use crate::log::Mine;"] {
        let text = format!("m! {{ mod log; }} {rest}");
        let all = pulled(&read(&files(&text, &[]), ROOT));
        assert!(
            all.contains(&"crate::log Mine - Mine".to_owned()),
            "{text}\n{all:?}"
        );
    }
    // One without a file hides nothing.
    let fs = FileSystemFake::new(
        Vec::<String>::new(),
        &[
            ("Cargo.toml", MANIFEST),
            (ROOT, "m! { mod log; } use log::Record;"),
        ],
    );
    assert_eq!(pulled(&read(&fs, ROOT)), [of_the_crate("Record")]);
}

/// A `use` beside the macro is of what the other arm is for.
#[test]
fn a_use_keeps_its_name_beside_a_module_that_a_macro_declares() {
    let text = "m! { mod x; } use log as x; fn f(_: x::Record) {}";
    let all = pulled(&read(&files(text, &[]), ROOT));
    assert!(all.contains(&"log Record - -".to_owned()), "{all:?}");
}

/// `app`, which depends on `other`, whose `sys` and `inner` are modules with files.
fn beside_other(root: &str, more: &[(&str, &str)]) -> FileSystemFake {
    let mut files = vec![
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"app\", \"other\"]\n",
        ),
        (
            "app/Cargo.toml",
            "[package]\nname = \"app\"\nedition = \"2021\"\n[dependencies]\nother = { path = \"../other\" }\n",
        ),
        ("app/src/lib.rs", root),
        ("app/src/sys.rs", "pub fn go() {}\n"),
        (
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nedition = \"2021\"\n",
        ),
        (
            "other/src/lib.rs",
            "pub mod sys;\npub mod hidden { mod sys {} }\npub mod again { pub use crate::sys; }\n",
        ),
        ("other/src/sys.rs", "pub fn go() {}\n"),
    ];
    files.extend(more);
    FileSystemFake::new(Vec::<String>::new(), &files)
}

#[test]
fn a_glob_that_gives_the_name_keeps_it_beside_a_module_that_a_macro_declares() {
    let macro_of_one_arm = "cfg_if! { if #[cfg(windows)] { mod sys; } else {} }";
    let to = |rest: &str, specifier: &str| {
        let text = format!("{macro_of_one_arm} {rest}");
        let all = pulled(&read(&beside_other(&text, &[]), "app/src/lib.rs"));
        let found = all
            .iter()
            .any(|one| one.starts_with(&format!("{specifier} go ")));
        assert!(found, "{text}\n{all:?}");
        let both = ["crate::sys go ", "other::sys go "]
            .map(|one| usize::from(all.iter().any(|found| found.starts_with(one))));
        assert_eq!(both.iter().sum::<usize>(), 1, "{text}\n{all:?}");
    };
    for rest in [
        "#[cfg(not(windows))] use other::*; fn f() { sys::go(); }",
        "#[cfg(not(windows))] use other::*; use sys::go;",
        "#[cfg(not(windows))] use other::sys; fn f() { sys::go(); }",
    ] {
        to(rest, "other::sys");
    }
    // One glob that leads to both is read as both, each by its arm.
    for rest in [
        "mod k { pub use super::*; #[cfg(not(windows))] pub use other::*; } use k::*; fn f() { sys::go(); }",
        "mod k { #[cfg(windows)] pub use super::sys; #[cfg(not(windows))] pub use other::sys; } use k::*; fn f() { sys::go(); }",
    ] {
        let text = format!("{macro_of_one_arm} {rest}");
        let all = pulled(&read(&beside_other(&text, &[]), "app/src/lib.rs"));
        for to in ["other::sys go ", "crate::sys go "] {
            assert!(all.iter().any(|one| one.starts_with(to)), "{text}\n{all:?}");
        }
    }
    // By a re-export, the glob's own edge stands for what is behind it, as where there is no such module.
    let rest = "use other::again::*; fn f() { sys::go(); }";
    let of = |root: &str| pulled(&read(&beside_other(root, &[]), "app/src/lib.rs"));
    let mut with = of(&format!("m! {{ mod sys; }} {rest}"));
    with.retain(|one| !one.starts_with("mod "));
    assert_eq!(with, of(rest));
    for rest in [
        "fn f() { sys::go(); }",
        // These are sure to be of the module.
        "use other::*; fn f() { self::sys::go(); }",
        "use other::*; use crate::sys::go;",
        // Nothing seen to give the name.
        "use other::hidden::*; fn f() { sys::go(); }",
        "use foreign::*; fn f() { sys::go(); }",
        // What gives the module itself.
        "use sys::*; fn f() { sys::go(); }",
        "mod k { pub use super::*; use other::*; } use k::*; fn f() { sys::go(); }",
        "mod z { pub use super::sys; } use z::*; fn f() { sys::go(); }",
        "mod z { pub use super::*; } use z::*; fn f() { sys::go(); }",
        "mod z { pub use crate::w::*; } mod w { pub use crate::sys; } use z::*; fn f() { sys::go(); }",
        "mod z { pub use super::w::*; } mod w { pub use super::z::*; pub use super::sys; } use z::*; fn f() { sys::go(); }",
    ] {
        to(rest, "crate::sys");
    }
}

/// The last is through a glob over the module that the `use` is in, and is of the module: a known limit.
#[test]
fn a_use_through_the_module_itself_leaves_it_the_name() {
    let helper = [("src/x.rs", "pub use log::g as x;\npub fn helper() {}\n")];
    for rest in [
        "pub use x::x;",
        "pub use self::x::x;",
        "pub use crate::x::x;",
    ] {
        for call in [
            "fn f() { x::helper(); }",
            "fn f() { x(); }",
            "mod q { use super::*; fn f() { x::helper(); } }",
        ] {
            let of = |declares: &str| {
                let text = format!("{declares} {rest} {call}");
                let mut all = pulled(&read(&files(&text, &helper), ROOT));
                all.retain(|one| !one.starts_with("lost"));
                all
            };
            assert_eq!(of("m! { mod x; }"), of("mod x;"), "{rest} {call}");
        }
    }
    // A crate of the name has one of its own.
    let text = "m! { mod log; } pub use log::log; fn f() { log::log::f(); }";
    let all = pulled(&read(&files(text, &[]), ROOT));
    assert!(
        !all.iter().any(|one| one.starts_with("crate::log ")),
        "{all:?}"
    );
}

#[test]
fn of_several_declarations_the_widest_visibility_counts() {
    let user = "use crate::a::*;\nfn g() { x::f(); }\n";
    let seen = |a: &str| {
        let more = [
            ("src/a.rs", a),
            ("src/a/x.rs", "pub fn f() {}\n"),
            ("src/z.rs", user),
        ];
        let all = pulled(&read(&files("mod a; mod z;", &more), "src/z.rs"));
        all.iter().any(|one| one.starts_with("crate::a::x f "))
    };
    for a in [
        "cfg_if! { if #[cfg(windows)] { mod x; } else { pub mod x; } }",
        "cfg_if! { if #[cfg(windows)] { pub mod x; } else { mod x; } }",
        "mod x; m! { pub mod x; }",
        "m! { pub mod x; } mod x;",
        "pub mod x; m! { mod x; }",
        "m! { mod x; } m! { pub(crate) mod x; }",
        "#[cfg(windows)] mod x; #[cfg(not(windows))] pub mod x;",
    ] {
        assert!(seen(a), "{a}");
    }
    for a in [
        "cfg_if! { if #[cfg(windows)] { mod x; } else { mod x; } }",
        "mod x; m! { mod x; }",
    ] {
        assert!(!seen(a), "{a}");
    }
}

/// What a macro writes in the braces of a module is not read but for the modules with a file, so a path to anything
/// else there is lost, as one into the macro's body was.
#[test]
fn a_path_into_what_a_macro_writes_in_a_module_is_lost() {
    let declares = "mod k { pub fn c() {} } m! { mod y { pub mod x; mod v { mod x; } pub use crate::k as z; } }";
    let more = [("src/y/v/x.rs", "pub struct S;\n")];
    let all = |rest: &str| pulled(&read(&files(&format!("{declares} {rest}"), &more), ROOT));
    let is_lost = |rest: &str| all(rest).iter().any(|one| one.starts_with("lost"));
    for rest in [
        "use y::z::c;",
        "use y::z;",
        "use y::v::Q;",
        "fn f() { y::z::c(); }",
        "fn f() { use y::z::c; }",
        "use y as w; fn f() { w::z::c(); }",
    ] {
        assert!(is_lost(rest), "{rest} {:?}", all(rest));
    }
    for (rest, edge) in [
        ("", "mod crate::y::x "),
        ("use y::x::S;", "crate::y::x S "),
        ("use y::v::x::S;", "crate::y::v::x S "),
        ("use y::x;", "crate::y::x * "),
        ("use y::x::*;", "crate::y::x * "),
        ("use self::y::x::S;", "crate::y::x S "),
        ("mod y { pub use log as z; } use y::z::c;", "log c "),
    ] {
        assert!(!is_lost(rest), "{rest} {:?}", all(rest));
        let found = all(rest).iter().any(|one| one.starts_with(edge));
        assert!(found, "{rest} {:?}", all(rest));
    }
    // A name for the module, and a glob, lose nothing by themselves. Nor does a local item of the name.
    for rest in [
        "use y as w;",
        "use y::*;",
        "use y::v::*;",
        "use self::y::z::c;",
        "fn f() { enum y { A } use y::A; }",
    ] {
        assert!(!is_lost(rest), "{rest} {:?}", all(rest));
    }
    // What goes through such a `use` is still seen.
    for rest in [
        "use y::*; fn f(_: x::S) {}",
        "use y as w; fn f(_: w::x::S) {}",
    ] {
        let found = all(rest)
            .iter()
            .any(|one| one.starts_with("crate::y::x S "));
        assert!(found, "{rest} {:?}", all(rest));
    }
    // A crate of the name, or a `use`, is what the path is of.
    for rest in [
        "m! { mod log { mod x; } } use log::S;",
        "use log as y; use y::S;",
    ] {
        let more = [("src/log/x.rs", "")];
        let text = format!("m! {{ mod y {{ mod x; }} }} {rest}");
        let all = pulled(&read(&files(&text, &more), ROOT));
        assert!(!all.iter().any(|one| one.starts_with("lost")), "{all:?}");
        assert!(all.iter().any(|one| one.starts_with("log S ")), "{all:?}");
    }
}

/// Modules that all glob each other are asked for a name once from each other, and no more often than a bound. Without
/// that, twice as many took 18 s in a release build.
#[test]
fn modules_that_glob_each_other_cost_in_proportion() {
    let globs = |but: usize| {
        let others = (0..60).filter(|other| *other != but);
        let globs: Vec<String> = others
            .map(|other| format!("pub use super::g{other}::*;"))
            .collect();
        globs.join(" ")
    };
    let modules: Vec<String> = (0..60)
        .map(|one| format!("mod g{one} {{ {} }}", globs(one)))
        .collect();
    let text = format!(
        "m! {{ mod x; }} use g0::*; fn f() {{ x::f(); }}\n{}",
        modules.join("\n")
    );
    let fs = files(&text, &[]);
    let start = std::time::Instant::now();
    let all = pulled(&read(&fs, ROOT));
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    assert!(all.iter().any(|one| one.starts_with("crate::x f ")));
}
