//! A rule over the strings of a file, from every command that reads facts: each has to ask for the
//! strings where a rule does, and only there.

use std::path::Path;

use goodbones_core::kernel::ordering::Collation;
use serde_json::Value;

use crate::browse_tests::run_in;
use crate::tests::write;

const MEMBERS: &str = r#"[{ id: own, message: "Not {name}.", subject: literals, allow: "@{m}", extract: { find: { regex: "@(?<who>[a-z\\n]+)", as: "@{who}" } }, probe: { source: "const A: &str = \"@zz\";", name: "@zz" } }]"#;

fn repository(tree: &str, more: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let manifest = format!(
        "resolve: {{ scopes: [{{ files: \"\", language: rust }}], unresolved: off }}\nbaseline: held.json\ntree: {tree}\n{more}"
    );
    write(dir.path(), "architecture.yaml", &manifest);
    write(dir.path(), "Cargo.toml", "[package]\nname = \"a\"\n");
    write(dir.path(), "src/lib.rs", "mod ab;\n");
    let source = "const A: &str = \"@ab @cd\";\nconst B: &str = \"@cd @cd @e\\nf\";\n";
    write(dir.path(), "src/ab/mod.rs", source);
    dir
}

fn in_the_tree() -> tempfile::TempDir {
    let node = format!("{{ layout: open, members: {MEMBERS} }}");
    repository(
        &format!("{{ src/: {{ layout: open, children: {{ \"{{m}}/\": {node} }} }} }}"),
        "",
    )
}

fn answer(root: &Path, argv: &[&str]) -> (i32, Value) {
    let said = run_in(root, argv, &Collation::root(), None);
    let read = serde_json::from_str(&said.stdout);
    let printed = || panic!("{}{}", said.stdout, said.stderr);
    (i32::from(said.code), read.unwrap_or_else(|_| printed()))
}

fn subjects(report: &Value) -> Vec<String> {
    let found = report["violations"].as_array().unwrap().iter();
    let mut found: Vec<String> = found
        .map(|one| one["subject"].as_str().unwrap().to_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn a_name_is_one_finding_a_file_on_one_line() {
    let dir = in_the_tree();
    let (code, report) = answer(dir.path(), &["check", "src", "--json"]);
    assert_eq!(code, 1);
    assert_eq!(subjects(&report), ["@cd", "@e\\nf"]);
}

#[test]
fn a_baseline_that_holds_a_name_holds_it_in_another_string_too() {
    let dir = in_the_tree();
    let held = run_in(dir.path(), &["baseline", "src"], &Collation::root(), None);
    assert_eq!(held.code, 0, "{}", held.stderr);
    let source = std::fs::read_to_string(dir.path().join("src/ab/mod.rs")).unwrap();
    for (more, code) in [("@cd @cd", 0), ("@gh", 1)] {
        let more = format!("{source}const C: &str = \"{more}\";\n");
        write(dir.path(), "src/ab/mod.rs", &more);
        assert_eq!(answer(dir.path(), &["check", "src", "--json"]).0, code);
    }
}

#[test]
fn a_plant_is_judged_by_its_strings_also_one_that_repeats_a_name() {
    let dir = in_the_tree();
    let plants = r#"
plants:
  - name: another module
    plant: [{ append: src/ab/mod.rs, text: "const C: &str = \"@gh\";\n" }]
    refused: [own]
  - name: a name that the file has already
    plant: [{ append: src/ab/mod.rs, text: "const C: &str = \"@cd @\";\n" }]
    refused: [own]
  - name: its own
    plant: [{ append: src/ab/mod.rs, text: "const C: &str = \"@ab\";\n" }]
    allowed: [own]
"#;
    write(dir.path(), "architecture.test.yaml", plants);
    let (code, report) = answer(dir.path(), &["test", "--json"]);
    assert_eq!(code, 0, "{report:#}");
}

/// The tree has no rule over strings here, so only the campaign asks for them.
#[test]
fn an_end_state_alone_asks_for_the_strings() {
    let members = MEMBERS.replace("@{m}", "@ab");
    let campaign = format!(
        r#"campaigns:
  quiet:
    why: w
    how: h
    scope: ["src/**"]
    perimeter: {{ glob: "src/*/" }}
    objectives: {{}}
    endState: {{ "~/": {{ layout: open, members: {members} }} }}
"#
    );
    let dir = repository("{ src/: { layout: open } }", &campaign);
    let said = run_in(dir.path(), &["check", "src"], &Collation::root(), None);
    assert_eq!(said.code, 1);
    let said = said.stdout + &said.stderr;
    assert!(said.contains("end-state-members"), "{said}");
    write(dir.path(), "src/ab/mod.rs", "const A: &str = \"@ab\";\n");
    let said = run_in(dir.path(), &["check", "src"], &Collation::root(), None);
    assert_eq!(said.code, 0, "{}{}", said.stdout, said.stderr);
}

/// Of the two sides of a `listedIn`, either may be strings, and the rule may have no other word of them.
#[test]
fn strings_are_held_to_a_list_and_are_one() {
    let strings = MEMBERS.replace(
        "allow: \"@{m}\"",
        "listedIn: { file: src/list.rs, subject: literals }",
    );
    let modules = "[{ id: own, message: m, subject: modules, listedIn: { file: src/list.rs, subject: literals } }]";
    for (members, source, found) in [
        (strings.as_str(), "const A: &str = \"@ab @cd\";\n", "@cd"),
        (modules, "mod gh;\nmod ij;\n", "ij"),
    ] {
        let node = format!("{{ layout: open, members: {members} }}");
        let dir = repository(
            &format!("{{ src/: {{ layout: open, children: {{ ab/: {node} }} }} }}"),
            "",
        );
        write(dir.path(), "src/ab/mod.rs", source);
        let list = "const A: [&str; 2] = [\"@ab\", \"gh\"];\n";
        write(dir.path(), "src/list.rs", list);
        let (code, report) = answer(dir.path(), &["check", "src", "--json"]);
        assert_eq!((code, subjects(&report)), (1, vec![found.to_owned()]));
    }
}

/// A name is judged as it is and escaped where it is written, so that a list has it, and so that a line
/// end and a `\\` before an `n` are two names.
#[test]
fn a_name_with_a_line_end_is_judged_as_it_is() {
    let find = r#"{ regex: "@(?<all>.+)", flags: s, as: "@{all}" }"#;
    let rule = |says: &str| {
        format!(
            r#"{{ src/: {{ layout: open, children: {{ ab/: {{ layout: open, members: [{{ message: "Not {{name}}.", subject: literals, {says}, extract: {{ find: {find} }}, probe: {{ source: "const A: &str = \"@a-b\";", name: "@a-b" }} }}] }} }} }} }}"#
        )
    };
    let source = r#"const A: [&str; 3] = ["@a\nb", "@a\\nb", "@a-b"];"#;
    for (says, found) in [
        ("matchNot: \"@no\"", &["@a-b", "@a\\\\nb", "@a\\nb"][..]),
        ("match: \"@a?b\"", &["@a-b", "@a\\nb"]),
        (
            "listedIn: { file: src/list.rs, subject: literals }",
            &["@a-b", "@a\\\\nb"],
        ),
    ] {
        let dir = repository(&rule(says), "");
        write(dir.path(), "src/ab/mod.rs", source);
        write(dir.path(), "src/list.rs", r#"const A: &str = "@a\nb";"#);
        let (_, report) = answer(dir.path(), &["check", "src", "--json"]);
        assert_eq!(subjects(&report), found, "{says}");
    }
}

#[test]
fn facts_cuts_a_string_short_and_its_json_does_not() {
    let dir = repository("{ src/: { layout: open } }", "");
    let long = format!("{}SECRET", "é\\n".repeat(40));
    let source = format!("#[a(\"b\")]\nconst A: &str = \"{long}\";\n");
    write(dir.path(), "src/ab/mod.rs", &source);
    let argv = ["facts", "src/ab/mod.rs"];
    let said = run_in(dir.path(), &argv, &Collation::root(), None).stdout;
    assert!(
        said.contains("\n  literals:\n    \"b\"  (list in a)\n"),
        "{said}"
    );
    assert!(said.contains("…\" and 26 more  (code)"), "{said}");
    assert!(!said.contains("SECRET"), "{said}");
    let (_, read) = answer(dir.path(), &["facts", "src/ab/mod.rs", "--json"]);
    let mut sites = read["sites"].as_array().unwrap().iter();
    let is_whole = |one: &Value| one["name"].as_str().unwrap().ends_with("SECRET");
    assert!(sites.any(is_whole), "{read:#}");
}
