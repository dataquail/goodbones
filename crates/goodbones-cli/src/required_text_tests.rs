//! What a campaign's ledger and its nudge say of a file that an end state requires: it need not be a
//! file of the sector, nor one that a pack reads.

use std::path::Path;

use goodbones_core::kernel::ordering::Collation;

use crate::browse_tests::{git_in, run_in};
use crate::tests::write;

/// A repository of one sector, `src/ab`, whose end state has these `requires`.
fn requiring(requires: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(
        root,
        "architecture.yaml",
        &format!(
            r#"
resolve: {{ scopes: [{{ files: "", language: typescript, options: {{ tsconfig: tsconfig.json }} }}] }}
tree: {{ src/: {{ layout: open }} }}
campaigns:
  explained:
    why: w
    how: Say why.
    scope: ["src/**"]
    perimeter: {{ glob: "src/*/" }}
    objectives: {{}}
    endState: {{ "~/": {{ layout: open, requires: [{requires}] }} }}
"#
        ),
    );
    write(root, "src/ab/index.ts", "export {};\n");
    dir
}

fn passes(root: &Path, argv: &[&str]) -> (bool, String) {
    let said = run_in(root, argv, &Collation::root(), None);
    (said.code == 0, said.stdout + &said.stderr)
}

/// The holdouts that the one ledger of a repository carries.
fn carried(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root.join(".architecture-campaigns/explained")).unwrap() {
        let path = entry.unwrap().path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let read: serde_json::Value = serde_json::from_str(&text).unwrap();
        let sectors = read["sectors"].as_object().into_iter().flatten();
        for (_, sector) in sectors {
            let holdouts = sector["holdouts"].as_array().into_iter().flatten();
            found.extend(holdouts.map(|one| one.as_str().unwrap().to_owned()));
        }
    }
    found
}

#[test]
fn a_ledger_names_a_required_file_outside_the_sector_by_its_whole_path() {
    let dir = requiring(
        r#"{ id: why, message: m, files: index.ts, paths: ["docs/a/x.md", "docs/b/x.md", "~/docs/b/x.md"], content: { regex: "^because" } }"#,
    );
    let root = dir.path();
    write(root, "docs/a/x.md", "because");
    write(root, "docs/b/x.md", "no");
    write(root, "src/ab/docs/b/x.md", "because");
    assert!(passes(root, &["objectives", "clear", "src"]).0);
    assert_eq!(carried(root), ["/docs/b/x.md#src/ab/index.ts, by why"]);
    assert!(passes(root, &["check", "src"]).0);
    // The one is mended and another broken: by its name alone, the ledger carried them all.
    for broken in ["docs/a/x.md", "src/ab/docs/b/x.md"] {
        write(root, "docs/b/x.md", "because");
        write(root, broken, "no");
        assert!(!passes(root, &["check", "src"]).0, "{broken}");
        write(root, broken, "because");
    }
}

#[test]
fn a_ledger_says_which_text_a_required_file_lacks() {
    let dir = requiring(
        r#"{ id: why, message: m, files: index.ts, paths: ["~/WHY.md"], content: { regex: because } }, { id: owner, message: m, files: index.ts, paths: ["~/WHY.md"], content: { regex: "owner:" } }"#,
    );
    let root = dir.path();
    write(root, "src/ab/WHY.md", "owner: me");
    assert!(passes(root, &["objectives", "clear", "src"]).0);
    assert_eq!(carried(root), ["WHY.md#src/ab/index.ts, by why"]);
    assert!(passes(root, &["check", "src"]).0);
    for text in ["because", "neither"] {
        write(root, "src/ab/WHY.md", text);
        assert!(!passes(root, &["check", "src"]).0, "{text}");
    }
}

#[test]
fn a_change_of_a_file_that_an_end_state_requires_touches_the_sector() {
    for file in ["src/ab/WHY.md", "docs/WHY.md"] {
        let path = file.replace("src/ab/", "~/");
        let dir = requiring(&format!(
            r#"{{ id: why, message: m, files: index.ts, paths: ["{path}"], content: {{ regex: "^because" }} }}"#
        ));
        let root = dir.path();
        write(root, file, "because");
        assert!(passes(root, &["objectives", "clear", "src"]).0);
        git_in(root, &["init", "-q"]);
        git_in(root, &["add", "-A"]);
        git_in(root, &["commit", "-qm", "x"]);
        for base in [&[][..], &["--base", "HEAD"]] {
            let argv = [&["campaigns", "status", "src", "--changed"][..], base].concat();
            write(root, file, "no");
            let (is_ok, text) = passes(root, &argv);
            assert!(!is_ok && text.contains("by why"), "{file} {base:?}: {text}");
            std::fs::remove_file(root.join(file)).unwrap();
            let (is_ok, text) = passes(root, &argv);
            assert!(!is_ok && text.contains(file), "{file} {base:?}: {text}");
            write(root, file, "because of it");
            let (is_ok, text) = passes(root, &argv);
            assert!(is_ok && text.contains("src/ab"), "{file} {base:?}: {text}");
            write(root, file, "because");
        }
    }
}

/// `docs/WHY.md` asked for by each of these files, right and committed.
fn asked_by(asking: &str, path: &str) -> tempfile::TempDir {
    let dir = requiring(&format!(
        r#"{{ id: why, message: m, files: "{asking}", paths: ["{path}"], content: {{ regex: "^because" }} }}"#
    ));
    let root = dir.path();
    write(root, &path.replace("~/", "src/ab/"), "because");
    assert!(passes(root, &["objectives", "clear", "src"]).0);
    git_in(root, &["init", "-q"]);
    commit(root);
    dir
}

fn commit(root: &Path) {
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-qm", "x"]);
}

#[test]
fn a_rename_counts_for_its_old_name_too() {
    let ways = [
        ("docs/WHY.md", "docs/WHY.md", "docs/OLD.md"),
        ("docs/WHY.md", "docs", "d2"),
        ("~/WHY.md", "src/ab/WHY.md", "src/ab/OLD.md"),
    ];
    for (path, from, to) in ways {
        for base in [&[][..], &["--base", "HEAD"]] {
            let dir = asked_by("index.ts", path);
            let root = dir.path();
            git_in(root, &["mv", from, to]);
            assert!(!passes(root, &["check", "src"]).0, "{from}");
            let argv = [&["campaigns", "status", "src", "--changed"][..], base].concat();
            let (is_ok, text) = passes(root, &argv);
            let missing = path.replace("~/", "src/ab/");
            assert!(!is_ok && text.contains(&missing), "{from} {base:?}: {text}");
        }
    }
    // Renamed with an edit, and committed.
    let dir = asked_by("index.ts", "docs/WHY.md");
    let root = dir.path();
    let long = "because\n1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    write(root, "docs/WHY.md", long);
    commit(root);
    git_in(root, &["mv", "docs/WHY.md", "docs/OLD.md"]);
    write(root, "docs/OLD.md", &long.replace('5', "five"));
    commit(root);
    let since = [
        "campaigns",
        "status",
        "src",
        "--changed",
        "--base",
        "HEAD~1",
    ];
    let (is_ok, text) = passes(root, &since);
    assert!(!is_ok && text.contains("docs/WHY.md"), "{text}");
}

#[test]
fn a_file_that_a_rename_makes_one_that_asks_is_judged() {
    let dir = asked_by("index.ts", "docs/WHY.md");
    let root = dir.path();
    git_in(root, &["mv", "src/ab/index.ts", "src/ab/i.ts"]);
    write(root, "docs/WHY.md", "no");
    commit(root);
    assert!(passes(root, &["check", "src"]).0);
    git_in(root, &["mv", "src/ab/i.ts", "src/ab/index.ts"]);
    assert!(!passes(root, &["check", "src"]).0);
    let (is_ok, text) = passes(root, &["campaigns", "status", "src", "--changed"]);
    let said = "/docs/WHY.md#src/ab/index.ts, by why";
    assert!(!is_ok && text.contains(said), "{text}");
}

#[test]
fn the_nudge_names_a_wrong_text_that_one_more_file_asks_for() {
    let dir = asked_by("*.ts", "docs/WHY.md");
    let root = dir.path();
    write(root, "docs/WHY.md", "no");
    let concede = [
        "objectives",
        "concede",
        "explained",
        "--reason",
        "r",
        "--by",
        "me@example.com",
        "src",
    ];
    let (is_ok, text) = passes(root, &concede);
    assert!(is_ok, "{text}");
    commit(root);
    let changed = ["campaigns", "status", "src", "--changed"];
    write(root, "src/ab/b.ts", "export {};\n");
    let (is_ok, text) = passes(root, &changed);
    let said = "/docs/WHY.md#src/ab/b.ts, by why";
    assert!(
        !is_ok && text.contains(&format!("+end-state-structure: {said}")),
        "{text}"
    );
    std::fs::remove_file(root.join("src/ab/index.ts")).unwrap();
    let (_, text) = passes(root, &changed);
    assert!(text.contains(said), "{text}");
}

#[test]
fn explain_needs_no_root_where_a_text_is_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "tsconfig.json", "{}");
    write(
        root,
        "architecture.yaml",
        r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
tree: { src/: { layout: open, requires: [{ id: why, message: m, files: "index.ts", paths: ["{dir}/WHY.md"], content: { regex: because } }] } }
"#,
    );
    write(root, "src/index.ts", "export {};\n");
    write(root, "src/WHY.md", "because");
    let (is_ok, text) = passes(root, &["explain", "src/index.ts"]);
    assert!(is_ok && text.contains("src/WHY.md"), "{text}");
    assert!(text.contains("no root is named"), "{text}");
    let (is_ok, text) = passes(root, &["explain", "src/WHY.md", "src"]);
    assert!(
        is_ok && text.contains("/because/, by src/index.ts"),
        "{text}"
    );
    assert!(!text.contains("no root is named"), "{text}");
}

#[test]
fn the_nudge_writes_a_required_file_as_the_ledger_does_wherever_it_names_it() {
    for (path, entry) in [
        ("docs/WHY.md", "/docs/WHY.md#src/ab/index.ts, by why"),
        ("~/WHY.md", "WHY.md#src/ab/index.ts, by why"),
    ] {
        let dir = asked_by("index.ts", path);
        let root = dir.path();
        write(root, &path.replace("~/", "src/ab/"), "no");
        let (_, text) = passes(root, &["campaigns", "status", "src", "--changed"]);
        for said in [
            format!("      {entry}  end-state-structure"),
            format!("+end-state-structure: {entry}"),
        ] {
            assert!(text.contains(&said), "{text}");
        }
    }
}
