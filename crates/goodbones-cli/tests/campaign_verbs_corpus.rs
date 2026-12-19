//! The campaign verbs, held to what the TypeScript bin said and wrote
//! (`scripts/rust-parity/dump-campaign-verbs.mjs`): the exit code and stderr, the `--json`
//! documents as values, the text byte for byte, and every file written or removed, byte for byte.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

const CORPUS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-campaigns/tests/fixtures/campaign-verbs.json"
);

type Files = BTreeMap<String, String>;

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value[key].as_str().unwrap()
}

fn tree_of(root: &Path, under: &str, out: &mut Files) {
    for entry in std::fs::read_dir(root.join(under)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let at = if under.is_empty() {
            name
        } else {
            format!("{under}/{name}")
        };
        if entry.path().is_dir() {
            tree_of(root, &at, out);
        } else {
            out.insert(at, std::fs::read_to_string(entry.path()).unwrap());
        }
    }
}

/// The changes a step states, made to the tree and to what it should hold.
fn change(root: &Path, held: &mut Files, changes: &Value, on_disk: bool) {
    for (at, text) in changes.as_object().into_iter().flatten() {
        let full = root.join(at);
        if let Some(text) = text.as_str() {
            held.insert(at.clone(), text.to_owned());
            if on_disk {
                std::fs::create_dir_all(full.parent().unwrap()).unwrap();
                std::fs::write(full, text).unwrap();
            }
        } else {
            held.remove(at);
            if on_disk {
                std::fs::remove_file(&full).unwrap();
                // The oracle's script removes whole folders: a folder left empty is gone.
                let mut folder = full.parent().unwrap();
                while folder != root && std::fs::remove_dir(folder).is_ok() {
                    folder = folder.parent().unwrap();
                }
            }
        }
    }
}

/// How the bin's answer to one step differs from the oracle's, if it does.
fn difference(root: &Path, held: &Files, step: &Value) -> Option<String> {
    let args: Vec<&str> = step["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one.as_str().unwrap())
        .collect();
    let mut command = Command::new(env!("CARGO_BIN_EXE_architecture"));
    command
        .args(&args)
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .env("ARCHITECTURE_NOW", text(step, "now"));
    for (name, value) in step["env"].as_object().into_iter().flatten() {
        command.env(name, value.as_str().unwrap());
    }
    let done = command.output().unwrap();
    let said = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .unwrap()
            .replace(root.to_str().unwrap(), "<repo>")
    };
    let (stdout, stderr) = (said(done.stdout), said(done.stderr));
    let status = done.status.code().map(i64::from);

    let mut out = String::new();
    let expected = text(step, "stdout");
    let same = if args.contains(&"--json") && !expected.is_empty() {
        serde_json::from_str::<Value>(&stdout).ok() == serde_json::from_str::<Value>(expected).ok()
    } else {
        stdout == expected
    };
    if !same || stderr != text(step, "stderr") || status != step["status"].as_i64() {
        out = format!(
            "--- expected ({}) {}\n{expected}\n--- answered ({status:?}) {stderr}\n{stdout}",
            step["status"],
            text(step, "stderr"),
        );
    }
    let mut found = Files::new();
    tree_of(root, "", &mut found);
    for at in held.keys().chain(found.keys()) {
        let (want, got) = (held.get(at), found.get(at));
        if want != got {
            out = format!("{out}\n--- {at} should hold\n{want:?}\n--- and holds\n{got:?}");
        }
    }
    (!out.is_empty()).then(|| format!("{args:?}\n{out}"))
}

#[test]
fn the_verbs_say_and_write_what_the_typescript_ones_do() {
    let corpus: Value = serde_json::from_str(&std::fs::read_to_string(CORPUS).unwrap()).unwrap();
    let mut differences = Vec::new();
    for scenario in corpus.as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut held = Files::new();
        for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            change(&root, &mut held, &step["files"], true);
            change(&root, &mut held, &step["wrote"], false);
            if let Some(found) = difference(&root, &held, step) {
                // The steps after it lean on what this one wrote.
                differences.push(format!(
                    "{} · step {index}: {found}",
                    text(scenario, "name")
                ));
                break;
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{} scenarios differ\n{}",
        differences.len(),
        differences.join("\n\n")
    );
}
