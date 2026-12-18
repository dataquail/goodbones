//! The cargo family as each verb shows it, and the adapter it reads the workspace through.

use goodbones_cargo::{CargoDependencyKind, CargoWorkspaceClient};
use goodbones_core::testing::FileSystemFake;

use crate::composition::packs;
use crate::tests::{invoke, write};

const POLICY: &str = r#"
resolve: { scopes: [{ files: "", language: rust }] }
baseline: .architecture-baseline.json
tree:
  "crates/{module}/":
    layout: open
    cargo: { message: A crate takes serde. Nothing else., package: "{module}", external: [serde] }
"#;

fn member(name: &str, dependencies: &str) -> String {
    format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{dependencies}")
}

fn repository(dependencies: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "architecture.yaml", POLICY);
    write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    write(root, "crates/a/Cargo.toml", &member("a", dependencies));
    write(root, "crates/a/src/lib.rs", "pub fn a() {}\n");
    dir
}

const TWO: &str = "serde = \"1\"\ntokio = \"1\"\n";

#[test]
fn a_finding_is_baselined_and_goes_stale_as_any_other_does() {
    let dir = repository(TWO);
    let root = dir.path();
    let check = || invoke(root, &["check", "crates"], &[], false);

    let (result, terminal, _) = check();
    assert_eq!(result.unwrap_err().message, "architecture violations");
    assert!(
        terminal
            .stdout
            .borrow()
            .contains("[crates-module/cargo] A crate takes serde. Nothing else. (`a` takes external crate `tokio` as a dependency)"),
        "{}",
        terminal.stdout.borrow()
    );

    let (result, terminal, _) = invoke(root, &["conformance", "crates", "--json"], &[], false);
    assert_eq!(result, Ok(()));
    let snapshot: serde_json::Value = serde_json::from_str(&terminal.stdout.borrow()).unwrap();
    assert_eq!(snapshot["violations"][0]["kind"], "cargo");

    assert_eq!(invoke(root, &["baseline", "crates"], &[], false).0, Ok(()));
    let baseline = std::fs::read_to_string(root.join(".architecture-baseline.json")).unwrap();
    assert!(
        baseline.contains("cargo|crates-module/cargo|crates/a/Cargo.toml|tokio"),
        "{baseline}"
    );
    assert_eq!(check().0, Ok(()));

    write(root, "crates/a/Cargo.toml", &member("a", "serde = \"1\"\n"));
    assert_eq!(check().0.unwrap_err().message, "stale baseline entries");
}

#[test]
fn explain_says_what_a_manifest_may_take() {
    let dir = repository("");
    let explain = |file: &str| {
        let (result, terminal, _) = invoke(dir.path(), &["explain", file], &[], false);
        assert_eq!(result, Ok(()));
        terminal.stdout.borrow().clone()
    };
    let said = explain("crates/a/Cargo.toml");
    assert!(
        said.ends_with(
            "\n  as a Cargo.toml (cargo):\n    crates-module/cargo — A crate takes serde.\n    package: a\n    external: serde\n"
        ),
        "{said}"
    );
    assert!(!explain("crates/a/src/lib.rs").contains("(cargo)"));
    let real = dir.path().canonicalize().unwrap();
    for spelled in [
        "./crates/a/Cargo.toml",
        "crates/b/../a/Cargo.toml",
        &real.join("crates/a/Cargo.toml").to_string_lossy(),
    ] {
        assert!(explain(spelled).contains("external: serde"), "{spelled}");
    }
}

#[test]
fn a_workspace_that_cannot_be_read_fails_the_run_rather_than_passing_it() {
    let failure = |dir: &tempfile::TempDir| {
        invoke(dir.path(), &["check", "crates"], &[], false)
            .0
            .unwrap_err()
            .message
    };
    let dir = repository("");
    write(dir.path(), "crates/b/Cargo.toml", "[package");
    let message = failure(&dir);
    assert!(message.contains("\n  crates/b/Cargo.toml: "), "{message}");

    // No Rust scope resolves here, so only this family asks for the manifest. The sources are
    // read first, over the empty index that stands for it.
    let dir = repository("");
    write(
        dir.path(),
        "architecture.yaml",
        &POLICY.replace(
            "{ files: \"\", language: rust }",
            "{ files: \"^web/\", language: typescript, options: { tsconfig: tsconfig.json } }",
        ),
    );
    write(dir.path(), "tsconfig.json", "{}");
    std::fs::remove_file(dir.path().join("Cargo.toml")).unwrap();
    let message = failure(&dir);
    assert!(
        message.contains("which cannot be read: Cargo.toml"),
        "{message}"
    );
}

/// What base mode relies on: the workspace is the one the file system holds, not the disk's.
#[test]
fn each_tree_answers_for_its_own_workspace() {
    let tree = |dependencies: &str| {
        FileSystemFake::default()
            .with(
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/*\"]\n[workspace.dependencies]\ntokio = { version = \"1\", features = [\"rt\"] }\n",
            )
            .with("crates/a/Cargo.toml", &member("a", dependencies))
            .with("crates/a/src/lib.rs", "#![forbid(unsafe_code)]\n")
    };
    let taken = |fs: &FileSystemFake| {
        let packs = packs(fs);
        let workspace = packs.cargo_workspace().workspace("Cargo.toml").unwrap();
        assert_eq!(workspace.crates[0].roots[0].forbids_unsafe, Some(true));
        workspace.crates[0].dependencies.clone()
    };
    let (base, head) = (tree(""), tree("tokio.workspace = true\n"));
    assert_eq!(taken(&base), []);
    let head = taken(&head);
    assert_eq!(head.len(), 1);
    assert_eq!(head[0].package, "tokio");
    assert_eq!(head[0].kind, CargoDependencyKind::Normal);
    assert_eq!(head[0].features, ["rt"]);
    assert!(!head[0].workspace);
}

/// Through the bin's own reader, with `policy` for the `cargo` key and nothing in the tree.
/// The sources walked are in `walked`, which does not narrow what the family judges.
fn checked(dir: &tempfile::TempDir, walked: &str, cargo: &str) -> String {
    write(
        dir.path(),
        "architecture.yaml",
        &format!(
            "resolve: {{ scopes: [{{ files: \"\", language: rust }}] }}\ncargo: {cargo}\ntree: {{}}\n"
        ),
    );
    let (_, terminal, _) = invoke(dir.path(), &["check", walked], &[], false);
    terminal.stdout.borrow().clone()
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_not_walked_for_manifests() {
    let dir = repository("");
    // One back to the repository, twice over, and one to a crate elsewhere in it.
    for link in ["crates/a/up", "crates/a/again"] {
        std::os::unix::fs::symlink(dir.path(), dir.path().join(link)).unwrap();
    }
    write(dir.path(), "vendor/x/Cargo.toml", &member("x", ""));
    std::os::unix::fs::symlink(dir.path().join("vendor/x"), dir.path().join("crates/a/x")).unwrap();
    write(dir.path(), "crates/a/stray/Cargo.toml", &member("s", ""));
    // The walk for sources follows links, as the TypeScript engine's does, so it is kept away.
    let said = checked(
        &dir,
        "vendor",
        "{ checks: { members: { message: m, within: [\"crates/**\"] } } }",
    );
    assert_eq!(said.matches("[cargo/members]").count(), 1, "{said}");
    assert!(said.contains("crates/a/stray/Cargo.toml"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_member_reached_through_a_link_is_no_stray() {
    let dir = repository("");
    let root = dir.path();
    std::fs::rename(root.join("crates"), root.join("real")).unwrap();
    std::os::unix::fs::symlink("real", root.join("crates")).unwrap();
    write(root, "real/a/stray/Cargo.toml", &member("s", ""));
    write(root, "src/lib.rs", "");
    for members in ["crates/*", "real/*"] {
        write(
            root,
            "Cargo.toml",
            &format!("[workspace]\nmembers = [\"{members}\"]\n"),
        );
        for (within, stray) in [("**", "real/a/stray"), ("crates/**", "crates/a/stray")] {
            let said = checked(
                &dir,
                "src",
                &format!("{{ checks: {{ members: {{ message: m, within: [\"{within}\"] }} }} }}"),
            );
            assert_eq!(said.matches("[cargo/members]").count(), 1, "{said}");
            assert!(said.contains(&format!("{stray}/Cargo.toml")), "{said}");
        }
    }
}

#[test]
fn a_root_that_cannot_be_read_is_no_pass() {
    let dir = repository("");
    write(
        dir.path(),
        "crates/a/src/lib.rs",
        "#![forbid(unsafe_code)]\n",
    );
    write(dir.path(), "crates/a/tests/t.rs", "fn (");
    write(
        dir.path(),
        "crates/a/Cargo.toml",
        "[package]\nname = \"a\"\n[[bin]]\nname = \"far\"\npath = \"../../../far.rs\"\n",
    );
    let said = checked(
        &dir,
        "crates",
        "{ checks: { forbidUnsafe: { message: f } } }",
    );
    for expected in [
        "crates/a/tests/t.rs\n      [cargo/forbidUnsafe] f (`crates/a/tests/t.rs`, a root of `a`, cannot be read",
        "crates/a/Cargo.toml\n      [cargo/forbidUnsafe] f (`../far.rs`, a root of `a`, cannot be read",
    ] {
        assert!(said.contains(expected), "{said}\nlacks {expected}");
    }
    assert_eq!(said.matches("[cargo/forbidUnsafe]").count(), 2, "{said}");
}

/// Cargo makes a path dependency of a member a member, listed or not.
#[test]
fn a_members_path_dependency_is_judged_as_a_member() {
    let dir = repository("b = { path = \"../../libs/b\" }\n");
    write(
        dir.path(),
        "libs/b/Cargo.toml",
        &member("b", "tokio = \"1\"\n"),
    );
    write(dir.path(), "libs/b/src/lib.rs", "");
    let said = checked(
        &dir,
        "crates",
        "{ checks: { lints: { message: l }, members: { message: m, within: [\"libs/*\"] } } }",
    );
    assert!(
        said.contains("libs/b/Cargo.toml\n      [cargo/lints]"),
        "{said}"
    );
    assert!(!said.contains("[cargo/members]"), "{said}");
}
