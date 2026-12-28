//! What a rule asks of a file's text: how many lines it has (`lines`), and what a required file must
//! hold (`content` on an entry of `requires`).
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::cell::Cell;
use std::rc::Rc;

use goodbones_core::kernel::text_regex::TextRegex;
use goodbones_core::kernel::violation::Violation;
use goodbones_core::kernel::walked::Standing;
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::coverage::vacant_entries_of;
use goodbones_core::modules::policy::domain::evaluate::structure::{Read, Texts};
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::evaluate_tree_use_case;
use goodbones_core::modules::policy::use_cases::explain_file::{
    Whereabouts, explain_file_use_case,
};
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

/// None of these policies has a strict folder, which is all that asks.
const NOWHERE: Whereabouts = Whereabouts {
    standing: Standing::Outside,
    is_source: false,
};

fn with_policy<T>(
    tree: &str,
    files: &[(&str, &str)],
    ask: impl FnOnce(&LoadedPolicy<'_>, &FileSystemFake) -> T,
) -> Result<T, String> {
    let text =
        format!("resolve: {{ scopes: [{{ files: \"\", language: typescript }}] }}\ntree:\n{tree}");
    let language = TableLanguage::typescript(FactExtractorFake::new());
    let languages: [&dyn Language; 1] = [&language];
    let files = FileSystemFake::new(Vec::<String>::new(), files);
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

/// What `check` finds over the files, or the sentence it fails with.
fn found(tree: &str, files: &[(&str, &str)]) -> Result<Vec<Violation>, String> {
    let walked = files.iter().map(|(file, _)| (*file).to_owned()).collect();
    with_policy(tree, files, |policy, there| {
        evaluate_tree_use_case(policy, there, walked, "x", CollectOptions::default())
            .map(|one| one.findings.violations)
            .map_err(|error| error.to_string())
    })?
}

/// Each finding as its rule, its file and its subject.
fn said(tree: &str, files: &[(&str, &str)]) -> Vec<String> {
    let found = found(tree, files).unwrap();
    let mut out: Vec<String> = found.iter().map(Violation::fingerprint).collect();
    out.sort();
    out
}

fn ceiling(stated: &str) -> String {
    format!("  src/:\n    layout: open\n    lines: [{{ message: m, {stated} }}]\n")
}

fn is_too_long(max: usize, text: &str) -> bool {
    !said(&ceiling(&format!("max: {max}")), &[("src/a.ts", text)]).is_empty()
}

fn header(content: &str) -> String {
    format!(
        r#"
  src/:
    layout: open
    requires:
      - id: says-why
        message: m
        files: "{{concept}}/endpoint.ts"
        paths: ["{{dir}}/{{concept}}_test.ts"]
        content: {content}
"#
    )
}

const COVERAGE: &str = r"{ regex: '^\s*//[^\n]*coverage', flags: i }";

fn holds(content: &str, text: &str) -> bool {
    let files = [("src/a/endpoint.ts", ""), ("src/a/a_test.ts", text)];
    said(&header(content), &files).is_empty()
}

#[test]
fn a_file_may_have_as_many_lines_as_the_ceiling_and_no_more() {
    assert!(!is_too_long(120, ""));
    assert!(!is_too_long(120, &"\n".repeat(120)));
    assert!(is_too_long(120, &"\n".repeat(121)));
    // The last line counts with its end or without it.
    assert!(!is_too_long(2, "a\nb"));
    assert!(!is_too_long(2, "a\nb\n"));
    assert!(is_too_long(2, "a\nb\nc"));
    assert!(is_too_long(2, "a\nb\n\n"));
    assert!(!is_too_long(2, "a\r\nb\r\n"));
    // A carriage return by itself ends no line.
    assert!(!is_too_long(1, "a\rb\rc"));
    assert!(!is_too_long(1, "\u{feff}a\n"));
}

#[test]
fn with_a_ceiling_of_none_only_an_empty_file_passes() {
    assert!(!is_too_long(0, ""));
    assert!(is_too_long(0, "a"));
    assert!(is_too_long(0, "\n"));
}

#[test]
fn a_finding_counts_the_lines_and_is_the_same_one_as_the_file_grows() {
    let tree = ceiling("id: short, max: 1");
    let two = found(&tree, &[("src/a.ts", "a\nb")]).unwrap();
    let three = found(&tree, &[("src/a.ts", "a\nb\nc")]).unwrap();
    assert_eq!(two[0].message, "m (2 lines, and the most is 1)");
    assert_eq!(three[0].message, "m (3 lines, and the most is 1)");
    assert_eq!(two[0].fingerprint(), "structure|short|src/a.ts|");
    assert_eq!(two[0].fingerprint(), three[0].fingerprint());
    let one = found(&ceiling("max: 0"), &[("src/a.ts", "a")]).unwrap();
    assert_eq!(one[0].message, "m (1 line, and the most is 0)");
}

#[test]
fn a_ceiling_is_on_the_files_it_names() {
    let long = "a\nb";
    let tree = ceiling(r#"max: 1, files: ["{x}/handler.ts", "*_long.ts"], except: "src/b/**""#);
    let files = [
        ("src/a/handler.ts", long),
        ("src/b/handler.ts", long),
        ("src/a/c/handler.ts", long),
        ("src/a_long.ts", long),
        ("src/a.ts", long),
        ("lib/a/handler.ts", long),
    ];
    assert_eq!(
        said(&tree, &files),
        [
            "structure|src/lines-0|src/a/handler.ts|",
            "structure|src/lines-0|src/a_long.ts|"
        ]
    );
    // On a file key, the files of the key; an `except` refers to what they captured.
    let tree = "  src/:\n    layout: open\n    children:\n      \"{x}.view.ts\":\n        lines: [{ message: m, max: 1, except: \"src/a.view.ts\" }]\n";
    let files = [
        ("src/a.view.ts", long),
        ("src/b.view.ts", long),
        ("src/c.ts", long),
    ];
    assert_eq!(
        said(tree, &files),
        ["structure|src/{x}.view.ts/lines-0|src/b.view.ts|"]
    );
}

#[test]
fn entries_of_one_id_report_a_file_once() {
    let tree = "  src/:\n    layout: open\n    lines: [{ id: short, message: m, max: 1 }, { id: short, message: m, max: 2, files: \"a.ts\" }]\n";
    let text = "a\nb\nc";
    assert_eq!(
        said(tree, &[("src/a.ts", text)]),
        ["structure|short|src/a.ts|"]
    );
    with_policy(tree, &[], |policy, _| {
        let violation = found(tree, &[("src/a.ts", text)]).unwrap().remove(0);
        assert_eq!(policy.places_of(&violation), ["src/lines-0", "src/lines-1"]);
        let explained = explain_file_use_case(policy, &[], &NOWHERE, "src/a.ts").lines;
        let most: Vec<usize> = explained.iter().map(|(_, max)| *max).collect();
        assert_eq!(most, [1, 2]);
    })
    .unwrap();
}

#[test]
fn an_entry_that_selects_no_file_is_vacant() {
    let tree = r#"  src/:
    layout: open
    lines: [{ id: a, message: m, max: 1, files: "gone/*.ts" }, { message: m, max: 1 }]
"#;
    let vacant = |files: &[&str]| -> Vec<Option<String>> {
        let files: Vec<String> = files.iter().map(|one| (*one).to_owned()).collect();
        with_policy(tree, &[], |policy, _| {
            vacant_entries_of(&policy.structure, &files)
        })
        .unwrap()
        .into_iter()
        .inspect(|one| assert_eq!(one.node, "src"))
        .map(|one| one.lines)
        .collect()
    };
    assert_eq!(vacant(&["src/a.ts"]), [Some("src/lines-0".to_owned())]);
    assert_eq!(vacant(&["lib/a.ts"]).len(), 2);
}

#[test]
fn a_required_file_is_reported_by_the_one_that_asks() {
    let tree = header(COVERAGE);
    let asking = ("src/a/endpoint.ts", "");
    assert_eq!(
        said(&tree, &[asking]),
        ["structure|says-why|src/a/endpoint.ts|src/a/a_test.ts"]
    );
    let files = [asking, ("src/a/a_test.ts", "// no\n")];
    let found = found(&tree, &files).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].fingerprint(),
        "structure|says-why|src/a/a_test.ts|src/a/endpoint.ts, by says-why"
    );
    assert_eq!(
        found[0].message,
        r"m (src/a/endpoint.ts asks it for /^\s*//[^\n]*coverage/i)"
    );
    with_policy(&tree, &[], |policy, _| {
        assert_eq!(policy.places_of(&found[0]), ["src/requires-0"]);
        let owes = explain_file_use_case(policy, &[], &NOWHERE, "src/a/endpoint.ts").owes;
        assert_eq!(owes[0].holding.as_deref(), Some(r"/^\s*//[^\n]*coverage/i"));
    })
    .unwrap();
}

/// A baseline that carries the one would else carry the other.
#[test]
fn a_wrong_text_and_a_missing_file_are_never_the_same_finding() {
    let tree = r#"
  src/:
    layout: open
    requires:
      - id: pair
        message: m
        files: ["{m}/{n}.a.ts", "{m}/{n}.b.ts"]
        paths: ["src/{m}/{n}.a.ts", "src/{m}/{n}.b.ts"]
        content: { regex: because }
"#;
    let missing = said(tree, &[("src/m/x.b.ts", "")]);
    assert_eq!(
        missing,
        [
            "structure|pair|src/m/x.b.ts|src/m/x.a.ts",
            "structure|pair|src/m/x.b.ts|src/m/x.b.ts, by pair"
        ]
    );
    let wrong = said(tree, &[("src/m/x.b.ts", ""), ("src/m/x.a.ts", "because")]);
    assert!(!wrong.contains(&missing[0]), "{wrong:?}");
    assert!(wrong.contains(&"structure|pair|src/m/x.b.ts|src/m/x.a.ts, by pair".to_owned()));
}

#[test]
fn a_required_file_says_who_asks_it_for_what_and_only_what_is_measured_has_a_ceiling() {
    let tree = format!(
        "{}    lines: [{{ message: m, max: 2 }}]\n",
        header(COVERAGE)
    );
    with_policy(&tree, &[], |policy, _| {
        let walked = ["src/a/endpoint.ts", "src/a/a_test.ts"].map(ToOwned::to_owned);
        let asked = explain_file_use_case(policy, &walked, &NOWHERE, "src/a/a_test.ts").asked;
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].entry.name, "says-why");
        assert_eq!(asked[0].holding, r"/^\s*//[^\n]*coverage/i");
        assert_eq!(asked[0].askers(), "src/a/endpoint.ts");
        let measured = |file: &str| {
            !explain_file_use_case(policy, &walked, &NOWHERE, file)
                .lines
                .is_empty()
        };
        assert!(measured("src/a/a_test.ts"));
        assert!(!measured("src/a/WHY.md"));
    })
    .unwrap();
}

#[test]
fn a_text_that_many_files_ask_for_is_searched_once() {
    let reads = Cell::new(0);
    let text_of = |_: &str| -> Rc<str> {
        reads.set(reads.get() + 1);
        "because".into()
    };
    let texts = Texts::new(&text_of, &|_| Read::default());
    let one = TextRegex::new("because", "").unwrap();
    let other = TextRegex::new("Because", "").unwrap();
    for _ in 0..3 {
        assert!(texts.holds(&one, "a"));
        assert!(!texts.holds(&other, "a"));
        assert!(texts.holds(&one, "b"));
    }
    assert_eq!(reads.get(), 3);
}

#[test]
fn the_first_line_that_is_not_blank_is_asked_for() {
    for text in [
        "// Coverage: none",
        "\n\n  \t\n  // the coverage of it\nfn a() {}",
        "\r\n//COVERAGE",
        "///coverage",
        "//! coverage",
        "\u{a0}\u{2028}// coverage",
    ] {
        assert!(holds(COVERAGE, text), "{text:?}");
    }
    for text in [
        "",
        "\n\n",
        "// no\n// coverage",
        "fn a() {} // coverage",
        "/* coverage */",
        "//\ncoverage",
        "\u{feff}// coverage",
    ] {
        assert!(!holds(COVERAGE, text), "{text:?}");
    }
}

#[test]
fn the_flags_are_those_of_the_text() {
    assert!(!holds("{ regex: '^b' }", "a\nb"));
    assert!(holds("{ regex: '^b', flags: m }", "a\nb"));
    assert!(!holds("{ regex: 'a.b' }", "a\nb"));
    assert!(holds("{ regex: 'A.B', flags: is }", "a\nb"));
}

#[test]
fn a_file_can_owe_itself_some_text() {
    let tree = r#"
  src/:
    layout: open
    requires: [{ id: licence, message: m, paths: ["{dir}/{base}.ts"], content: { regex: "^// (c)" } }]
"#;
    // The parentheses are a group.
    let files = [("src/a.ts", "// c\n"), ("src/b.ts", "")];
    assert_eq!(
        said(tree, &files),
        ["structure|licence|src/b.ts|src/b.ts, by licence"]
    );
}

#[test]
fn a_file_that_cannot_be_read_fails_the_run() {
    let failure = |tree: &str, there: &[&str]| {
        with_policy(tree, &[], |policy, _| {
            // Each is there, and cannot be opened.
            let files = FileSystemFake::new(there.iter().copied(), &[("src/a/endpoint.ts", "")]);
            let walked = vec!["src/a/endpoint.ts".to_owned()];
            let evaluated =
                evaluate_tree_use_case(policy, &files, walked, "x", CollectOptions::default());
            evaluated.err().map(|error| error.to_string())
        })
        .unwrap()
    };
    let tree = header(COVERAGE);
    assert_eq!(failure(&tree, &[]), None);
    let failed = failure(&tree, &["src/a/a_test.ts"]).unwrap();
    assert!(failed.ends_with("open '/repo/src/a/a_test.ts'"), "{failed}");
}

#[test]
fn what_could_judge_nothing_is_refused() {
    let refused = |tree: &str| with_policy(tree, &[], |_, _| ()).unwrap_err();
    for (content, why) in [
        ("{ regex: 'a*' }", "an empty file has already"),
        ("{ regex: '(' }", "does not compile"),
        ("{ regex: 'a(?!b)' }", "look-around"),
        ("{ regex: 'a', flags: g }", "flags"),
        ("{ regex: 'a', flags: '' }", "flags"),
    ] {
        let said = refused(&header(content));
        assert!(said.contains(why), "{content}: {said}");
    }
    for (stated, why) in [
        ("max: -1", "greater than or equal to 0"),
        ("max: 1.5", "a whole number"),
        ("max: 4294967296", "less than or equal to 4294967295"),
        ("max: 1e30", "less than or equal to 4294967295"),
        (
            "max: 1, files: \"*.sql\"",
            "no file of that ending is judged",
        ),
        (
            "max: 1, files: \"a.ts\", except: \"src/a.ts\"",
            "could not be shown to report",
        ),
    ] {
        let said = refused(&ceiling(stated));
        assert!(said.contains(why), "{stated}: {said}");
    }
    let sql = "  src/:\n    layout: open\n    children: { \"a.sql\": { lines: [{ message: m, max: 1 }] } }\n";
    assert!(refused(sql).contains("no file of that ending is judged"));
}
