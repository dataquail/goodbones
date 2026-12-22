//! `browse build` over small repositories, held to what `goodbones-browser build` wrote of them
//! (`scripts/rust-parity/dump-browse.mjs`): the three documents as JSON values, the exit code,
//! stdout and stderr, and the page beside them.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

const CORPUS: &str = include_str!("fixtures/browse.json");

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

/// How the bin's answer over one repository differs from the oracle's.
fn faults(above: &Path, scenario: &Value) -> Vec<String> {
    // The page names a repository by its folder.
    let root = above.join("repo");
    for (at, text) in scenario["files"].as_object().unwrap() {
        let full = root.join(at);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text.as_str().unwrap()).unwrap();
    }
    std::fs::create_dir(above.join("page")).unwrap();
    std::fs::write(above.join("page/index.html"), "<html>").unwrap();

    let done = Command::new(env!("CARGO_BIN_EXE_architecture"))
        .args(["browse", "build", "--out", "site", "--page", "../page"])
        .args(
            scenario["roots"]
                .as_array()
                .unwrap()
                .iter()
                .map(|one| one.as_str().unwrap()),
        )
        .current_dir(&root)
        .env("ARCHITECTURE_NOW", text(scenario, "now"))
        .env("LC_ALL", "C")
        .env_remove("ARCHITECTURE_CONFIG")
        .output()
        .unwrap();
    let said = |bytes: Vec<u8>| {
        let text = String::from_utf8(bytes).unwrap();
        text.replace(root.to_str().unwrap(), "<repo>")
    };

    let mut out = Vec::new();
    let status = done.status.code().map(i64::from);
    if status != scenario["status"].as_i64() {
        out.push(format!("exit {} / {status:?}", scenario["status"]));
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
    let (stdout, stderr) = (said(done.stdout), said(done.stderr));
    if stdout != text(scenario, "stdout") || held(&stderr) != held(&expected) {
        out.push(format!("stdout {stdout:?}, stderr {stderr:?}"));
    }
    assert_eq!(root.join("site/index.html").exists(), !refused);
    for (name, expected) in scenario["documents"].as_object().unwrap() {
        let written = std::fs::read(root.join(format!("site/__goodbones/{name}.json")));
        let answered = written.map_or(Value::Null, |one| serde_json::from_slice(&one).unwrap());
        let before = out.len();
        differences(expected, &answered, name, &mut out);
        if *expected != answered && out.len() == before {
            out.push(format!("{name}: differs, at no place that was found"));
        }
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
fn an_export_holds_what_the_typescript_one_does() {
    let corpus: Value = serde_json::from_str(CORPUS).unwrap();
    let mut found = Vec::new();
    for scenario in corpus.as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let above = dir.path().canonicalize().unwrap();
        for fault in faults(&above, scenario) {
            found.push(format!("{} · {fault}", text(scenario, "name")));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
