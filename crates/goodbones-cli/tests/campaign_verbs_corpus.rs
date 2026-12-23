//! The verbs, held to what is recorded of them, some over git repositories: the exit code and
//! stderr, the `--json` documents as values, the text byte for byte, and every file written or
//! removed, byte for byte. The TypeScript bin gave the first answers;
//! `UPDATE_CORPUS=1 cargo test -p goodbones-cli --test campaign_verbs_corpus` rewrites the ones that
//! differ.
//!
//! A step is the `files` changed by hand, the clock (`now`), then a command: `git`, or the bin's
//! `args`. A new one of the bin's has a `status` of `null`, a `stdout` and `stderr` of `""`, and
//! either has a `wrote` of `{}`.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use goodbones_core::testing::{rewrote, updating};
use serde_json::Value;

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-campaigns/tests/fixtures"
);

/// What the verbs of no family print, and what the command line refuses.
const TEXT: &str = "../../../goodbones-cli/tests/fixtures/cli-text.json";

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
            let text = std::fs::read_to_string(entry.path()).unwrap();
            out.insert(at, undated(&text));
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
                // A folder left empty is gone.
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

/// `infer` dates what it writes by the machine's clock, which no recording can hold. A long line is
/// wrapped, so the date may be on the line after its "on".
fn undated(said: &str) -> String {
    let mut out = String::new();
    let mut rest = said;
    while let Some(at) = rest.find(" on") {
        let (before, after) = rest.split_at(at + " on".len());
        let date = after.trim_start();
        let (gap, _) = after.split_at(after.len() - date.len());
        out.push_str(before);
        out.push_str(gap);
        rest = date;
        if let Some(day) = date.get(..10).filter(|day| !gap.is_empty() && is_day(day)) {
            out.push_str("<today>");
            rest = date.strip_prefix(day).unwrap_or(date);
        }
    }
    out + rest
}

/// `2026-09-01`.
fn is_day(text: &str) -> bool {
    text.char_indices().all(|(at, one)| match at {
        4 | 7 => one == '-',
        _ => one.is_ascii_digit(),
    })
}

/// The files a step wrote, by what they hold now, and `null` for each it removed.
fn wrote(before: &Files, after: &Files) -> Value {
    let written = after
        .iter()
        .filter(|(at, text)| before.get(*at) != Some(text));
    let removed = before.keys().filter(|at| !after.contains_key(*at));
    written
        .map(|(at, text)| (at.clone(), Value::from(text.as_str())))
        .chain(removed.map(|at| (at.clone(), Value::Null)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// How the bin's answer to one step differs from the recorded one, if it does; the step then holds
/// the new answer, all but the files it wrote.
fn difference(root: &Path, held: &Files, step: &mut Value) -> Option<String> {
    let args: Vec<String> = words(step, "args")
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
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
        without_base_folder(&undated(&said).replace(root.to_str().unwrap(), "<repo>"))
    };
    let (stdout, stderr) = (said(done.stdout), said(done.stderr));
    let status = done.status.code().map(i64::from);

    let mut out = String::new();
    let expected = text(step, "stdout");
    let same = if args.iter().any(|one| one == "--json") && !expected.is_empty() {
        serde_json::from_str::<Value>(&stdout).ok() == serde_json::from_str::<Value>(expected).ok()
    } else {
        stdout == expected
    };
    // Where git itself refuses, the TypeScript bin quoted the command line it ran, which was its own.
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
        if !same {
            step["stdout"] = stdout.into();
        }
        if !same_error {
            step["stderr"] = stderr.into();
        }
        step["status"] = status.into();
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

/// Plays a corpus, and answers what it holds. Under `UPDATE_CORPUS=1` it is rewritten where the bin
/// answered differently.
fn replay(fixture: &str) -> Value {
    let at = format!("{FIXTURES}/{fixture}");
    let updating = updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap();
    let mut corpus: Value = serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
    let differences: Vec<String> = std::thread::scope(|scope| {
        let scenarios = corpus.as_array_mut().unwrap().iter_mut();
        let playing: Vec<_> = scenarios
            .map(|one| scope.spawn(move || difference_in(one, updating)))
            .collect();
        let played = playing.into_iter().map(|one| one.join().unwrap());
        played.flatten().collect()
    });
    if !differences.is_empty() && updating {
        let text = serde_json::to_string_pretty(&corpus).unwrap();
        std::fs::write(&at, format!("{text}\n")).unwrap();
    }
    assert!(
        differences.is_empty() || !updating,
        "{}",
        rewrote("UPDATE_CORPUS", &[at])
    );
    assert!(
        differences.is_empty(),
        "{} scenarios differ\n{}",
        differences.len(),
        differences.join("\n\n")
    );
    corpus
}

/// The first step the bin answers differently; the steps after it lean on what it wrote. When
/// updating, every step is played, and each holds what this run said and wrote.
fn difference_in(scenario: &mut Value, updating: bool) -> Option<String> {
    let name = text(scenario, "name").to_owned();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut held = Files::new();
    let mut first = None;
    let steps = scenario["steps"].as_array_mut().unwrap();
    for (index, step) in steps.iter_mut().enumerate() {
        change(&root, &mut held, &step["files"], true);
        let before = held.clone();
        change(&root, &mut held, &step["wrote"], false);
        let found = if step["git"].is_array() {
            git(&root, step);
            None
        } else {
            difference(&root, &held, step)
        };
        if updating {
            // git writes too: a checkout restores what was committed, which may be a new answer.
            let mut after = Files::new();
            tree_of(&root, "", &mut after);
            if after != held {
                step["wrote"] = wrote(&before, &after);
                held = after;
                first.get_or_insert_with(|| format!("{name} · step {index}: it wrote otherwise"));
            }
        }
        if let Some(found) = found {
            let found = format!("{name} · step {index}: {found}");
            if !updating {
                return Some(found);
            }
            first.get_or_insert(found);
        }
    }
    first
}

#[test]
fn the_verbs_say_and_write_what_is_recorded() {
    replay("campaign-verbs.json");
}

#[test]
fn the_other_verbs_print_and_refuse_what_is_recorded() {
    replay(TEXT);
}

#[test]
fn the_nudge_and_the_history_say_what_is_recorded() {
    replay("nudge.json");
}

/// What each seeded fault, control and probe is known by, in both modes of the nudge: its exit
/// code, and the verdict on the sector. Stated apart from the recording, so that rewriting it cannot
/// hide a fault that is no longer caught.
const OUTCOMES: [(&str, i64, &str); 18] = [
    ("F1", 0, "ok"),
    ("F1b", 1, "back"),
    ("F2", 1, "back"),
    ("F3", 1, "back"),
    ("F4", 1, "ahead"),
    ("F5", 1, "back"),
    ("F6", 0, "ok"),
    ("F7", 1, "back"),
    ("F8", 1, "back"),
    ("F9", 0, "ok"),
    ("F10", 0, "ok"),
    ("F11", 0, "ok"),
    ("F11b", 0, "ok"),
    ("P1", 0, "ok"),
    ("P2", 0, "silent"),
    ("P3", 0, "silent"),
    ("P4", 0, "silent"),
    ("P5", 0, "ok"),
];

/// The strangling's seeded faults: `tests/fixtures/strangler/README.md` in goodbones-campaigns.
#[test]
fn the_seeded_faults_are_answered_as_recorded_and_as_they_are_known() {
    let corpus = replay("strangler/faults.json");
    let scenarios = corpus.as_array().unwrap();
    assert_eq!(scenarios.len(), OUTCOMES.len());
    for (scenario, (id, status, verdict)) in scenarios.iter().zip(OUTCOMES) {
        let name = text(scenario, "name");
        assert_eq!(name.split(" · ").next(), Some(id));
        let nudges: Vec<(Option<i64>, String)> = scenario["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|step| step["args"].is_array())
            .filter(|step| {
                let args = words(step, "args");
                args.contains(&"--changed") && args.contains(&"--json")
            })
            .map(|step| (step["status"].as_i64(), verdict_on_billing(step)))
            .collect();
        let known = (Some(status), verdict.to_owned());
        assert_eq!(nudges, [known.clone(), known], "{name}");
    }
}

/// `silent` when the nudge does not name the sector.
fn verdict_on_billing(step: &Value) -> String {
    let said: Value = serde_json::from_str(text(step, "stdout")).unwrap();
    let sectors = said.get("sectors").and_then(Value::as_array).unwrap();
    let billing = sectors.iter().find(|one| one["sector"] == "billing");
    billing
        .map_or("silent", |one| text(one, "verdict"))
        .to_owned()
}
