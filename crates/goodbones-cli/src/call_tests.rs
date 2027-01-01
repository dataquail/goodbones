//! An entry over calls that can never report is refused, and one that can is not (#409).

use goodbones_core::kernel::ordering::Collation;
use serde_json::{Value, json};

use crate::browse_tests::run_in;
use crate::tests::write;

const PACKAGE: &str = "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";

/// Each way to call something, and names that only a language knows for one.
const RUST: &str = "pub struct W(u8);\nimpl W { fn n(x: u8) -> Self { Self(x) } }\n\
    impl<F: Fn()> T for F { fn go(&self) { self() } }\n\
    fn f() { go(); x.r#type(); a::r#try(); Foo::<u8>::new(); <u8 as T>::parse(); नमस्ते(); é(); _x9(); \
    panic!(); a::b!(); r#match!(); m!(crate(x), super(y)); x.map(A::passed); m!(super::super, a::Self); }\n";

const TYPESCRIPT: &str = "class A extends B { #p() {} m() { super(1); super.sm(); this.tm(); this.#p(); \
    a[\"b-c\"](); tag`x`; new X(); a?.opt(); a.catch(); a.super(); a.import(); $(); _(); $x9(); import(\"z\"); \
    नमस्ते(); ℘(); nn!(); } }\n@dec() class Q {}\n";

/// A repository with files of both languages: a folder of each, and one that holds a folder of each.
fn said(manifest: &str, argv: &[&str]) -> (u8, String, String) {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "architecture.yaml", manifest);
    write(dir.path(), "Cargo.toml", PACKAGE);
    write(dir.path(), "tsconfig.json", "{}");
    write(dir.path(), "src/s/a.rs", RUST);
    write(dir.path(), "web/s/a.ts", TYPESCRIPT);
    write(dir.path(), "both/rust/a.rs", RUST);
    write(dir.path(), "both/web/a.ts", TYPESCRIPT);
    let out = run_in(dir.path(), argv, &Collation::root(), None);
    (out.code, out.stdout, out.stderr)
}

/// The scopes are those of the folder: one language, or both below `both/`.
fn manifest(folder: &str, members: &Value, rest: &str) -> String {
    let rust = "{ files: \"^src/|\\\\.rs$\", language: rust }";
    let web = "{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }";
    let scopes = match folder {
        "src" => rust.to_owned(),
        "web" => web.to_owned(),
        _ => format!("{rust}, {web}"),
    };
    format!(
        "resolve: {{ scopes: [{scopes}], unresolved: off }}\n\
         tree: {{ {folder}/: {{ layout: open, members: {members} }} }}\n{rest}"
    )
}

/// What `check` says of entries in a folder: the names that each reports, or why the manifest is refused.
fn checked(folder: &str, entries: &[Value]) -> Result<Vec<(String, String)>, String> {
    let (_, out, error) = said(
        &manifest(folder, &json!(entries), ""),
        &["check", folder, "--json"],
    );
    let Ok(read) = serde_json::from_str::<Value>(&out) else {
        return Err(error);
    };
    let text = |one: &Value, key: &str| one[key].as_str().unwrap().to_owned();
    let violations = read["violations"].as_array().unwrap().iter();
    Ok(violations
        .map(|one| (text(one, "ruleName"), text(one, "subject")))
        .collect())
}

fn entry(more: &str) -> Value {
    let mut all: Value = serde_json::from_str(more).unwrap();
    all["message"] = json!("m");
    all["subject"] = json!("calls");
    all
}

#[test]
fn one_that_can_never_report_is_refused() {
    for (folder, more, why) in [
        ("src", r#"{"match": "a-*"}"#, "no call has such a name"),
        ("src", r#"{"match": "un wrap*"}"#, "no call has such a name"),
        ("src", r#"{"match": "a/*"}"#, "no call has such a name"),
        ("src", r#"{"match": "9*"}"#, "no call has such a name"),
        ("src", r#"{"match": "[0-9]*"}"#, "no call has such a name"),
        ("src", r#"{"match": "a!b*"}"#, "no call has such a name"),
        ("src", r#"{"match": "x²"}"#, "no call has such a name"),
        ("src", r#"{"match": "_"}"#, "no call has such a name"),
        ("src", r#"{"match": "$*"}"#, "no call has such a name"),
        ("src", r#"{"match": ["a-*", "b.c"]}"#, "\"a-*\", \"b.c\""),
        ("src", r#"{"match": "Option::unw*"}"#, "Write `unw*`"),
        ("src", r#"{"match": "r#try"}"#, "Write `try`"),
        ("src", r#"{"match": "**/go()"}"#, "Write `go`"),
        (
            "src",
            r#"{"kinds": ["function"], "match": "a-b"}"#,
            "no call has such a name",
        ),
        (
            "src",
            r#"{"kinds": ["macro"], "match": "a-*"}"#,
            "no call has such a name",
        ),
        (
            "src",
            r#"{"kinds": ["method"], "match": "go!*"}"#,
            "could never report",
        ),
        ("src", r#"{"in": "Option"}"#, "states `in`"),
        ("src", r#"{"kinds": ["method"], "in": "X"}"#, "states `in`"),
        ("src", r#"{"declares": ["class"]}"#, "states `declares`"),
        ("web", r##"{"match": "#p*"}"##, "Write `p*`"),
        ("web", r#"{"match": "go!*"}"#, "no call has such a name"),
        ("web", r#"{"in": "A"}"#, "states `in`"),
        ("both", r#"{"match": "a-*"}"#, "no call has such a name"),
        ("both/rust", r#"{"match": "a-*"}"#, "rust and typescript"),
        // TypeScript has no kinds, so its `$` is none of theirs.
        (
            "both/rust",
            r#"{"kinds": ["function"], "match": "$*"}"#,
            "no call has such a name",
        ),
        // A pattern without a `*` at its end goes by the files that are there, as on 0.5.0.
        ("both/rust", r#"{"match": "$x"}"#, "rust: no call"),
        ("both/rust", r#"{"match": "$?"}"#, "rust: no call"),
        ("both/web", r#"{"match": "panic!"}"#, "typescript: no call"),
        ("both/web", r#"{"match": "*!"}"#, "typescript: no call"),
    ] {
        let refusal = checked(folder, &[entry(more)]).expect_err(more);
        assert!(refusal.contains(why), "{folder} {more}\n{refusal}");
    }
}

#[test]
fn one_that_can_report_loads_and_does() {
    for (folder, more, expected) in [
        ("src", r#"{"match": ["a-*", "g?"]}"#, &["go"][..]),
        ("src", r#"{"match": ["a-b", "go"]}"#, &["go"]),
        ("src", r#"{"match": "go/**"}"#, &["go"]),
        ("src", r#"{"match": "self"}"#, &["self"]),
        ("src", r#"{"match": "crate"}"#, &["crate"]),
        ("src", r#"{"match": "super"}"#, &["super"]),
        ("src", r#"{"match": "Self"}"#, &["Self"]),
        (
            "src",
            r#"{"kinds": ["function", "value"], "match": "Self"}"#,
            &["Self", "Self"],
        ),
        (
            "src",
            r#"{"kinds": ["value"], "match": "super"}"#,
            &["super"],
        ),
        ("src", r#"{"match": "नमस्ते"}"#, &["नमस्ते"]),
        ("src", r#"{"match": "[^ -~]"}"#, &["é"]),
        ("src", r#"{"match": "[\\u00e0-\\u00ff]"}"#, &["é"]),
        ("src", r#"{"match": "[-_]x9*"}"#, &["_x9"]),
        ("src", r#"{"match": "panic!*"}"#, &["panic!"]),
        ("src", r#"{"match": "pani*!"}"#, &["panic!"]),
        ("src", r#"{"match": "pani*"}"#, &["panic!"]),
        (
            "src",
            r#"{"kinds": ["macro"], "match": "pani??"}"#,
            &["panic!"],
        ),
        ("src", r#"{"in": [], "match": "go"}"#, &["go"]),
        ("web", r#"{"match": "$*"}"#, &["$", "$x9"]),
        ("web", r#"{"match": "_"}"#, &["_"]),
        ("web", r#"{"match": "super"}"#, &["super"]),
        ("web", r#"{"match": "import"}"#, &["import"]),
        ("web", r#"{"match": ["℘", "नमस्ते"]}"#, &["नमस्ते", "℘"]),
        ("both", r#"{"match": "$*"}"#, &["$", "$x9"]),
        ("both", r#"{"match": "panic!"}"#, &["panic!"]),
        // A probe of its own proves it.
        (
            "src",
            r#"{"match": "go", "probe": {"source": "fn f() { go(); }", "name": "go"}}"#,
            &["go"],
        ),
    ] {
        let found = checked(folder, &[entry(more)]).expect(more);
        let mut names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, expected, "{folder} {more}");
    }
    // One that is about all but what it lists is not asked about its lists.
    for more in [r#"{"matchNot": "a-*"}"#, r#"{"allow": "a-*"}"#] {
        assert!(!checked("src", &[entry(more)]).unwrap().is_empty());
    }
    // What is not looked for (ADR 7).
    let left_out = entry(r#"{"match": ["a-*", "go"], "allow": "go"}"#);
    assert_eq!(checked("src", &[left_out]), Ok(Vec::new()));
}

/// Patterns made of the names that the packs record: whichever is refused reports nothing when the
/// others stand beside it, and no name that is recorded is refused.
#[test]
fn nothing_that_reports_is_refused() {
    for folder in ["src", "web", "both"] {
        let all = checked(folder, &[entry("{}")]).unwrap();
        let mut globs: Vec<String> = Vec::new();
        for (_, name) in &all {
            let chars: Vec<char> = name.chars().collect();
            globs.push(name.clone());
            for at in 0..=chars.len() {
                let (before, after) = chars.split_at(at);
                let (before, after): (String, String) =
                    (before.iter().collect(), after.iter().collect());
                for put in ["*", "**", "-", "-*", "[-!]*", "!", "!*"] {
                    globs.push(format!("{before}{put}{after}"));
                }
                let mut rest = after.chars();
                if let Some(one) = rest.next() {
                    let rest = rest.as_str();
                    globs.push(format!("{before}?{rest}"));
                    globs.push(format!("{before}[-{one}]{rest}"));
                    globs.push(format!("{before}[^a-z]{rest}"));
                }
            }
        }
        globs.sort();
        globs.dedup();
        // Beside `zz*`, which is about none of the names, each loads and is asked what it reports.
        let paired: Vec<Value> = globs
            .iter()
            .map(|glob| json!({ "message": "m", "subject": "calls", "match": [glob, "zz*"] }))
            .collect();
        let reporting = checked(folder, &paired).unwrap();
        let alone: Vec<Value> = globs
            .iter()
            .map(|glob| json!({ "message": "m", "subject": "calls", "match": glob }))
            .collect();
        let refusal = checked(folder, &alone).expect_err("some of them are refused");
        let mut refused = 0;
        for (at, glob) in globs.iter().enumerate() {
            let name = format!("{folder}/members-{at}");
            let is_refused = refusal.contains(&format!("{name} ("));
            refused += usize::from(is_refused);
            let reports = reporting.iter().any(|(rule, _)| *rule == name);
            assert!(!(is_refused && reports), "{folder} {glob}");
        }
        assert!(refused > 20 && refused < globs.len(), "{refused}");
    }
}

/// It is refused for its `kinds` alone: `go` and `a_*` are names of calls there.
#[test]
fn kinds_that_no_language_has_are_all_that_is_wrong() {
    for more in [
        r#"{"kinds": ["function"], "match": "go"}"#,
        r#"{"kinds": ["value"], "match": "a_*"}"#,
    ] {
        let refusal = checked("web", &[entry(more)]).expect_err(more);
        assert!(refusal.contains("(kinds \""), "{refusal}");
        assert!(!refusal.contains("no call has such a name"), "{refusal}");
    }
}

/// What one language of the manifest can report is not refused for the files of another, whatever the
/// roots of a run are and whatever a sector is written in. Each of these loaded on 0.5.0.
#[test]
fn what_another_language_can_report_loads() {
    for (folder, glob) in [("both/rust", "$*"), ("both/web", "panic!*")] {
        let found = checked(folder, &[entry(&json!({ "match": glob }).to_string())]);
        assert_eq!(found, Ok(Vec::new()), "{glob}");
    }
    let members = json!([
        entry(r#"{"match": "$*"}"#),
        entry(r#"{"match": ["go", "panic!"]}"#)
    ]);
    let policy = manifest("both", &members, "");
    for (root, expected) in [("both", 4), ("both/rust", 2), ("both/rust/a.rs", 2)] {
        let (_, out, error) = said(&policy, &["check", root, "--json"]);
        let read: Value = serde_json::from_str(&out).expect(&error);
        assert_eq!(read["violations"].as_array().unwrap().len(), expected);
    }
    for (glob, sector, name) in [
        ("$*", "both/web", "$x9"),
        ("panic!*", "both/rust", "panic!"),
    ] {
        let rest = format!(
            "campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"both/**\"]\n\
             \x20   perimeter: {{ glob: \"both/*/\" }}\n    objectives: {{}}\n\
             \x20   endState: {{ \"~/\": {{ layout: open, members: [{}] }} }}\n",
            entry(&json!({ "match": glob }).to_string())
        );
        let policy = manifest("both", &json!([]), &rest);
        let argv = ["campaigns", "status", "--sector", sector, "both"];
        let (code, out, error) = said(&policy, &argv);
        assert_eq!(code, 0, "{error}");
        assert!(out.contains(name), "{out}");
        let (_, _, error) = said(&policy, &["check", "both"]);
        assert!(!error.contains("ConfigInvalid"), "{error}");
    }
}

/// It would pass, and the campaign read as complete.
#[test]
fn an_end_state_is_held_to_it() {
    let end_state = |more: &str| {
        let rest = format!(
            "campaigns:\n  c:\n    why: w\n    how: h\n    scope: [\"src/**\"]\n\
             \x20   perimeter: {{ glob: \"src/*/\" }}\n    objectives: {{}}\n\
             \x20   endState: {{ \"~/\": {{ layout: open, members: [{}] }} }}\n",
            entry(more)
        );
        let of_tree = json!([entry(r#"{"match": "zz*"}"#)]);
        said(
            &manifest("src", &of_tree, &rest),
            &["campaigns", "status", "src"],
        )
    };
    let (code, _, error) = end_state(r#"{"match": "a-*"}"#);
    assert_eq!(code, 1);
    assert!(error.contains("no call has such a name"), "{error}");
    let (code, _, error) = end_state(r#"{"in": "X"}"#);
    assert_eq!(code, 1);
    assert!(error.contains("states `in`"), "{error}");
    let (code, out, error) = end_state(r#"{"match": ["a-*", "go"]}"#);
    assert_eq!(code, 0, "{error}");
    assert!(out.contains("1 left"), "{out}");
}
