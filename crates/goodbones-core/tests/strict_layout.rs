//! `layout: strict`: a folder that is closed to every file, and not only to source.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use goodbones_core::kernel::violation::Violation;
use goodbones_core::kernel::walked::{Entry, Standing};
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_entries::evaluate_entries_use_case;
use goodbones_core::modules::policy::use_cases::evaluate_tree::evaluate_tree_use_case;
use goodbones_core::modules::policy::use_cases::explain_file::{
    Strictness, Whereabouts, explain_file_use_case,
};
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

fn with_policy<T>(tree: &str, ask: impl FnOnce(&LoadedPolicy<'_>) -> T) -> Result<T, String> {
    let text =
        format!("resolve: {{ scopes: [{{ files: \"\", language: typescript }}] }}\ntree:\n{tree}");
    let language = TableLanguage::typescript(FactExtractorFake::new());
    let languages: [&dyn Language; 1] = [&language];
    let files = FileSystemFake::new(Vec::<String>::new(), &[]);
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
    .map_err(|error| error.to_string())?;
    Ok(ask(&policy))
}

/// A file that a walk for strict folders finds.
fn found(file: &str) -> Whereabouts {
    Whereabouts {
        standing: Standing::Entry(Entry {
            path: file.to_owned(),
            unentered: false,
        }),
        is_source: false,
    }
}

fn refusal(tree: &str) -> String {
    with_policy(tree, |_| ()).unwrap_err()
}

/// Each finding over the files, as its rule, its file and its subject: the sources by the pass over
/// the tree, and every file by the one for strict folders. A path that ends in `/` is a folder no
/// walk enters.
fn said(tree: &str, files: &[&str]) -> Vec<String> {
    let sources: Vec<&str> = files
        .iter()
        .copied()
        .filter(|one| one.ends_with(".ts"))
        .collect();
    let there: Vec<(&str, &str)> = sources.iter().map(|one| (*one, "")).collect();
    let file_system = FileSystemFake::new(Vec::<String>::new(), &there);
    let walked: Vec<String> = sources.iter().map(|one| (*one).to_owned()).collect();
    let entries: Vec<Entry> = files
        .iter()
        .map(|one| Entry {
            path: one.trim_end_matches('/').to_owned(),
            unentered: one.ends_with('/'),
        })
        .collect();
    let found = with_policy(tree, |policy| {
        let options = CollectOptions::default();
        let tree =
            evaluate_tree_use_case(policy, &file_system, walked.clone(), "x", options).unwrap();
        let mut found = tree.findings.violations;
        found.extend(evaluate_entries_use_case(policy, &entries, &walked));
        found
    });
    let mut out: Vec<String> = found
        .unwrap()
        .iter()
        .map(Violation::fingerprint)
        .map(|one| one.trim_start_matches("structure|").to_owned())
        .collect();
    out.sort();
    out
}

const NOTHING: [&str; 0] = [];

const NESTED: &str = r#"
  src/:
    layout: strict
    children:
      "README.md": {}
      "a/": { children: { "x.ts": {}, "Cargo.toml": {} } }
      "closed/": { layout: closed, children: { "x.ts": {}, "deep/": {} } }
      "open/": { layout: open }
"#;

#[test]
fn a_strict_folder_judges_every_file_and_so_do_those_beneath() {
    assert_eq!(
        said(NESTED, &["src/README.md", "src/a/x.ts", "src/a/Cargo.toml"]),
        NOTHING
    );
    // Names are compared as they are written, to the letter.
    assert_eq!(
        said(
            NESTED,
            &[
                "src/.hidden",
                "src/readme.md",
                "src/a/README.md",
                "src/a/y.ts"
            ]
        ),
        [
            "src/a/layout|src/a/README.md|README.md",
            "src/a/layout|src/a/y.ts|y.ts",
            "src/layout|src/.hidden|.hidden",
            "src/layout|src/readme.md|readme.md",
        ]
    );
}

#[test]
fn a_stated_layout_ends_it_for_what_is_no_source() {
    assert_eq!(
        said(
            NESTED,
            &[
                "src/closed/notes.md",
                "src/closed/deep/notes.md",
                "src/open/notes.md",
                "src/open/stray/notes.md",
                "src/open/z.ts",
            ]
        ),
        NOTHING
    );
    assert_eq!(
        said(NESTED, &["src/closed/y.ts", "src/closed/deep/y.ts"]),
        [
            "src/closed/deep/layout|src/closed/deep/y.ts|y.ts",
            "src/closed/layout|src/closed/y.ts|y.ts",
        ]
    );
}

#[test]
fn a_folder_of_no_key_is_reported_by_the_strict_one_above() {
    assert_eq!(
        said(
            NESTED,
            &[
                "src/a/stray/y.md",
                "src/a/stray/deep/x.ts",
                "src/stray/x.ts",
                "lib/notes.md"
            ]
        ),
        [
            "src/a/layout|src/a/stray/deep/x.ts|src/a/stray/deep",
            "src/a/layout|src/a/stray/y.md|src/a/stray",
            "src/layout|src/stray/x.ts|src/stray",
        ]
    );
    // Below an open or a closed one only source is, as it is without a strict one.
    assert_eq!(
        said(
            NESTED,
            &[
                "src/open/stray/y.ts",
                "src/closed/stray/y.md",
                "src/closed/stray/y.ts"
            ]
        ),
        [
            "src/layout|src/closed/stray/y.ts|src/closed/stray",
            "src/layout|src/open/stray/y.ts|src/open/stray",
        ]
    );
}

#[test]
fn a_strict_folder_in_a_closed_one_takes_what_strays_below_it_and_no_more() {
    let tree = r#"
  src/:
    children:
      "x.ts": {}
      "a/": { layout: strict, children: { "x.ts": {} } }
"#;
    assert_eq!(
        said(
            tree,
            &[
                "src/notes.md",
                "src/b/y.md",
                "src/b/y.ts",
                "src/a/b/y.md",
                "src/a/b/y.ts"
            ]
        ),
        [
            "src/a/layout|src/a/b/y.md|src/a/b",
            "src/a/layout|src/a/b/y.ts|src/a/b",
            "src/taxonomy|src/b/y.ts|src/b",
        ]
    );
}

#[test]
fn strict_wins_where_another_key_opens_the_same_folder() {
    for open in [
        "\"src/*/\": { layout: open }",
        "\"src/\": { layout: open, children: { \"{x}/\": { layout: open } } }",
    ] {
        let tree = format!(
            "  \"src/{{m}}/\": {{ layout: strict, children: {{ \"x.ts\": {{}} }} }}\n  {open}\n"
        );
        assert_eq!(
            said(&tree, &["src/a/x.ts", "src/a/y.ts", "src/a/y.md"]),
            [
                "src-m/layout|src/a/y.md|y.md",
                "src-m/layout|src/a/y.ts|y.ts"
            ],
            "{open}"
        );
    }
    // The names that closed and strict keys list for one folder add up.
    let both = r#"
  "src/{m}/": { layout: strict, children: { "x.ts": {} } }
  "src/*/": { children: { "y.md": {} } }
"#;
    assert_eq!(
        said(both, &["src/a/x.ts", "src/a/y.md", "src/a/z.md"]),
        ["src-m/layout|src/a/z.md|z.md"]
    );
}

const TAKEN_OUT: &str = r#"
  "src/modules/{m}/": { layout: strict, children: { "x.ts": {} } }
  "src/modules/todos/": { layout: open }
"#;

#[test]
fn a_literal_key_takes_its_folder_out_and_explain_says_so() {
    assert_eq!(
        said(
            TAKEN_OUT,
            &[
                "src/modules/todos/a.md",
                "src/modules/todos/a.ts",
                "src/modules/todos/b/a.md"
            ]
        ),
        NOTHING
    );
    // As the taxonomy of a closed one reports it.
    assert_eq!(
        said(TAKEN_OUT, &["src/modules/todos/b/a.ts"]),
        ["src-modules-m/layout|src/modules/todos/b/a.ts|src/modules/todos/b"]
    );
    let of = |file: &str| {
        with_policy(TAKEN_OUT, |policy| {
            explain_file_use_case(policy, &[], &found(file), file).strictness
        })
        .unwrap()
    };
    let out = Some(Strictness::TakenOut {
        strict: "src-modules-m/layout".to_owned(),
        key: "src/modules/todos/".to_owned(),
    });
    assert_eq!(of("src/modules/todos/a.md"), out);
    assert_eq!(of("src/modules/todos/b/a.md"), out);
    assert!(matches!(
        of("src/modules/a/x.ts"),
        Some(Strictness::Admitted(_))
    ));
    assert!(matches!(
        of("src/modules/a/x.md"),
        Some(Strictness::Refused(_))
    ));
    assert!(matches!(
        of("src/modules/a/b/x.md"),
        Some(Strictness::Stray(_))
    ));
    assert_eq!(of("lib/x.md"), None);
}

#[test]
fn a_folder_no_walk_enters_is_one_finding_unless_a_key_of_its_own_allows_it() {
    assert_eq!(
        said(
            NESTED,
            &[
                "src/dist/",
                "src/a/build/",
                "src/open/dist/",
                "src/closed/dist/"
            ]
        ),
        ["src/a/layout|src/a/build|build", "src/layout|src/dist|dist"]
    );
    let allowed = "  src/: { layout: strict, children: { \"dist/\": { layout: open } } }\n";
    assert_eq!(said(allowed, &["src/dist/"]), NOTHING);
}

#[test]
fn a_folder_no_walk_enters_is_a_finding_of_its_own_key_where_no_other_is_strict() {
    let captured = r#"
  "src/{m}/": { layout: strict, children: { "x.ts": {} } }
"#;
    let nested = r#"
  src/: { layout: open, children: { "{m}/": { layout: strict, children: { "x.ts": {} } } } }
"#;
    for (tree, rule) in [(captured, "src-m/layout"), (nested, "src/{m}/layout")] {
        assert_eq!(
            said(tree, &["src/dist/", "src/todo/n.md", "src/todo/x.ts"]),
            [
                format!("{rule}|src/dist|dist"),
                format!("{rule}|src/todo/n.md|n.md")
            ]
        );
    }
}

#[test]
fn a_strict_folder_of_a_name_no_walk_enters_judges_as_a_root_does() {
    let tree = r#"
  dist/: { layout: strict, children: { "a.ts": {}, "gen/": {} } }
"#;
    assert_eq!(
        said(
            tree,
            &["dist/a.ts", "dist/c.md", "dist/c.ts", "dist/gen/c.md"]
        ),
        [
            "dist/gen/layout|dist/gen/c.md|c.md",
            "dist/layout|dist/c.md|c.md",
            "dist/layout|dist/c.ts|c.ts",
        ]
    );
}

#[test]
fn a_strict_folder_in_one_no_walk_enters_is_refused_unless_that_one_is_strict() {
    let inner = r#""in/": { layout: strict, children: { "k.ts": {} } }"#;
    for tree in [
        r#"  "src/dist/in/": { layout: strict, children: { "k.ts": {} } }"#.to_owned(),
        r#"  "src/{m}/build/in/": { layout: strict, children: { "k.ts": {} } }"#.to_owned(),
        r#"  "src/dist/in | src/x": { layout: strict, children: { "k.ts": {} } }"#.to_owned(),
        format!(
            "  src/: {{ children: {{ dist/: {{ layout: closed, children: {{ {inner} }} }} }} }}"
        ),
        format!(
            "  src/: {{ layout: strict, children: {{ dist/: {{ layout: closed, children: {{ {inner} }} }} }} }}"
        ),
        format!(
            "  dist/: {{ layout: open, children: {{ x/: {{ layout: open, children: {{ {inner} }} }} }} }}"
        ),
    ] {
        let said = refusal(&format!("{tree}\n"));
        assert!(
            said.contains("in a folder whose name no walk enters"),
            "{said}"
        );
    }
    // The strict one above is a finding where it is no root, so nothing is silent.
    let tree = format!("  src/dist/: {{ layout: strict, children: {{ {inner} }} }}\n");
    assert_eq!(
        said(&tree, &["src/dist/"]),
        ["src-dist/layout|src/dist|dist"]
    );
    assert_eq!(
        said(&tree, &["src/dist/in/z.md"]),
        ["src-dist/in/layout|src/dist/in/z.md|z.md"]
    );
}

#[test]
fn a_layout_that_could_never_judge_is_refused_as_the_policy_loads() {
    let file = refusal("  src/: { children: { \"x.ts\": { layout: strict } } }\n");
    assert!(
        file.contains("\"src/x.ts\" is a file and states `layout: strict`"),
        "{file}"
    );
    let partial = "layout: strict, children: { \"a/\": { partial: true } }";
    let partial = refusal(&format!("  src/: {{ {partial} }}\n"));
    assert!(
        partial.contains("\"src/a\" says `partial: true`"),
        "{partial}"
    );
    let own = refusal("  src/: { layout: strict, partial: true }\n");
    assert!(own.contains("\"src\" says `partial: true`"), "{own}");
    let build = refusal("  src/: { layout: strict, children: { \"build/\": {} } }\n");
    assert!(
        build.contains("whose walk enters no folder of this name")
            && build.contains("Say `layout: closed`"),
        "{build}"
    );
    let any = refusal("  src/: { layout: strict, children: { \"*\": {} } }\n");
    assert!(any.contains("admits every file name"), "{any}");
    // What 0.4.0 took without a word still loads.
    with_policy(
        "  src/: { children: { \"x.ts\": { layout: open } } }\n",
        |_| (),
    )
    .unwrap();
    with_policy("  src/: { layout: closed }\n", |_| ()).unwrap();
}

#[test]
fn a_walk_is_asked_only_for_what_is_strict() {
    let under = |tree: &str| with_policy(tree, |policy| policy.structure.strict_folders()).unwrap();
    assert_eq!(
        under("  src/: { layout: closed, children: { \"a/\": {} } }\n"),
        NOTHING
    );
    assert_eq!(under(NESTED), ["src", "src/a"]);
    assert_eq!(under(TAKEN_OUT), ["src/modules"]);
    let either = "  \"src/a | src/b\": { layout: strict, children: { \"c/\": {} } }\n";
    assert_eq!(under(either), [""]);
}
