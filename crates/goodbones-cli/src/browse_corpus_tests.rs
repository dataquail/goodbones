//! `browse build` over small repositories, held to what is recorded of them: the three documents as
//! JSON values, the exit code, stdout and stderr, and the page beside them. `goodbones-browser build`
//! gave the first answers; `UPDATE_CORPUS=1 cargo test -p goodbones-cli browse_corpus` rewrites the
//! ones that differ.
//!
//! A new scenario has a `name`, a `now`, its `roots` and `files`, a `status` of `null`, a `stdout` and
//! `stderr` of `""`, and `documents` whose `atlas`, `campaigns` and `status` are `null`.

use std::path::Path;

use goodbones_core::kernel::ordering::Collation;
use goodbones_core::testing::{brought_up_to_date, rewrote, updating};
use serde_json::{Value, json};

use crate::browse_tests::{Said, run_in};

const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/browse.json");

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value[key].as_str().unwrap()
}

/// The first few places two JSON values differ at. A key one of them lacks is a difference, though
/// the other holds `null` there.
fn differences(expected: &Value, answered: &Value, at: &str, out: &mut Vec<String>) {
    if expected == answered || out.len() > 8 {
        return;
    }
    match (expected, answered) {
        (Value::Object(left), Value::Object(right)) => {
            for key in left
                .keys()
                .chain(right.keys().filter(|key| !left.contains_key(*key)))
            {
                let at = format!("{at}.{key}");
                match (left.get(key), right.get(key)) {
                    (Some(one), Some(other)) => differences(one, other, &at, out),
                    (one, other) => out.push(format!("{at}: {one:?} / {other:?}")),
                }
            }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
            for (index, (one, other)) in left.iter().zip(right).enumerate() {
                differences(one, other, &format!("{at}[{index}]"), out);
            }
        }
        _ => out.push(format!("{at}: {expected} / {answered}")),
    }
}

/// How the bin's answer over one repository differs from the recorded one; the scenario then holds
/// the new one.
fn faults(above: &Path, scenario: &mut Value) -> Vec<String> {
    // The page names a repository by its folder.
    let root = above.join("repo");
    for (at, text) in scenario["files"].as_object().unwrap() {
        let full = root.join(at);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text.as_str().unwrap()).unwrap();
    }
    let mut argv = vec!["browse", "build", "--out", "site"];
    argv.extend(
        scenario["roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one.as_str().unwrap()),
    );
    let collation = Collation::from_env(Some("C"), None, None);
    let Said {
        code,
        stdout,
        stderr,
    } = run_in(&root, &argv, &collation, Some(text(scenario, "now")));
    let said = |text: String| text.replace(root.to_str().unwrap(), "<repo>");

    let mut out = Vec::new();
    let status = Some(i64::from(code));
    if status != scenario["status"].as_i64() {
        out.push(format!("exit {} / {status:?}", scenario["status"]));
        scenario["status"] = status.into();
    }
    let refused = status != Some(0);
    // This bin names a refused manifest's error by its kind, as every verb of it does, and
    // `goodbones-browser` does not.
    let expected = text(scenario, "stderr").replacen(
        "\n<repo>/architecture.yaml: ",
        "\nConfigInvalid: <repo>/architecture.yaml: ",
        usize::from(refused),
    );
    // What a JSON parser says of a text it refuses is its own: V8's there, serde's here.
    let held = |said: &str| {
        said.split_inclusive("SyntaxError: ")
            .next()
            .map(str::to_owned)
    };
    let (stdout, stderr) = (said(stdout), said(stderr));
    if stdout != text(scenario, "stdout") || held(&stderr) != held(&expected) {
        out.push(format!("stdout {stdout:?}, stderr {stderr:?}"));
        scenario["stdout"] = stdout.into();
        scenario["stderr"] = stderr.into();
    }
    assert_eq!(root.join("site/index.html").exists(), !refused);
    for (name, expected) in scenario["documents"].as_object_mut().unwrap() {
        let written = std::fs::read(root.join(format!("site/__goodbones/{name}.json")));
        let answered = written.map_or(Value::Null, |one| serde_json::from_slice(&one).unwrap());
        let before = out.len();
        differences(expected, &answered, name, &mut out);
        if *expected != answered && out.len() == before {
            out.push(format!("{name}: differs, at no place that was found"));
        }
        *expected = brought_up_to_date(expected, &answered);
    }
    out
}

#[test]
fn a_null_is_not_an_absent_key() {
    let (null, absent) = (json!({"a": {"title": null}}), json!({"a": {}}));
    for (expected, answered) in [(&null, &absent), (&absent, &null)] {
        let mut out = Vec::new();
        differences(expected, answered, "atlas", &mut out);
        assert_eq!(out.len(), 1);
        assert!(out.concat().starts_with("atlas.a.title: "));
    }
}

#[test]
fn an_export_holds_what_is_recorded() {
    let updating = updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap();
    let mut corpus: Value =
        serde_json::from_str(&std::fs::read_to_string(CORPUS).unwrap()).unwrap();
    let mut found = Vec::new();
    for scenario in corpus.as_array_mut().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let above = dir.path().canonicalize().unwrap();
        for fault in faults(&above, scenario) {
            found.push(format!("{} · {fault}", text(scenario, "name")));
        }
    }
    if !found.is_empty() && updating {
        // One space a level, for the documents are deep. A text's own line breaks are escaped.
        let mut text = String::new();
        for line in serde_json::to_string_pretty(&corpus).unwrap().lines() {
            let said = line.trim_start_matches(' ');
            text.extend(std::iter::repeat_n(' ', (line.len() - said.len()) / 2));
            text.push_str(said);
            text.push('\n');
        }
        std::fs::write(CORPUS, text).unwrap();
        panic!("{}", rewrote("UPDATE_CORPUS", &[CORPUS.to_owned()]));
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
