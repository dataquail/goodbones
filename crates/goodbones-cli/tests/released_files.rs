//! What 0.4.0 wrote of a repository still stands: its ledgers, with the hash of each phase and the
//! name of each sector, and its baseline, with a finding of every family. The fixtures are frozen.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A repository that 0.4.0 wrote files of: the folder they are in, and its sources, which are here so
/// that no pack is asked for them over this repository.
struct Released {
    fixture: &'static str,
    sources: &'static [(&'static str, &'static str)],
    written: &'static [&'static str],
}

const EVERY_FAMILY: Released = Released {
    fixture: "released-0.4.0",
    sources: &SOURCES,
    written: &[".architecture-campaigns", "architecture-baseline.json"],
};

/// Sectors whose names end at an extension, a marker that `owns` a file beside its folder, and paths
/// written from an alias for the root.
const PAGES: Released = Released {
    fixture: "released-0.4.0-pages",
    sources: &PAGE_SOURCES,
    written: &[".architecture-campaigns"],
};

const CALLS: &str = "legacy();\ndeclare function legacy(): void;\n";

const PAGE_SOURCES: [(&str, &str); 7] = [
    ("lib/target.ts", "export const t = 1;\n"),
    (
        "src/billing/context.ts",
        "export const sector = { name: \"billing\", owns: [\"src/services/money\", \"src/pages/about*\"] };\n",
    ),
    (
        "src/pages/about.page.ts",
        "import \"../../lib/target.ts\";\n",
    ),
    ("src/pages/home.page.css.ts", CALLS),
    ("src/pages/home.page.ts", CALLS),
    ("src/services/money.ts", CALLS),
    ("src/services/money/a.ts", CALLS),
];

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

fn fixture(released: &Released) -> PathBuf {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fixtures.join(released.fixture)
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
fn repository(released: &Released) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let from = fixture(released);
    let mut files = BTreeMap::new();
    files_of(&from, &from, &mut files);
    let sources = released.sources.iter();
    files.extend(sources.map(|(name, text)| ((*name).to_owned(), (*text).to_owned())));
    for (name, text) in files {
        let to = dir.path().join(name);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, text).unwrap();
    }
    dir
}

fn written(released: &Released, root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for one in released.written {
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

fn nothing_is_new_and_nothing_stale(released: &Released) {
    let printed = run(
        repository(released).path(),
        &["check", "src", "lib", "--json"],
    );
    let read: serde_json::Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(read["ok"], true);
    assert_eq!(read["stale"], serde_json::json!([]));
    let campaigns = read["campaigns"].as_array().unwrap();
    assert!(!campaigns.is_empty());
    for campaign in campaigns {
        assert_eq!(
            campaign["plan"],
            serde_json::json!({ "refined": [], "changed": [], "unreceipted": [] })
        );
        assert_eq!(campaign["stale"], serde_json::json!([]));
        assert_eq!(campaign["new"], serde_json::json!([]));
    }
}

fn every_file_is_written_again_as_it_was(released: &Released) {
    let dir = repository(released);
    let root = dir.path();
    let write = || {
        run(root, &["objectives", "clear", "src", "lib"]);
        if released.written.contains(&"architecture-baseline.json") {
            run(root, &["baseline", "src", "lib"]);
        }
    };
    let before = written(released, root);
    assert!(before.len() > 4, "{:?}", before.keys());
    write();
    assert_eq!(written(released, root), before);

    // And from nothing, as 0.4.0 wrote them.
    for one in released.written {
        let at = root.join(one);
        if at.is_dir() {
            fs::remove_dir_all(at).unwrap();
        } else {
            fs::remove_file(at).unwrap();
        }
    }
    write();
    assert_eq!(written(released, root), before);
}

#[test]
fn a_finding_of_every_family_stands() {
    nothing_is_new_and_nothing_stale(&EVERY_FAMILY);
    every_file_is_written_again_as_it_was(&EVERY_FAMILY);
}

#[test]
fn a_sector_that_ends_at_an_extension_stands() {
    nothing_is_new_and_nothing_stale(&PAGES);
    every_file_is_written_again_as_it_was(&PAGES);
}
