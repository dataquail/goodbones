//! What a file owes by `requires`: which files an entry is about, the captures it reads off them,
//! and the paths those fill.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::evaluate::structure::evaluate_structure;
use goodbones_core::modules::policy::load::{LoadPolicyInput, load_policy};
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

/// The rule and the missing path of each thing the file owes, where `there` exists.
fn owed_beside(tree: &str, there: &[&str], file: &str) -> Vec<String> {
    let text =
        format!("resolve: {{ scopes: [{{ files: \"\", language: typescript }}] }}\ntree:\n{tree}");
    let language = TableLanguage::typescript(FactExtractorFake::new());
    let languages: [&dyn Language; 1] = [&language];
    let files = FileSystemFake::new(there.iter().map(|one| (*one).to_owned()), &[]);
    let policy = load_policy(&LoadPolicyInput {
        repo_root: "/repo",
        config_path: "/repo/architecture.yaml",
        manifest: &parse_yaml(&text).unwrap().value,
        locate: None,
        languages: &languages,
        file_system: &files,
        extensions: &[],
        uninstalled: &[],
        now: 0.0,
    })
    .unwrap();
    evaluate_structure(&policy.structure, &files, file)
        .into_iter()
        .map(|one| format!("{} {}", one.rule_name, one.subject.unwrap_or_default()))
        .collect()
}

fn owed(tree: &str, file: &str) -> Vec<String> {
    owed_beside(tree, &[], file)
}

const TESTS: &str = r#"
  src/:
    layout: open
    requires:
      - id: unit
        message: m
        files: "**/{subject}_test.ts"
        except: "**/*_integration_test.ts"
        paths: ["{dir}/{subject}.ts"]
      - id: integration
        message: m
        files: "**/{subject}_integration_test.ts"
        paths: ["{dir}/{subject}.ts"]
"#;

#[test]
fn a_test_owes_the_subject_of_its_own_ending() {
    assert_eq!(owed(TESTS, "src/a/x_test.ts"), ["unit src/a/x.ts"]);
    assert_eq!(
        owed(TESTS, "src/a/b/x_integration_test.ts"),
        ["integration src/a/b/x.ts"]
    );
    // `**/` is no folder too.
    assert_eq!(owed(TESTS, "src/x_test.ts"), ["unit src/x.ts"]);
    assert!(owed(TESTS, "src/a/x.ts").is_empty());
    assert!(owed(TESTS, "other/x_test.ts").is_empty());
    // A name is never empty.
    assert!(owed(TESTS, "src/a/_test.ts").is_empty());
    assert!(owed_beside(TESTS, &["src/a/x.ts"], "src/a/x_test.ts").is_empty());
}

#[test]
fn the_first_of_two_captures_takes_the_most() {
    let tree = r#"
  src/:
    layout: open
    requires:
      - { id: split, message: m, files: "{a}_{b}.ts", paths: ["{a}/{b}"] }
"#;
    assert_eq!(owed(tree, "src/x_y_z.ts"), ["split x_y/z"]);
    assert_eq!(owed(tree, "src/x_y.ts"), ["split x/y"]);
    // A capture crosses no folder.
    assert!(owed(tree, "src/x/y_z.ts").is_empty());
}

#[test]
fn the_first_glob_that_matches_gives_the_captures() {
    let tree = |files: &str| {
        format!(
            r#"
  src/:
    layout: open
    requires:
      - {{ id: first, message: m, files: {files}, paths: ["{{dir}}/{{x}}.md"] }}
"#
        )
    };
    let long_first = tree(r#"["{x}_live_test.ts", "{x}_test.ts"]"#);
    let short_first = tree(r#"["{x}_test.ts", "{x}_live_test.ts"]"#);
    assert_eq!(owed(&long_first, "src/a_live_test.ts"), ["first src/a.md"]);
    assert_eq!(
        owed(&short_first, "src/a_live_test.ts"),
        ["first src/a_live.md"]
    );
    assert_eq!(owed(&long_first, "src/a_test.ts"), ["first src/a.md"]);
}

#[test]
fn globs_may_declare_their_captures_in_any_order() {
    let tree = r#"
  src/:
    layout: open
    requires:
      - { id: o, message: m, files: ["{a}/{b}.x.ts", "{b}/deep/{a}.y.ts"], paths: ["{a}-{b}"] }
"#;
    assert_eq!(owed(tree, "src/p/q.x.ts"), ["o p-q"]);
    assert_eq!(owed(tree, "src/p/deep/q.y.ts"), ["o q-p"]);
}

#[test]
fn a_capture_of_the_node_is_held_to_its_value() {
    let tree = r#"
  "src/{module}/":
    layout: open
    requires:
      - id: own
        message: m
        files: "{module}2_{x}.ts"
        except: "src/*/{module}2_{module}.ts"
        paths: ["docs/{module}/{x}.md"]
"#;
    assert_eq!(owed(tree, "src/a/a2_b.ts"), ["own docs/a/b.md"]);
    assert!(owed(tree, "src/a/b2_b.ts").is_empty());
    assert!(owed(tree, "src/a/a2_a.ts").is_empty());
}

#[test]
fn except_names_a_whole_path() {
    let tree = r#"
  "src/{m}/":
    layout: open
    requires:
      - { id: a, message: m, files: "{x}.*", except: "src/*/z.ts", paths: ["{x}.md"] }
      - { id: b, message: m, files: "{x}.*", except: "src/{m}/z.ts", paths: ["{x}.md"] }
"#;
    assert!(owed(tree, "src/a/z.ts").is_empty());
    assert_eq!(owed(tree, "src/a/z.tsx"), ["a z.md", "b z.md"]);
}

#[test]
fn an_entry_without_files_is_about_the_whole_node() {
    let tree = r#"
  src/:
    layout: open
    requires: [{ id: all, message: m, paths: ["docs/{base}.md"] }]
    children:
      "{port}_repository.ts":
        requires: [{ id: port, message: m, paths: ["{dir}/{port}/live.ts"] }]
"#;
    assert_eq!(owed(tree, "src/a/b.view.ts"), ["all docs/b.view.md"]);
    let port = owed(tree, "src/todo_repository.ts");
    assert_eq!(port.len(), 2);
    assert!(port.contains(&"port src/todo/live.ts".to_owned()));
    assert!(port.contains(&"all docs/todo_repository.md".to_owned()));
}

#[test]
fn a_file_at_the_root_owes_a_path_there() {
    let tree = r#"
  "{x}.config.ts":
    requires: [{ id: root, message: m, paths: ["{dir}/{x}.md"] }]
"#;
    assert_eq!(owed(tree, "vite.config.ts"), ["root vite.md"]);
}

#[test]
fn a_string_takes_the_captures_of_its_key_in_a_closed_folder() {
    let tree = r#"
  "src/{module}/":
    children:
      "{port}_repository.ts":
        message: m
        requires: ["{port}_fake.ts", "../{module}.md", "{base}.md"]
        requiresNot: ["{module}_repository.ts"]
      "{base}.view.ts": { requires: ["{base}.md"] }
"#;
    let rule = "src-module/{port}_repository.ts/requires";
    assert_eq!(
        owed(tree, "src/a/todo_repository.ts"),
        [
            format!("{rule} src/a/todo_fake.ts"),
            format!("{rule} src/a.md"),
            format!("{rule} src/a/todo_repository.md"),
        ]
    );
    assert!(owed(tree, "src/a/a_repository.ts").is_empty());
    // The folder admits what the key names, and no other file.
    assert_eq!(
        owed(tree, "src/a/todo_client.ts"),
        ["src-module/layout todo_client.ts"]
    );
    // `{base}` stays the whole stem, beside a capture of that name.
    assert_eq!(
        owed(tree, "src/a/x.view.ts"),
        ["src-module/{base}.view.ts/requires src/a/x.view.md"]
    );
}

#[test]
fn a_name_is_filled_as_text() {
    let tree = r#"
  src/:
    layout: open
    requires: [{ id: t, message: m, files: "{x}.ts", paths: ["{dir}/{x}.md"] }]
"#;
    assert_eq!(owed(tree, "src/[a+b]$1{dir}.ts"), ["t src/[a+b]$1{dir}.md"]);
}
