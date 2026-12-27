//! What 0.4.0 wrote of a repository still stands: its ledgers, with the hash of each phase and the
//! name of each sector, and its baseline, with a finding of every family. The fixture is frozen.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The repository's sources, which are here so that no pack is asked for them over this one.
const SOURCES: [(&str, &str); 5] = [
    ("lib/target.ts", "export const t = 1;\n"),
    ("lib/targets.ts", "export const t = 1;\n"),
    (
        "src/a/x.ts",
        "import { t } from \"../../lib/target.ts\"; export const a = t;\n",
    ),
    ("src/abc.ts", "export const c = 1;\n"),
    (
        "src/b/x.ts",
        "import { t } from \"../../lib/targets.ts\"; export const b = t;\nrun();\ndeclare function run(): void;\n",
    ),
];

const WRITTEN: [&str; 2] = [".architecture-campaigns", "architecture-baseline.json"];

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/released-0.4.0")
}

fn files_of(root: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
    if at.is_file() {
        let name = at.strip_prefix(root).unwrap().to_str().unwrap().to_owned();
        out.insert(name, fs::read_to_string(at).unwrap());
        return;
    }
    for one in fs::read_dir(at).unwrap() {
        files_of(root, &one.unwrap().path(), out);
    }
}

/// The repository as 0.4.0 left it.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let from = fixture();
    let mut files = BTreeMap::new();
    files_of(&from, &from, &mut files);
    files.extend(SOURCES.map(|(name, text)| (name.to_owned(), text.to_owned())));
    for (name, text) in files {
        let to = dir.path().join(name);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, text).unwrap();
    }
    dir
}

fn written(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for one in WRITTEN {
        files_of(root, &root.join(one), &mut out);
    }
    out
}

fn run(root: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_goodbones"))
        .current_dir(root)
        .args(args)
        .env_remove("ARCHITECTURE_CONFIG")
        .env("ARCHITECTURE_NOW", "2026-09-01T00:00:00.000Z")
        .output()
        .unwrap();
    let told = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{args:?}: {told}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn check_finds_nothing_new_and_nothing_stale() {
    let printed = run(repository().path(), &["check", "src", "lib", "--json"]);
    let read: serde_json::Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(read["ok"], true);
    assert_eq!(read["stale"], serde_json::json!([]));
    let campaign = &read["campaigns"][0];
    assert_eq!(
        campaign["plan"],
        serde_json::json!({ "refined": [], "changed": [], "unreceipted": [] })
    );
    assert_eq!(campaign["stale"], serde_json::json!([]));
    assert_eq!(campaign["new"], serde_json::json!([]));
}

#[test]
fn every_file_is_written_again_as_it_was() {
    let dir = repository();
    let before = written(dir.path());
    assert!(before.len() > 8, "{:?}", before.keys());
    run(dir.path(), &["objectives", "clear", "src", "lib"]);
    run(dir.path(), &["baseline", "src", "lib"]);
    assert_eq!(written(dir.path()), before);

    // And from nothing, as 0.4.0 wrote them.
    fs::remove_dir_all(dir.path().join(WRITTEN[0])).unwrap();
    fs::remove_file(dir.path().join(WRITTEN[1])).unwrap();
    run(dir.path(), &["objectives", "clear", "src", "lib"]);
    run(dir.path(), &["baseline", "src", "lib"]);
    assert_eq!(written(dir.path()), before);
}
