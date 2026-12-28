//! The files an entry of `members` or `surface` is about, by its `files` and `except`.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::members::member_rules_selecting;
use goodbones_core::modules::policy::domain::surface::surface_rules_selecting;
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

fn with_policy<T>(tree: &str, ask: impl FnOnce(&LoadedPolicy<'_>) -> T) -> Result<T, String> {
    let text =
        format!("resolve: {{ scopes: [{{ files: \"\", language: typescript }}] }}\ntree:\n{tree}");
    let language = TableLanguage::typescript(FactExtractorFake::new());
    let languages: [&dyn Language; 1] = [&language];
    let policy = load_policy(&LoadPolicyInput {
        repo_root: "/repo",
        config_path: "/repo/architecture.yaml",
        manifest: &parse_yaml(&text).unwrap().value,
        locate: None,
        languages: &languages,
        file_system: &FileSystemFake::new(Vec::<String>::new(), &[]),
        extensions: &[],
        uninstalled: &[],
        now: 0.0,
    })
    .map_err(|error| error.to_string())?;
    Ok(ask(&policy))
}

/// Which of `files` an entry of each family is about, where both state the same.
fn of_each(node: &str, stated: &str, files: &[&str]) -> [Result<Vec<String>, String>; 2] {
    [
        format!("members: [{{ message: m, subject: calls, {stated} }}]"),
        format!("surface: [{{ message: m, {stated} }}]"),
    ]
    .map(|entry| {
        let tree = format!("  {node}:\n    layout: open\n    {entry}\n");
        with_policy(&tree, |policy| {
            let rules = policy.per_file_rules();
            let selected = files.iter().filter(|file| {
                !member_rules_selecting(rules.members, file).is_empty()
                    || !surface_rules_selecting(rules.surface, file).is_empty()
            });
            selected.map(|one| (*one).to_owned()).collect::<Vec<_>>()
        })
    })
}

fn about(node: &str, stated: &str, files: &[&str]) -> Vec<String> {
    let [members, surface] = of_each(node, stated, files).map(Result::unwrap);
    assert_eq!(members, surface);
    members
}

fn refused(node: &str, stated: &str) -> String {
    let [members, surface] = of_each(node, stated, &[]).map(Result::unwrap_err);
    assert_eq!(members, surface.replace("surface", "members"));
    members
}

const FILES: &[&str] = &[
    "src/a.ts",
    "src/a_test.ts",
    "src/x/a.ts",
    "src/x/a_test.ts",
    "src/x/y/a.ts",
    "lib/a.ts",
];

#[test]
fn files_and_except_say_which_files_an_entry_is_about() {
    let about = |stated: &str| about("src/", stated, FILES);
    assert_eq!(
        about("match: f"),
        [
            "src/a.ts",
            "src/a_test.ts",
            "src/x/a.ts",
            "src/x/a_test.ts",
            "src/x/y/a.ts"
        ]
    );
    assert_eq!(
        about(r#"files: "x/*.ts""#),
        ["src/x/a.ts", "src/x/a_test.ts"]
    );
    assert_eq!(
        about(r#"files: "**/{one}_test.ts""#),
        ["src/a_test.ts", "src/x/a_test.ts"]
    );
    assert_eq!(
        about(r#"except: "**/*_test.ts""#),
        ["src/a.ts", "src/x/a.ts", "src/x/y/a.ts"]
    );
    assert_eq!(
        about(r#"files: ["*.ts", "x/**"], except: ["src/x/y/**", "**/*_test.ts"]"#),
        ["src/a.ts", "src/x/a.ts"]
    );
}

#[test]
fn a_file_key_takes_an_except_and_no_files() {
    let key = r#""{name}.ts""#;
    assert_eq!(about(key, r#"except: "a.ts""#, &["a.ts", "b.ts"]), ["b.ts"]);
    let why = refused(key, r#"files: "a.ts""#);
    assert!(why.contains("files"), "{why}");
}

#[test]
fn a_glob_that_except_leaves_no_file_is_refused() {
    for stated in [
        r#"except: "src/**""#,
        r#"files: "x/**", except: "src/x/**""#,
        r#"files: ["*.ts", "x/**"], except: "src/x/**""#,
    ] {
        let why = refused("src/", stated);
        assert!(why.contains("could not be shown to report"), "{why}");
    }
    let why = refused("src/", r#"files: "*.sql""#);
    assert!(why.contains("no file of that ending is judged"), "{why}");
}

#[test]
fn a_capture_of_files_is_the_same_one_in_each_glob() {
    let one = r#"files: "{a}/{b}.ts", match: "{b|pascal}""#;
    let same = r#"files: ["x/{a}.ts", "y/{a}.ts"], match: "{a}*""#;
    // It is the node's in each, whatever they declare.
    let of_node = r#"files: ["{b}/x.ts", "y.ts"], match: "{m}*""#;
    for stated in [one, same, of_node] {
        about("\"src/{m}/\"", stated, &[]);
    }
    let other = r#"files: ["{a}/{b}.ts", "x/{b}.ts"]"#;
    for reader in [
        r#"match: "{b}""#,
        r#"matchNot: "{b}""#,
        r#"allow: "{b}""#,
        r#"except: "src/{b}/z.ts""#,
    ] {
        let why = refused("src/", &format!("{other}, {reader}"));
        assert!(why.contains("Write an entry for each glob"), "{why}");
    }
    let why = refused("src/", r#"files: "{a}.ts", match: "{b}""#);
    assert!(why.contains("{b}"), "{why}");
}
