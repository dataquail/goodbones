//! The bin over repositories that run campaigns, held to what the TypeScript bin said of them
//! (`scripts/rust-parity/dump-cli-campaigns.mjs`, which also wrote the ledgers): the exit code
//! and stderr, the `--json` documents as values, and the text byte for byte.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;
use std::process::Command;

use serde_json::Value;

const CORPUS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-campaigns/tests/fixtures/cli-campaigns.json"
);

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value[key].as_str().unwrap()
}

fn apply(root: &Path, files: &Value) {
    for (at, text) in files.as_object().unwrap() {
        let full = root.join(at);
        match text.as_str() {
            None => std::fs::remove_file(full).unwrap(),
            Some(text) => {
                std::fs::create_dir_all(full.parent().unwrap()).unwrap();
                std::fs::write(full, text).unwrap();
            }
        }
    }
}

/// How the bin's answer differs from the oracle's, if it does.
fn difference(root: &Path, now: &str, run: &Value) -> Option<String> {
    let args: Vec<&str> = run["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one.as_str().unwrap())
        .collect();
    let done = Command::new(env!("CARGO_BIN_EXE_architecture"))
        .args(&args)
        .current_dir(root)
        .env("ARCHITECTURE_NOW", now)
        .env("LC_ALL", "C")
        .env_remove("ARCHITECTURE_CONFIG")
        .output()
        .unwrap();
    let said = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .unwrap()
            .replace(root.to_str().unwrap(), "<repo>")
    };
    let (stdout, stderr) = (said(done.stdout), said(done.stderr));
    let expected = text(run, "stdout");
    let same = if args.contains(&"--json") && !expected.is_empty() {
        serde_json::from_str::<Value>(&stdout).ok() == serde_json::from_str::<Value>(expected).ok()
    } else {
        stdout == expected
    };
    let status = done.status.code().map(i64::from);
    if same && stderr == text(run, "stderr") && status == run["status"].as_i64() {
        return None;
    }
    Some(format!(
        "{args:?}\n--- expected ({}) {}\n{expected}\n--- answered ({status:?}) {stderr}\n{stdout}",
        run["status"],
        text(run, "stderr"),
    ))
}

#[test]
fn the_bin_answers_as_the_typescript_one_over_campaigns() {
    let corpus: Value = serde_json::from_str(&std::fs::read_to_string(CORPUS).unwrap()).unwrap();
    let mut differences = Vec::new();
    for scenario in corpus.as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for state in scenario["states"].as_array().unwrap() {
            apply(&root, &state["files"]);
            for run in state["runs"].as_array().unwrap() {
                differences.extend(difference(&root, text(state, "now"), run).map(|found| {
                    format!(
                        "{} · {}: {found}",
                        text(scenario, "name"),
                        text(state, "what")
                    )
                }));
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{} differ\n{}",
        differences.len(),
        differences.join("\n\n")
    );
}
