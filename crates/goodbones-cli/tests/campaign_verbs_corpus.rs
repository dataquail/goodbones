//! The campaign verbs, held to what the TypeScript bin said and wrote
//! (`scripts/rust-parity/dump-campaign-verbs.mjs`, and `dump-nudge.mjs` over git repositories): the exit code and stderr, the `--json`
//! documents as values, the text byte for byte, and every file written or removed, byte for byte.
#![forbid(unsafe_code)]
// An integration test is all helpers, which clippy's test exemptions do not reach.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-campaigns/tests/fixtures"
);

type Files = BTreeMap<String, String>;

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value[key].as_str().unwrap()
}

fn tree_of(root: &Path, under: &str, out: &mut Files) {
    for entry in std::fs::read_dir(root.join(under)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        // git's own folder, and the cache of evaluated base trees.
        if name == ".git" || name == "node_modules" {
            continue;
        }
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

/// A program with nothing of this machine's: no git configuration, no repository a hook points at.
fn hermetic(program: &str, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C");
    command
}

fn words<'v>(step: &'v Value, key: &str) -> Vec<&'v str> {
    let all = step[key].as_array().unwrap().iter();
    all.map(|one| one.as_str().unwrap()).collect()
}

/// Dated by the step's clock, so a commit has the sha it had when the corpus was recorded.
fn git(root: &Path, step: &Value) {
    let done = hermetic("git", root)
        .args(words(step, "git"))
        .env("GIT_AUTHOR_NAME", "Dev")
        .env("GIT_AUTHOR_EMAIL", "dev@example.com")
        .env("GIT_COMMITTER_NAME", "Dev")
        .env("GIT_COMMITTER_EMAIL", "dev@example.com")
        .env("GIT_AUTHOR_DATE", text(step, "now"))
        .env("GIT_COMMITTER_DATE", text(step, "now"))
        .output()
        .unwrap();
    assert!(done.status.success(), "{step}\n{done:?}");
}

/// The folder a base tree is laid out in is named at random, and the tree is `tree` inside it.
fn without_base_folder(said: &str) -> String {
    const NAME: &str = "/goodbones-base-";
    let mut out = String::new();
    let mut rest = said;
    while let Some((before, after)) = rest.split_once(NAME) {
        let path = |one: char| !(one.is_whitespace() || ":'\"`(".contains(one));
        out.push_str(before.trim_end_matches(path));
        out.push_str("<base>");
        rest = after.trim_start_matches(|one: char| one.is_ascii_alphanumeric());
        rest = rest.strip_prefix("/tree").unwrap_or(rest);
    }
    out + rest
}

/// How the bin's answer to one step differs from the oracle's, if it does.
fn difference(root: &Path, held: &Files, step: &Value) -> Option<String> {
    let args = words(step, "args");
    let dir = root.join(step["cwd"].as_str().unwrap_or_default());
    let mut command = hermetic(env!("CARGO_BIN_EXE_architecture"), &dir);
    command
        .args(&args)
        .env("ARCHITECTURE_NOW", text(step, "now"));
    for (name, value) in step["env"].as_object().into_iter().flatten() {
        command.env(name, value.as_str().unwrap());
    }
    let done = command.output().unwrap();
    let said = |bytes: Vec<u8>| {
        let said = String::from_utf8(bytes).unwrap();
        without_base_folder(&said.replace(root.to_str().unwrap(), "<repo>"))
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
    // Where git itself refuses, the oracle quotes the command line it ran, which is its own.
    let same_error = match text(step, "stderr").split_once("Command failed: git ") {
        Some((before, _)) => stderr.len() > before.len() && stderr.starts_with(before),
        None => stderr == text(step, "stderr"),
    };
    if !same || !same_error || status != step["status"].as_i64() {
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

fn replay(fixture: &str) {
    let corpus = std::fs::read_to_string(format!("{FIXTURES}/{fixture}")).unwrap();
    let corpus: Value = serde_json::from_str(&corpus).unwrap();
    let differences: Vec<String> = std::thread::scope(|scope| {
        let scenarios = corpus.as_array().unwrap().iter();
        let playing: Vec<_> = scenarios
            .map(|one| scope.spawn(|| difference_in(one)))
            .collect();
        let played = playing.into_iter().map(|one| one.join().unwrap());
        played.flatten().collect()
    });
    assert!(
        differences.is_empty(),
        "{} scenarios differ\n{}",
        differences.len(),
        differences.join("\n\n")
    );
}

/// The first step the bin answers differently; the steps after it lean on what it wrote.
fn difference_in(scenario: &Value) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut held = Files::new();
    for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
        change(&root, &mut held, &step["files"], true);
        change(&root, &mut held, &step["wrote"], false);
        if step["git"].is_array() {
            git(&root, step);
        } else if let Some(found) = difference(&root, &held, step) {
            return Some(format!(
                "{} · step {index}: {found}",
                text(scenario, "name")
            ));
        }
    }
    None
}

#[test]
fn the_verbs_say_and_write_what_the_typescript_ones_do() {
    replay("campaign-verbs.json");
}

#[test]
fn the_nudge_and_the_history_say_what_the_typescript_ones_do() {
    replay("nudge.json");
}

/// The strangling's seeded faults: `tests/fixtures/strangler/README.md` in goodbones-campaigns.
#[test]
fn the_seeded_faults_are_answered_as_the_typescript_ones_are() {
    replay("strangler/faults.json");
}
