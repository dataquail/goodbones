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
