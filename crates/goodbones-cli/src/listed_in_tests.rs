//! A rule that another file lists the names of one (`listedIn`), as `check`, `baseline`, `explain` and a
//! campaign answer it.

use std::path::Path;

use goodbones_core::kernel::ordering::Collation;

use crate::browse_tests::{git_in, run_in};
use crate::tests::write;

const PACKAGE: &str = "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
const IMPL: &str = "impl Message for A {}\n";
const LISTED: &str = "x::my_group! { A }\n";

/// The entry that most of these are about, with what else it states.
fn entry(more: &str) -> String {
    format!(
        r#"{{ id: listed, message: "`{{name}}` is lost.", subject: implementations, in: Message, files: "{{side}}/**", {more} }}"#
    )
}

fn listing(file: &str) -> String {
    entry(&format!(
        r#"listedIn: {{ file: "{file}", subject: macroNames, in: "*_group" }}"#
    ))
}

fn policy(members: &str) -> String {
    format!(
        "baseline: baseline.json\n\
         resolve: {{ scopes: [{{ files: \"\", language: rust }}], unresolved: off }}\n\
         tree: {{ src/: {{ layout: open, members: [{members}] }} }}\n"
    )
}

fn repository(manifest: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "architecture.yaml", manifest);
    write(dir.path(), "Cargo.toml", PACKAGE);
    write(dir.path(), "src/lib.rs", "");
    for (file, text) in files {
        write(dir.path(), file, text);
    }
    dir
}

fn said(root: &Path, argv: &[&str]) -> (u8, String) {
    let said = run_in(root, argv, &Collation::root(), None);
    (said.code, said.stdout + &said.stderr)
}

/// What `check` finds in a part of a repository: each finding's file, and its message with the name in it.
fn found(root: &Path, over: &str) -> Vec<(String, String)> {
    let out = run_in(root, &["check", over, "--json"], &Collation::root(), None);
    let json: serde_json::Value = serde_json::from_str(&out.stdout).expect(&out.stderr);
    let violations = json["violations"].as_array().unwrap().iter();
    violations
        .filter(|one| one["baselined"] != true)
        .map(|one| {
            let text = |key: &str| one[key].as_str().unwrap().to_owned();
            let message = text("message").replace("{name}", &text("subject"));
            (text("file"), message)
        })
        .collect()
}

fn refusal(manifest: &str) -> String {
    let dir = repository(manifest, &[("src/s/a.rs", IMPL)]);
    let (code, text) = said(dir.path(), &["check", "src"]);
    assert_eq!(code, 1, "{text}");
    text
}

#[test]
fn a_name_that_its_list_has_not_is_reported_and_the_message_says_why() {
    let manifest = policy(&listing("src/{side}/mod.rs"));
    for (list, why) in [
        (Some(LISTED), None),
        (Some(""), Some("(src/s/mod.rs does not list it)")),
        (
            Some("x::other! { A }\n"),
            Some("(src/s/mod.rs does not list it)"),
        ),
        (
            Some("#[cfg(test)]\nx::my_group! { A }\n"),
            Some("(src/s/mod.rs does not list it)"),
        ),
        (None, Some("(there is no src/s/mod.rs to list it)")),
    ] {
        let mut files = vec![("src/s/a.rs", IMPL)];
        files.extend(list.map(|text| ("src/s/mod.rs", text)));
        let dir = repository(&manifest, &files);
        let found = found(dir.path(), "src");
        let expected: Vec<(String, String)> = why
            .map(|why| ("src/s/a.rs".to_owned(), format!("`A` is lost. {why}")))
            .into_iter()
            .collect();
        assert_eq!(found, expected, "{list:?}");
    }
}

#[test]
fn a_list_that_does_not_parse_lists_nothing() {
    let manifest = policy(&listing("lists/{side}.rs"));
    let dir = repository(
        &manifest,
        &[("src/s/a.rs", IMPL), ("lists/s.rs", "x::my_group! { A ")],
    );
    // It is under no root, so nothing else says that it does not parse.
    let found = found(dir.path(), "src");
    assert_eq!(found.len(), 1);
    assert!(
        found[0]
            .1
            .ends_with("(lists/s.rs does not parse, so it lists nothing)"),
        "{found:?}"
    );
}

/// The list is read by its path, whatever the walk takes in.
#[test]
fn a_part_of_the_repository_is_judged_as_the_whole_and_so_is_a_list_that_git_ignores() {
    let manifest = policy(&listing("src/{side}/mod.rs"));
    let dir = repository(
        &manifest,
        &[
            ("src/s/deep/a.rs", IMPL),
            ("src/s/mod.rs", LISTED),
            ("src/t/deep/a.rs", IMPL),
            ("src/t/mod.rs", ""),
            (".gitignore", "mod.rs\n"),
        ],
    );
    git_in(dir.path(), &["init", "-q"]);
    let whole = found(dir.path(), "src");
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].0, "src/t/deep/a.rs");
    assert_eq!(found(dir.path(), "src/t/deep"), whole);
    assert_eq!(found(dir.path(), "src/s/deep"), []);
}

#[test]
fn a_name_in_two_files_is_two_findings_that_a_baseline_keeps_apart() {
    let manifest = policy(&listing("src/{side}/mod.rs"));
    let dir = repository(
        &manifest,
        &[
            ("src/s/a.rs", IMPL),
            ("src/s/b.rs", IMPL),
            ("src/s/mod.rs", ""),
        ],
    );
    let root = dir.path();
    let files = |found: Vec<(String, String)>| -> Vec<String> {
        found.into_iter().map(|(file, _)| file).collect()
    };
    assert_eq!(files(found(root, "src")), ["src/s/a.rs", "src/s/b.rs"]);
    let (code, text) = said(root, &["baseline", "src"]);
    assert_eq!(code, 0, "{text}");
    assert!(found(root, "src").is_empty());
    let baseline = std::fs::read_to_string(root.join("baseline.json")).unwrap();
    for entry in ["member|listed|src/s/a.rs|A", "member|listed|src/s/b.rs|A"] {
        assert!(baseline.contains(entry), "{baseline}");
    }
    // The entry holds whether the list is there or not: why it lacks the name is no part of it.
    std::fs::remove_file(root.join("src/s/mod.rs")).unwrap();
    assert!(found(root, "src").is_empty());
    write(root, "src/s/c.rs", IMPL);
    assert_eq!(files(found(root, "src")), ["src/s/c.rs"]);
}

/// A name in a test needs a list that a test build has.
#[test]
fn a_list_of_tests_lists_for_tests() {
    let manifest = policy(&entry(
        r#"tests: true, listedIn: { file: "src/{side}/mod.rs", subject: macroNames }"#,
    ));
    for (gate, lost) in [("", vec!["src/s/a.rs"]), ("#[cfg(test)]\n", vec![])] {
        let dir = repository(
            &manifest,
            &[
                ("src/s/a.rs", &format!("{gate}{IMPL}")),
                ("src/s/mod.rs", "#[cfg(test)]\nx::my_group! { A }\n"),
            ],
        );
        let found = found(dir.path(), "src");
        let files: Vec<&str> = found.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(files, lost, "{gate:?}");
    }
}

#[test]
fn a_capture_goes_through_a_filter_in_the_path_and_in_the_holder() {
    let manifest = policy(&entry(
        r#"listedIn: { file: "lists/{side|pascal}.rs", subject: macroNames, in: "{side}_group" }"#,
    ));
    for (list, count) in [("my_side_group! { A }\n", 0), ("other_group! { A }\n", 1)] {
        let dir = repository(
            &manifest,
            &[("src/my_side/a.rs", IMPL), ("lists/MySide.rs", list)],
        );
        assert_eq!(found(dir.path(), "src").len(), count, "{list}");
    }
}

/// Neither subject is needed for it: a function that is declared in one file and called in another.
#[test]
fn any_subject_may_be_listed_in_any_other() {
    let manifest = policy(
        r#"{ message: "`{name}` is never called.", subject: members, kinds: [function], listedIn: { file: src/calls.rs, subject: calls } }"#,
    );
    let dir = repository(
        &manifest,
        &[
            (
                "src/a.rs",
                "struct S;\nimpl S { fn used() {} fn unused() {} }\n",
            ),
            ("src/calls.rs", "fn f() { S::used(); }\n"),
        ],
    );
    let found = found(dir.path(), "src");
    assert_eq!(found.len(), 1);
    assert!(
        found[0].1.contains("`unused` is never called."),
        "{found:?}"
    );
}

#[test]
fn explain_and_facts_say_what_is_listed_and_where() {
    let manifest = policy(&listing("src/{side}/mod.rs"));
    let dir = repository(&manifest, &[("src/s/a.rs", IMPL), ("src/s/mod.rs", LISTED)]);
    let (_, explained) = said(dir.path(), &["explain", "src/s/a.rs", "src"]);
    assert!(
        explained.contains("(listed in src/s/mod.rs)"),
        "{explained}"
    );
    let (_, facts) = said(dir.path(), &["facts", "src/s/a.rs"]);
    assert!(
        facts.contains("  implementations:\n    A  (in Message)\n"),
        "{facts}"
    );
    let (_, facts) = said(dir.path(), &["facts", "src/s/mod.rs", "--json"]);
    assert!(facts.contains("\"macroNames\""), "{facts}");
}

#[test]
fn a_listing_that_could_never_hold_is_refused_with_what_to_write() {
    let listed = |rest: &str| policy(&entry(&format!("listedIn: {{ {rest} }}")));
    let names = "subject: macroNames";
    let of = |file: &str| listed(&format!("file: \"{file}\", {names}"));
    for (manifest, expected) in [
        (of("src/*/mod.rs"), "which is a pattern"),
        (of("src/{side}/"), "which is a folder"),
        (of("/src/mod.rs"), "with no `/` before it"),
        (of("../src/mod.rs"), "outside the repository"),
        (of("src/{other}/mod.rs"), "which names {other}"),
        (of("src/{side|nope}/mod.rs"), "nope"),
        (of("src/{side}/list.toml"), "no pack reads that file"),
        (
            listed(&format!("file: src/a.rs, {names}, in: \"x::my_group!\"")),
            "Write `my_group`.",
        ),
        (
            listed("file: src/a.rs, subject: modules, in: a"),
            "none of the `modules` of a file is held by anything",
        ),
        (
            policy(&entry(&format!(
                "allow: B, listedIn: {{ file: src/a.rs, {names} }}"
            ))),
            "states `allow` and `listedIn`",
        ),
        (
            policy("{ message: m, subject: implementations, in: \"cqrs::Message<T>\" }"),
            "Write `Message`.",
        ),
        (
            policy("{ message: m, subject: implementations, match: \"a::Todo\" }"),
            "Write `Todo`.",
        ),
        (
            policy("{ message: m, subject: implementations, declares: [class] }"),
            "states `declares`",
        ),
        (
            policy("{ message: m, subject: implementations, kinds: [function] }"),
            "kinds",
        ),
    ] {
        let text = refusal(&manifest);
        assert!(text.contains(expected), "{expected}\n{manifest}\n{text}");
    }
}

/// It would list itself.
#[test]
fn a_rule_whose_list_is_what_it_is_about_fails_its_probe() {
    let text = refusal(&policy(
        r"{ message: m, subject: implementations, files: a.rs, listedIn: { file: src/a.rs, subject: implementations } }",
    ));
    assert!(text.contains("probe"), "{text}");
}

#[test]
fn a_language_without_the_subject_refuses_the_list() {
    let manifest = "resolve: { scopes: [{ files: \"^src/\", language: rust }, { files: \"^web/\", language: typescript, options: { tsconfig: tsconfig.json } }], unresolved: off }\n\
         tree: { src/: { layout: open, members: [{ message: m, subject: implementations, listedIn: { file: web/a.ts, subject: macroNames } }] } }\n";
    let dir = repository(manifest, &[("tsconfig.json", "{}"), ("web/a.ts", "")]);
    let (code, text) = said(dir.path(), &["check", "src"]);
    assert_eq!(code, 1);
    assert!(
        text.contains("listedIn.subject \"macroNames\", typescript"),
        "{text}"
    );
}

fn campaign(list: &str) -> String {
    format!(
        "resolve: {{ scopes: [{{ files: \"\", language: rust }}], unresolved: off }}\n\
         tree: {{ src/: {{ layout: open }} }}\n\
         campaigns:\n  routed:\n    why: w\n    how: h\n    scope: [\"src/**\"]\n\
         \x20   perimeter: {{ glob: \"src/*/\" }}\n    objectives: {{}}\n\
         \x20   endState: {{ \"~/\": {{ layout: open, members: [{{ id: listed, message: m, subject: implementations, in: Message, listedIn: {{ file: \"{list}\", subject: macroNames, in: \"*_group\" }} }}] }} }}\n"
    )
}

/// Everything the ledgers of a repository say.
fn written(folder: &Path) -> String {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|one| one.unwrap().path())
        .collect();
    paths.sort();
    let texts = paths.iter().map(|one| {
        if one.is_dir() {
            written(one)
        } else {
            std::fs::read_to_string(one).unwrap()
        }
    });
    texts.collect()
}

#[test]
fn a_change_of_the_list_touches_the_sector_whose_names_it_lists() {
    for (list, written) in [("lists/s.rs", "lists/s.rs"), ("src/s/mod.rs", "~/mod.rs")] {
        let dir = repository(&campaign(written), &[("src/s/a.rs", IMPL), (list, LISTED)]);
        let root = dir.path();
        let (code, text) = said(root, &["objectives", "clear", "src"]);
        assert_eq!(code, 0, "{text}");
        git_in(root, &["init", "-q"]);
        git_in(root, &["add", "-A"]);
        git_in(root, &["commit", "-qm", "x"]);
        let status = ["campaigns", "status", "src", "--changed"];
        write(root, list, "x::my_group! { B }\n");
        let (code, text) = said(root, &status);
        assert!(
            code != 0 && text.contains("end-state-members 1"),
            "{list}: {text}"
        );
        std::fs::remove_file(root.join(list)).unwrap();
        let (code, text) = said(root, &status);
        assert!(
            code != 0 && text.contains("end-state-members 1"),
            "{list}: {text}"
        );
        write(root, list, "x::my_group! { A, B }\n");
        let (code, text) = said(root, &status);
        assert!(code == 0 && text.contains("src/s"), "{list}: {text}");
    }
}

/// What it does not say is not counted against a sector (ADR 6).
#[test]
fn a_list_that_does_not_parse_holds_the_campaign() {
    let dir = repository(
        &campaign("lists/s.rs"),
        &[("src/s/a.rs", IMPL), ("lists/s.rs", LISTED)],
    );
    let root = dir.path();
    assert_eq!(said(root, &["objectives", "clear", "src"]).0, 0);
    write(root, "lists/s.rs", "x::my_group! { A ");
    let (code, text) = said(root, &["check", "src"]);
    assert!(code != 0 && text.contains("lists/s.rs"), "{text}");
    let before = written(&root.join(".architecture-campaigns"));
    let (code, text) = said(root, &["objectives", "clear", "src"]);
    assert_ne!(code, 0, "{text}");
    assert_eq!(written(&root.join(".architecture-campaigns")), before);
}

#[test]
fn a_phase_is_hashed_by_the_whole_of_a_listing() {
    let hash = |manifest: &str| {
        let dir = repository(manifest, &[("src/s/a.rs", IMPL)]);
        assert_eq!(said(dir.path(), &["objectives", "clear", "src"]).0, 0);
        let ledgers = written(&dir.path().join(".architecture-campaigns"));
        let mut hashes = ledgers.lines().filter(|one| one.contains("\"hash\""));
        hashes.next().unwrap().to_owned()
    };
    let one = campaign("lists/s.rs");
    let first = hash(&one);
    assert_eq!(hash(&one), first);
    for (from, to) in [
        ("lists/s.rs", "lists/t.rs"),
        ("subject: macroNames", "subject: calls"),
        ("\"*_group\"", "\"my_group\""),
    ] {
        let other = one.replace(from, to);
        assert_ne!(other, one);
        let other = if to.ends_with("calls") {
            other.replace(", in: \"*_group\"", "")
        } else {
            other
        };
        assert_ne!(hash(&other), first, "{to}");
    }
}

/// A probe's captures are made up, and no scope need take in what they name.
#[test]
fn a_list_by_a_capture_is_not_judged_by_the_folder_a_probe_makes_up() {
    let over = |rest: &str| {
        format!(
            "resolve: {{ scopes: [{{ files: \"^crates/(todos|users)/\", language: rust }}], unresolved: off }}\n\
             tree: {{ \"crates/{{module}}/\": {{ layout: open, members: [{{ id: listed, message: m, subject: implementations, in: Message, listedIn: {{ {rest} }} }}] }} }}\n"
        )
    };
    let files = [
        ("crates/todos/src/a.rs", IMPL),
        ("crates/todos/src/mod.rs", ""),
        ("crates/todos/Cargo.toml", PACKAGE),
    ];
    let checked = |rest: &str| said(repository(&over(rest), &files).path(), &["check", "crates"]);
    let (_, text) = checked("file: \"crates/{module}/src/mod.rs\", subject: macroNames");
    assert!(
        text.contains("crates/todos/src/mod.rs does not list it"),
        "{text}"
    );
    for (rest, why) in [
        // No path that the capture makes is read.
        (
            "file: \"crates/{module}/list.toml\", subject: macroNames",
            "no pack reads that file",
        ),
        // Known of the file that is judged alone.
        (
            "file: \"lists/{module}.rs\", subject: macroNames",
            "listedIn.file \"lists/todos.rs\"",
        ),
        // One path, whatever is judged.
        (
            "file: lists/a.rs, subject: macroNames",
            "listedIn.file \"lists/a.rs\"",
        ),
    ] {
        let (code, text) = checked(rest);
        assert!(code == 1 && text.contains(why), "{rest}: {text}");
    }
}

/// What has no name is told from nothing else, so a `_` in the list is not it.
#[test]
fn a_type_without_a_name_is_in_no_list() {
    let macros = listing("src/{side}/mod.rs");
    let types = entry("listedIn: { file: \"src/{side}/mod.rs\", subject: implementations }");
    for (members, list) in [
        (&macros, "my_group! { a: Vec<_>, _ }\n"),
        (&types, "impl Other for (u8,) {}\n"),
    ] {
        for name in ["(A,)", "dyn B"] {
            let text = format!("impl Message for {name} {{}}\n");
            let dir = repository(
                &policy(members),
                &[("src/s/a.rs", &text), ("src/s/mod.rs", list)],
            );
            let found = found(dir.path(), "src/s/a.rs");
            assert_eq!(found.len(), 1, "{name} {list}");
            assert!(
                found[0].1.contains("cannot list a type without a name"),
                "{found:?}"
            );
        }
    }
}

/// The folder of a sector is a path: what is a glob elsewhere is a character of it.
#[test]
fn a_list_in_a_sector_is_found_whatever_its_folder_is_called() {
    let manifest = campaign("~/mod.rs");
    for folder in ["[slug]", "(grp)", "a+b", "$id", "a|b"] {
        let at = |file: &str| format!("src/{folder}/{file}");
        let dir = repository(&manifest, &[(&at("a.rs"), IMPL), (&at("mod.rs"), LISTED)]);
        let root = dir.path();
        assert_eq!(said(root, &["objectives", "clear", "src"]).0, 0, "{folder}");
        let ledgers = written(&root.join(".architecture-campaigns"));
        assert!(!ledgers.contains("a.rs#A"), "{folder}: {ledgers}");
    }
    for (folder, why) in [
        ("a*b", "which is a pattern"),
        ("a?b", "which is a pattern"),
        ("{a}", "has a brace"),
    ] {
        let dir = repository(&manifest, &[(&format!("src/{folder}/a.rs"), IMPL)]);
        let (code, text) = said(dir.path(), &["objectives", "clear", "src"]);
        assert!(code == 1 && text.contains(why), "{folder}: {text}");
    }
}

#[test]
fn a_list_that_is_renamed_touches_the_sector() {
    let dir = repository(
        &campaign("lists/s.rs"),
        &[("src/s/a.rs", IMPL), ("lists/s.rs", LISTED)],
    );
    let root = dir.path();
    assert_eq!(said(root, &["objectives", "clear", "src"]).0, 0);
    git_in(root, &["init", "-q", "-b", "main"]);
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-qm", "x"]);
    git_in(root, &["checkout", "-q", "-b", "other"]);
    git_in(root, &["mv", "lists/s.rs", "lists/t.rs"]);
    let moved = |argv: &[&str]| {
        let (code, text) = said(root, argv);
        assert!(
            code != 0 && text.contains("end-state-members 1"),
            "{argv:?}: {text}"
        );
    };
    moved(&["campaigns", "status", "src", "--changed"]);
    git_in(root, &["commit", "-qm", "y"]);
    moved(&["campaigns", "status", "src", "--changed", "--base", "main"]);
}

/// Both are outside the roots, and the verdict turns on them.
#[test]
fn a_planted_file_that_a_rule_reads_is_not_said_to_be_asked_about_by_none() {
    let manifest = "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
        tree: { src/: { layout: open, members: [{ id: listed, message: m, subject: implementations, in: Message, listedIn: { file: lists/s.rs, subject: macroNames } }],\
        requires: [{ id: owed, message: m, files: a.rs, paths: [docs/why.rs] }] } }\n";
    let dir = repository(manifest, &[]);
    let plant = |files: &[(&str, &str)]| {
        let plant: Vec<_> = files
            .iter()
            .map(|(file, text)| serde_json::json!({ "write": file, "text": text }))
            .collect();
        let entry = serde_json::json!({ "roots": ["src"], "plants": [{ "name": "n", "plant": plant, "allowed": ["listed", "owed"] }] });
        write(dir.path(), "architecture.test.yaml", &entry.to_string());
        said(dir.path(), &["test"])
    };
    let read = [
        ("src/a.rs", IMPL),
        ("lists/s.rs", LISTED),
        ("docs/why.rs", ""),
    ];
    let (code, text) = plant(&read);
    assert!(
        code == 0 && !text.contains("asked about by no rule"),
        "{text}"
    );
    let (_, text) = plant(&[&read[..], &[("docs/other.rs", "")]].concat());
    assert!(
        text.contains("docs/other.rs is asked about by no rule"),
        "{text}"
    );
    assert!(!text.contains("lists/s.rs is asked"), "{text}");
}

/// Any part of the ending may be a capture, and a probe makes that up too.
#[test]
fn an_ending_that_holds_a_capture_is_not_judged_by_a_probe() {
    let files = [("src/a.rs", IMPL), ("src/mod.rs", LISTED)];
    for (selected, list) in [
        ("a.{e}s", "src/mod.{e}s"),
        ("a.r{e}", "src/mod.r{e}"),
        ("a.{e}", "src/mod.{e}"),
    ] {
        let manifest = format!(
            "resolve: {{ scopes: [{{ files: \"\", language: rust }}], unresolved: off }}\n\
             tree: {{ src/: {{ layout: open, members: [{{ id: listed, message: m, files: \"{selected}\", subject: implementations, in: Message, listedIn: {{ file: \"{list}\", subject: macroNames }} }}] }} }}\n"
        );
        let (code, text) = said(repository(&manifest, &files).path(), &["check", "src"]);
        assert_eq!(code, 0, "{list}: {text}");
        let unlisted = [("src/a.rs", IMPL), ("src/mod.rs", "")];
        let (_, text) = said(repository(&manifest, &unlisted).path(), &["check", "src"]);
        assert!(
            text.contains("src/mod.rs does not list it"),
            "{list}: {text}"
        );
    }
}

/// The rule reads the list by the link, which no walk meets.
#[cfg(unix)]
#[test]
fn a_planted_list_behind_a_link_outside_the_roots_is_one_the_rule_reads() {
    let manifest = "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
        tree: { src/: { layout: open, members: [{ id: listed, message: m, subject: implementations, in: Message, listedIn: { file: lists/s.rs, subject: macroNames } }] } }\n";
    let dir = repository(
        manifest,
        &[("src/a.rs", IMPL), ("x/l.rs", LISTED), ("lists/o.rs", "")],
    );
    std::os::unix::fs::symlink("../x/l.rs", dir.path().join("lists/s.rs")).unwrap();
    for (text, verdict) in [
        (format!("{LISTED}\n"), "allowed"),
        (String::new(), "refused"),
    ] {
        let entry = serde_json::json!({ "roots": ["src"], "plants": [{ "name": "n", "plant": [{ "write": "x/l.rs", "text": text }], verdict: ["listed"] }] });
        write(dir.path(), "architecture.test.yaml", &entry.to_string());
        let (code, text) = said(dir.path(), &["test"]);
        assert!(
            code == 0 && !text.contains("asked about by no rule"),
            "{verdict}: {text}"
        );
    }
}
