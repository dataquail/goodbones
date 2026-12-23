//! The bin over repositories that run campaigns, held to what is recorded of them: the exit code
//! and stderr, the `--json` documents as values, and the text byte for byte. The TypeScript bin
//! gave the first answers; `UPDATE_CORPUS=1 cargo test -p goodbones-cli --test campaigns_corpus`
//! rewrites the ones that differ.
//!
//! A new run has its `args`, a `status` of `null`, and a `stdout` and `stderr` of `""`. The `files`
//! and `resaved` of a state are inputs, and frozen (`ledger_bytes.rs` in goodbones-campaigns).
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::path::Path;
use std::process::Command;

use goodbones_core::testing::{rewrote, updating};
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

/// How the bin's answer differs from the recorded one, if it does; the run then holds the new one.
fn difference(root: &Path, now: &str, run: &mut Value) -> Option<String> {
    let args: Vec<String> = run["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one.as_str().unwrap().to_owned())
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
    let same = if args.iter().any(|one| one == "--json") && !expected.is_empty() {
        serde_json::from_str::<Value>(&stdout).ok() == serde_json::from_str::<Value>(expected).ok()
    } else {
        stdout == expected
    };
    let status = done.status.code().map(i64::from);
    if same && stderr == text(run, "stderr") && status == run["status"].as_i64() {
        return None;
    }
    let found = format!(
        "{args:?}\n--- expected ({}) {}\n{expected}\n--- answered ({status:?}) {stderr}\n{stdout}",
        run["status"],
        text(run, "stderr"),
    );
    if !same {
        run["stdout"] = stdout.into();
    }
    run["stderr"] = stderr.into();
    run["status"] = status.into();
    Some(found)
}

#[test]
fn the_bin_answers_as_recorded_over_campaigns() {
    let updating = updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap();
    let mut corpus: Value =
        serde_json::from_str(&std::fs::read_to_string(CORPUS).unwrap()).unwrap();
    let mut differences = Vec::new();
    for scenario in corpus.as_array_mut().unwrap() {
        let name = text(scenario, "name").to_owned();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for state in scenario["states"].as_array_mut().unwrap() {
            let (now, what) = (
                text(state, "now").to_owned(),
                text(state, "what").to_owned(),
            );
            apply(&root, &state["files"]);
            for run in state["runs"].as_array_mut().unwrap() {
                differences.extend(
                    difference(&root, &now, run).map(|found| format!("{name} · {what}: {found}")),
                );
            }
        }
    }
    if !differences.is_empty() && updating {
        let text = serde_json::to_string_pretty(&corpus).unwrap();
        std::fs::write(CORPUS, format!("{text}\n")).unwrap();
        panic!("{}", rewrote("UPDATE_CORPUS", &[CORPUS.to_owned()]));
    }
    assert!(
        differences.is_empty(),
        "{} differ\n{}",
        differences.len(),
        differences.join("\n\n")
    );
}
