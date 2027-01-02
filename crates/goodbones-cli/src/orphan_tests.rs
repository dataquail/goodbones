//! An orphans rule with `buildTargets: true` over Rust: what counts as declared, and as a target.
//! The rule rests on which `mod` is an edge, so a change to one of these would break it in silence.

use std::path::Path;

use serde_json::Value;

use crate::tests::{invoke, write};

const POLICY: &str = r#"
resolve: { scopes: [{ files: "", language: rust }], unresolved: off }
graph:
  orphans: [{ name: declared, message: No mod declares it., within: "a/**", buildTargets: true }]
tree: { "a/": { layout: open, children: {} } }
"#;
const PACKAGE: &str = "[package]\nname = \"a\"\nedition = \"2024\"\n";

fn repository(policy: &str, package: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "architecture.yaml", policy);
    write(root, "Cargo.toml", "[workspace]\nmembers = [\"a\"]\n");
    write(
        root,
        "a/Cargo.toml",
        &format!("{PACKAGE}{}", package.replace("; ", "\n")),
    );
    for (file, text) in files {
        write(root, &format!("a/{file}"), text);
    }
    dir
}

/// The files under `a/` that the rule reports.
fn orphans(package: &str, files: &[(&str, &str)]) -> Vec<String> {
    orphans_in(repository(POLICY, package, files).path())
}

fn orphans_in(root: &Path) -> Vec<String> {
    let (result, terminal, _) = invoke(root, &["check", "a", "--json"], &[], false);
    let printed = terminal.stdout.take();
    let read: Value =
        serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
    let found = read["violations"].as_array().unwrap().iter();
    found
        .map(|one| {
            assert_eq!(one["ruleName"], "declared", "{one}");
            let file = one["file"].as_str().unwrap();
            file.strip_prefix("a/").unwrap().to_owned()
        })
        .collect()
}

#[test]
fn a_plain_mod_declares_its_file_wherever_it_stands() {
    for declares in [
        "mod x;",
        "#[cfg(test)]\nmod x;",
        "#[cfg(unix)]\nmod x;",
        "#![cfg(test)]\nmod x;",
        "mod r#x;",
        // In a macro that is handed it (#418).
        "cfg_if::cfg_if! { if #[cfg(unix)] { mod x; } }",
        "cfg_if! { if #[cfg(unix)] {} else { mod x; } }",
        "cfg_select! { unix => { mod x; } _ => {} }",
        "m! { #[cfg(test)] mod x; }",
        "#[cfg(test)]\nmods![ mod x; ];",
    ] {
        let files = [("src/lib.rs", declares), ("src/x.rs", "")];
        assert_eq!(orphans("", &files), Vec::<String>::new(), "{declares}");
    }
    for declares in [
        "mod m { mod x; }",
        "#[cfg(test)]\nmod m { mod x; }",
        "m! { mod m { mod x; } }",
    ] {
        let files = [("src/lib.rs", declares), ("src/m/x.rs", "")];
        assert_eq!(orphans("", &files), Vec::<String>::new(), "{declares}");
    }
    // The two layouts of a module with children.
    for parent in ["src/x.rs", "src/x/mod.rs"] {
        let files = [
            ("src/lib.rs", "mod x;"),
            (parent, "mod y;"),
            ("src/x/y.rs", ""),
        ];
        assert_eq!(orphans("", &files), Vec::<String>::new(), "{parent}");
    }
}

#[test]
fn what_the_pack_does_not_follow_declares_nothing() {
    for (declares, orphan) in [
        ("", "src/x.rs"),
        ("#[path = \"x.rs\"]\nmod y;", "src/x.rs"),
        ("#[path = \"x.rs\"]\nmod x;", "src/x.rs"),
        ("include!(\"x.rs\");", "src/x.rs"),
        ("macro_rules! m { () => { mod x; } }\nm!();", "src/x.rs"),
        ("mod x {}", "src/x.rs"),
        ("m! { #[path = \"x.rs\"]\nmod y; }", "src/x.rs"),
        ("m! { mod y; }", "src/x.rs"),
        ("m! { mod x {} }", "src/x.rs"),
        ("quote! { mod x; }", "src/x.rs"),
        ("stringify!(mod x;);", "src/x.rs"),
        ("m! { fn f() { mod x; } }", "src/x.rs"),
    ] {
        let files = [("src/lib.rs", declares), ("src/x.rs", "")];
        assert_eq!(orphans("", &files), [orphan], "{declares}");
    }
    // Nor does a file that nothing declares.
    let files = [
        ("src/lib.rs", ""),
        ("src/x.rs", "mod y;"),
        ("src/x/y.rs", ""),
    ];
    assert_eq!(orphans("", &files), ["src/x.rs", "src/x/y.rs"]);
}

#[test]
fn the_root_of_each_target_is_an_entry() {
    for (package, file) in [
        ("", "src/lib.rs"),
        ("", "src/main.rs"),
        ("", "src/bin/x.rs"),
        ("", "src/bin/x/main.rs"),
        ("", "tests/x.rs"),
        ("", "examples/x.rs"),
        ("", "benches/x.rs"),
        ("", "build.rs"),
        ("build = \"x.rs\"", "x.rs"),
        ("; [lib]; path = \"src/x.rs\"", "src/x.rs"),
        ("; [[bin]]; name = \"x\"; path = \"src/x.rs\"", "src/x.rs"),
        ("; [[test]]; name = \"x\"; path = \"src/x.rs\"", "src/x.rs"),
    ] {
        let found = orphans(package, &[("src/lib.rs", ""), (file, "")]);
        // With another library, `src/lib.rs` is a file like any other.
        let expected: &[&str] = if package.contains("[lib]") {
            &["src/lib.rs"]
        } else {
            &[]
        };
        assert_eq!(found, expected, "{package} {file}");
    }
}

/// A module and a root at once has two folders for its children, and one is followed.
#[test]
fn a_child_of_a_module_that_is_a_root_too_is_looked_for_in_one_folder() {
    let files = [
        ("src/lib.rs", "mod live;"),
        ("src/live.rs", "mod k;"),
        ("src/live/k.rs", ""),
        ("src/k.rs", ""),
    ];
    let package = "; [[bin]]; name = \"live\"; path = \"src/live.rs\"";
    assert_eq!(orphans(package, &files), ["src/k.rs"]);
}

#[test]
fn a_file_that_is_only_named_as_a_root_is_not_one() {
    for (package, file) in [
        ("", "src/x/lib.rs"),
        ("", "src/x/main.rs"),
        ("", "src/bin/x/helper.rs"),
        ("", "tests/x/helper.rs"),
        ("", "src/bin/.x.rs"),
        ("", "tests/.x.rs"),
        ("", "src/bin/.x/main.rs"),
        ("autobins = false", "src/bin/x.rs"),
        ("build = false", "build.rs"),
    ] {
        let found = orphans(package, &[("src/lib.rs", ""), (file, "")]);
        assert_eq!(found, [file], "{package}");
    }
}

/// In edition 2015, which a package has that states none, Cargo looks for no target of a kind once the
/// manifest writes one of it.
#[test]
fn a_written_target_ends_the_search_for_others_in_the_edition_2015_alone() {
    let files = [
        ("src/lib.rs", ""),
        ("src/main.rs", ""),
        ("src/tool.rs", ""),
        ("src/bin/x.rs", ""),
        ("tests/t.rs", ""),
        ("tests/x.rs", ""),
        ("examples/x.rs", ""),
    ];
    let targets = "[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n[[test]]\nname = \"t\"\n";
    let found = |edition: &str, of_workspace: &str| {
        let dir = repository(POLICY, "", &files);
        let root = dir.path();
        let workspace = "[workspace]\nmembers = [\"a\"]\n[workspace.package]\n";
        write(root, "Cargo.toml", &format!("{workspace}{of_workspace}\n"));
        let package = format!("[package]\nname = \"a\"\n{edition}\n{targets}");
        write(root, "a/Cargo.toml", &package);
        orphans_in(root)
    };
    let dead = ["src/bin/x.rs", "src/main.rs", "tests/x.rs"];
    assert_eq!(found("", ""), dead);
    assert_eq!(found("edition = \"2015\"", ""), dead);
    let inherited = "edition.workspace = true";
    assert_eq!(found(inherited, "edition = \"2015\""), dead);
    assert_eq!(found("autobins = true", ""), ["tests/x.rs"]);
    let none = Vec::<String>::new();
    assert_eq!(found("edition = \"2018\"", ""), none);
    assert_eq!(found(inherited, "edition = \"2024\""), none);
}

#[test]
fn an_entry_stands_beside_the_targets_and_false_is_as_if_left_out() {
    let files = [("src/lib.rs", ""), ("src/x.rs", "")];
    let check = |of: &str| {
        let dir = repository(&POLICY.replace("buildTargets: true", of), "", &files);
        invoke(dir.path(), &["check", "a"], &[], false).0
    };
    assert_eq!(check("buildTargets: true, entry: \"a/src/x.rs\""), Ok(()));
    let said = check("buildTargets: false, entry: \"a/src/x.rs\"").unwrap_err();
    assert_eq!(said.message, "architecture violations");
    let said = check("buildTargets: false").unwrap_err().message;
    assert!(
        said.contains("the orphans rule \"declared\" names no file"),
        "{said}"
    );
}

/// A folder may have no Rust file yet. That is no fault of the rule, and is counted as vacant.
#[test]
fn a_rule_that_selects_no_file_with_targets_is_vacant_and_not_refused() {
    let policy = POLICY.replace(
        "{ files: \"\", language: rust }",
        "{ files: \"\\\\.rs$\", language: rust }, { files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }",
    );
    let vacant = |files: &[(&str, &str)]| {
        let dir = repository(&policy, "", files);
        write(dir.path(), "tsconfig.json", "{}\n");
        let args = ["conformance", "a", "--json"];
        let (result, terminal, _) = invoke(dir.path(), &args, &[], false);
        assert_eq!(result, Ok(()));
        let read: Value = serde_json::from_str(&terminal.stdout.take()).unwrap();
        let vacant = read["vacant"].as_array().unwrap().iter();
        let of_graph = vacant.filter(|one| one["graph"] == "declared");
        of_graph
            .map(|one| one["node"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let targets = "graph.orphans.buildTargets";
    assert_eq!(vacant(&[("x.ts", "export {};\n")]), [targets]);
    assert_eq!(
        vacant(&[("x.ts", "export {};\n"), ("src/lib.rs", "")]),
        Vec::<String>::new()
    );
    let dir = repository(&POLICY.replace("a/**", "b/**"), "", &[("src/lib.rs", "")]);
    let (result, terminal, _) = invoke(dir.path(), &["conformance", "a", "--json"], &[], false);
    assert_eq!(result, Ok(()));
    let printed = terminal.stdout.take();
    assert!(printed.contains("graph.orphans.within"), "{printed}");
    assert!(!printed.contains(targets), "{printed}");
}

#[test]
fn a_shape_and_explain_know_the_targets_of_the_repository() {
    let files = [("src/lib.rs", ""), ("src/x.rs", "")];
    let package = "; [[bin]]; name = \"x\"; path = \"src/x.rs\"";
    let dir = repository(POLICY, package, &files);
    let root = dir.path();
    write(
        root,
        "architecture.test.yaml",
        "graph:\n  - { name: a target, files: [a/src/x.rs], expect: allowed }\n  - { name: none, files: [a/src/y.rs], expect: refused, by: declared }\n",
    );
    let (result, terminal, _) = invoke(root, &["test"], &[], false);
    assert_eq!(result, Ok(()), "{}", terminal.stdout.take());

    let explained = |file: &str| {
        let (result, terminal, _) = invoke(root, &["explain", file, "a"], &[], false);
        assert_eq!(result, Ok(()));
        terminal.stdout.take()
    };
    let said = "(orphans, and a build target is an entry)";
    assert!(explained("a/src/x.rs").contains(said));
    let of_another = explained("a/src/y.rs");
    assert!(of_another.contains("(orphans)"), "{of_another}");
}
