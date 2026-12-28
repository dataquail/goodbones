//! What a file owes by `requires`: which files an entry is about, the captures it reads off them,
//! and the paths those fill.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::rc::Rc;

use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::coverage::vacant_entries_of;
use goodbones_core::modules::policy::domain::evaluate::structure::{
    Read, Texts, evaluate_structure,
};
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::ports::{FileSystem, Language};
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

/// Loads a tree over a repository that holds `there`, and hands it on, or the refusal.
fn with_policy<T>(
    tree: &str,
    there: &[&str],
    ask: impl FnOnce(&LoadedPolicy<'_>, &FileSystemFake) -> T,
) -> Result<T, String> {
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
    .map_err(|error| error.to_string())?;
    Ok(ask(&policy, &files))
}

fn text_in(files: &FileSystemFake, file: &str) -> Rc<str> {
    files.read_text(file).unwrap_or_default().into()
}

/// The rule and the missing path of each thing the file owes, where `there` exists.
fn owed_beside(tree: &str, there: &[&str], file: &str) -> Vec<String> {
    with_policy(tree, there, |policy, files| {
        evaluate_structure(
            &policy.structure,
            files,
            &Texts::new(&|one| text_in(files, one), &|_| Read::default()),
            file,
        )
        .into_iter()
        .map(|one| format!("{} {}", one.rule_name, one.subject.unwrap_or_default()))
        .collect()
    })
    .unwrap()
}

/// One entry on `src/`, as `files`, `paths` and what else it states.
fn entry(stated: &str) -> String {
    format!("  src/:\n    layout: open\n    requires: [{{ id: e, message: m, {stated} }}]\n")
}

fn refused(tree: &str) -> String {
    with_policy(tree, &[], |_, _| ()).unwrap_err()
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
fn a_table_alone_fills_a_path() {
    let entry = r#"
  "src/{m}/":
    layout: open
    requires: [{ id: e, message: m, files: "*.ts", paths: ["docs/{m|owner}.md"] }]
filters: { owner: { role: platform } }
"#;
    assert_eq!(owed(entry, "src/role/a.ts"), ["e docs/platform.md"]);
    assert_eq!(owed(entry, "src/todo/a.ts"), ["e docs/todo.md"]);
    let there = ["docs/platform.md", "docs/todo.md"];
    assert!(owed_beside(entry, &there, "src/role/a.ts").is_empty());
    let string = r#"
  "src/{m}/":
    layout: open
    children: { "a.ts": { requires: ["{m|owner}.md"] } }
filters: { owner: { role: platform } }
"#;
    let rule = "src-m/a.ts/requires";
    assert_eq!(
        owed(string, "src/role/a.ts"),
        [format!("{rule} src/role/platform.md")]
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

#[test]
fn except_reads_the_captures_of_the_first_glob_that_matches() {
    let tree = entry(
        r#"files: ["{x}_live_test.ts", "{x}_test.ts", "{x}_spec.ts"], except: "src/{x}_test.ts", paths: ["docs/{x}.md"]"#,
    );
    // The second glob would read `a_live`, and is not asked.
    let refusal = refused(&tree);
    assert!(refusal.contains("\"{x}_test.ts\""), "{refusal}");
    let tree = entry(
        r#"files: ["{x}_live_test.ts", "**/{x}_test.ts"], except: "src/{x}_test.ts", paths: ["docs/{x}.md"]"#,
    );
    assert_eq!(owed(&tree, "src/a_live_test.ts"), ["e docs/a.md"]);
    assert!(owed(&tree, "src/b_test.ts").is_empty());
    assert_eq!(owed(&tree, "src/in/b_test.ts"), ["e docs/b.md"]);
}

#[test]
fn except_after_other_globs_keeps_the_captures_of_the_node() {
    let tree = r#"
  "src/{m}/{n}/":
    layout: open
    requires:
      - id: e
        message: m
        files: ["{x}/{y}.a.ts", "{y}.b.ts", "{x}.c.ts"]
        except: "src/{n}/{m}/*.c.ts"
        paths: ["{m}-{n}.md"]
"#;
    assert_eq!(owed(tree, "src/p/q/z.c.ts"), ["e p-q.md"]);
    assert!(owed(tree, "src/p/p/z.c.ts").is_empty());
    assert_eq!(owed(tree, "src/p/p/z.b.ts"), ["e p-p.md"]);
}

#[test]
fn paths_that_are_folders_are_refused() {
    for path in ["{dir}", "src", "./src/", "{dir}/..", "docs/", "src/ports"] {
        let refusal = refused(&entry(&format!(
            r#"files: "ports/{{p}}.ts", paths: ["{path}"]"#
        )));
        assert!(refusal.contains("which is a folder"), "{path}: {refusal}");
    }
}

#[test]
fn files_are_below_the_node() {
    for glob in [
        "src/ports/{x}.ts",
        "./{x}.ts",
        "../{x}.ts",
        "/{x}.ts",
        "a/../{x}.ts",
    ] {
        let refusal = refused(&entry(&format!(r#"files: "{glob}", paths: ["{{x}}.md"]"#)));
        assert!(
            refusal.contains("`files` is below the node"),
            "{glob}: {refusal}"
        );
    }
}

#[test]
fn an_entry_about_no_file_is_vacant() {
    let tree = entry(r#"files: "ports/{p}_repositry.ts", paths: ["docs/{p}.md"]"#);
    let vacant = |files: &[&str]| {
        let files: Vec<String> = files.iter().map(|one| (*one).to_owned()).collect();
        with_policy(&tree, &[], |policy, _| {
            vacant_entries_of(&policy.structure, &files)
        })
        .unwrap()
    };
    let found = vacant(&["src/ports/a_repository.ts"]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].node, "src");
    // By its place, since another entry may share its `id`.
    assert_eq!(found[0].requires.as_deref(), Some("src/requires-0"));
    assert!(vacant(&["src/ports/a_repositry.ts"]).is_empty());
}

#[test]
fn an_entry_without_files_is_about_every_file_beneath() {
    for (stated, file, asked) in [
        (
            r#"except: "src/*.ts", paths: ["{dir}/{base}.md"]"#,
            "src/a/b.ts",
            "src/a/b.md",
        ),
        (
            r#"except: "**/*.ts", paths: ["{dir}/{base}.md"]"#,
            "src/b.tsx",
            "src/b.md",
        ),
        (r#"paths: ["{dir}/{base}.ts"]"#, "src/a/b.tsx", "src/a/b.ts"),
    ] {
        assert_eq!(
            owed(&entry(stated), file),
            [format!("e {asked}")],
            "{stated}"
        );
        let there = ["src/b.ts"];
        assert!(
            owed_beside(&entry(stated), &there, "src/b.ts").is_empty(),
            "{stated}"
        );
    }
}

#[test]
fn a_folder_named_as_its_node_has_a_node_of_its_own() {
    let refusal = refused(&entry(r#"files: "src/**/{x}.ts", paths: ["docs/{x}.md"]"#));
    assert!(refusal.contains("a node for that folder"), "{refusal}");
    let within = r#"
  src/:
    layout: open
    children:
      src/:
        layout: open
        requires: [{ id: e, message: m, files: "{x}.ts", paths: ["docs/{x}.md"] }]
"#;
    assert_eq!(owed(within, "src/src/a.ts"), ["e docs/a.md"]);
    assert!(owed(within, "src/a.ts").is_empty());
    // Not where it does not work.
    let refusal = refused(
        "  \"{m}/\":\n    layout: open\n    requires: [{ message: m, files: \"{m}/{x}.ts\", paths: [\"docs/{x}.md\"] }]\n",
    );
    assert!(refusal.contains("leave that part out"), "{refusal}");
    assert!(!refusal.contains("a node for that folder"), "{refusal}");
}

#[test]
fn an_except_is_refused_only_where_it_leaves_no_name() {
    let paths = r#"paths: ["docs/{x}.md"]"#;
    let tree = entry(&format!(
        r#"files: "{{x}}.ts", except: "src/[^_]*.ts", {paths}"#
    ));
    assert_eq!(owed(&tree, "src/_a.ts"), ["e docs/_a.md"]);
    assert!(owed(&tree, "src/a.ts").is_empty());
    let refusal = refused(&entry(&format!(
        r#"files: "{{x}}.ts", except: ["src/[^_]*.ts", "src/_*.ts"], {paths}"#
    )));
    assert!(refusal.contains("could not be shown"), "{refusal}");
}

#[test]
fn each_glob_of_files_has_a_file_left() {
    let refusal = refused(&entry(
        r#"files: ["{m}_a.ts", "{m}_b.ts"], except: "src/*_b.ts", paths: ["docs/{m}.md"]"#,
    ));
    assert!(refusal.contains("\"{m}_b.ts\""), "{refusal}");
    assert!(!refusal.contains("enforce nothing"), "{refusal}");
}

#[test]
fn a_string_with_nothing_to_exempt_is_refused() {
    for list in ["", "requires: [], "] {
        let refusal = refused(&format!(
            "  src/:\n    children:\n      \"*.ts\": {{ {list}requiresNot: [\"a.ts\"] }}\n"
        ));
        assert!(refusal.contains("`requiresNot`"), "{refusal}");
    }
}

#[test]
fn a_word_of_a_probe_is_a_name_like_another() {
    for (glob, except) in [
        ("{m}/index.ts", "src/alpha/**"),
        ("**/{m}.ts", "src/deep/**"),
    ] {
        let tree = entry(&format!(
            r#"files: "{glob}", except: "{except}", paths: ["docs/{{m}}.md"]"#
        ));
        assert_eq!(owed(&tree, "src/b/index.ts").len(), 1, "{glob}");
        let left = except.replace("**", "index.ts");
        assert!(owed(&tree, &left).is_empty(), "{glob}");
    }
}

#[test]
fn a_file_may_answer_for_itself_where_another_does_not() {
    let tree = entry(r#"files: ["{x}.ts", "{x}.tsx"], paths: ["{dir}/{x}.ts"]"#);
    assert_eq!(owed(&tree, "src/b.tsx"), ["e src/b.ts"]);
}

#[test]
fn a_class_in_the_key_has_a_probe() {
    let entry = "requires: [{ id: e, message: m, paths: [\"docs/{base}.md\"] }]";
    let tree = format!("  src/:\n    children:\n      \"[A-Z]*.ts\": {{ {entry} }}\n");
    assert_eq!(owed(&tree, "src/Ab.ts"), ["e docs/Ab.md"]);
    let tree = format!("  \"src/v[0-9]/\":\n    layout: open\n    {entry}\n");
    assert_eq!(owed(&tree, "src/v1/a.ts"), ["e docs/a.md"]);
    let tree = "  src/:\n    children:\n      \"{p}_repo[a-z]*.ts\": { requires: [\"{p}.md\"] }\n";
    assert_eq!(
        owed(tree, "src/a_repository.ts"),
        ["src/{p}_repo[a-z]*.ts/requires src/a.md"]
    );
}

#[test]
fn any_alternative_of_a_key_may_be_the_one_that_is_judged() {
    for key in ["a.sql | b.ts", "b.ts | a.sql"] {
        let tree = format!(
            "  src/:\n    children:\n      \"{key}\": {{ requires: [{{ id: e, message: m, paths: [\"docs/{{base}}.md\"] }}] }}\n"
        );
        assert_eq!(owed(&tree, "src/b.ts"), ["e docs/b.md"], "{key}");
    }
}

#[test]
fn brackets_are_as_written_in_paths() {
    let tree = entry(r#"files: "**/{x}.ts", paths: ["app/[{x}]/page.ts"]"#);
    assert_eq!(owed(&tree, "src/b.ts"), ["e app/[b]/page.ts"]);
    assert!(owed_beside(&tree, &["app/[b]/page.ts"], "src/b.ts").is_empty());
    let refusal = refused(&entry(r#"files: "{x}.ts", paths: ["app/[{nope}]/p.ts"]"#));
    assert!(refusal.contains("{nope}"), "{refusal}");
}
