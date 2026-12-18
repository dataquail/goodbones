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
