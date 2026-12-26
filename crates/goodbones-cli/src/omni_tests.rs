//! #171's acceptance, and #349's: omni-template's rules in goodbones' vocabulary, held by `test` to
//! omni's own probes over a copy of its fixture workspace (#170's, taken at 35da018).
//!
//! The `[[crate]]`, `[[crate_check]]` and `[[crate_feature]]` rules are in
//! `tests/fixtures/omni-cargo.yaml`, and the other families' beside the workspace itself.

use std::path::Path;

use crate::tests::{invoke, write};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-rust/tests/fixtures/omni"
);
const POLICY: &str = include_str!("../tests/fixtures/omni-cargo.yaml");
const CARGO_CASES: &str = include_str!("../tests/fixtures/omni-cargo.test.yaml");

/// So that a case dropped from a file is seen.
const CARGO_VERDICTS: u64 = 38;
const OTHER_VERDICTS: u64 = 135;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new(policy: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(Path::new(FIXTURE), dir.path());
        write(dir.path(), "architecture.yaml", policy);
        Self(dir)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    /// Adds a dependency on a crate the fixture has no other of.
    fn depend(&self, manifest: &str, package: &str) {
        let read = std::fs::read_to_string(self.root().join(manifest)).unwrap();
        let kept: String = read
            .lines()
            .filter(|one| !one.starts_with(&format!("{package} = ")))
            .map(|one| format!("{one}\n"))
            .collect();
        let line = format!("[dependencies]\n{package} = \"1\"\n");
        write(
            self.root(),
            manifest,
            &kept.replacen("[dependencies]\n", &line, 1),
        );
    }

    /// Every violation's message, and what `check` failed with.
    fn check(&self) -> Vec<String> {
        let (result, terminal, _) = invoke(
            self.root(),
            &["check", "crates", "xtask", "--json"],
            &[],
            true,
        );
        let printed = terminal.stdout.borrow().clone();
        let report: serde_json::Value =
            serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
        let messages: Vec<String> = report["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                assert_eq!(one["kind"], "cargo", "{one}");
                one["message"].as_str().unwrap().to_owned()
            })
            .collect();
        assert_eq!(result.is_ok(), messages.is_empty());
        messages
    }
}

#[test]
fn the_fixture_as_it_stands_is_allowed() {
    assert_eq!(Fixture::new(POLICY).check(), Vec::<String>::new());
}

/// How many verdicts `test` gave, once every one of them holds.
fn holds(root: &Path) -> u64 {
    let (result, terminal, _) = invoke(root, &["test", "--json"], &[], true);
    let printed = terminal.stdout.take();
    let read: serde_json::Value =
        serde_json::from_str(&printed).unwrap_or_else(|_| panic!("{result:?}\n{printed}"));
    let rows = read["expectations"].as_array().unwrap().iter();
    let wrong: Vec<_> = rows.filter(|one| one["holds"] == false).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    read["total"].as_u64().unwrap()
}

#[test]
fn the_cargo_rules_answer_omnis_probes_as_it_does() {
    let fixture = Fixture::new(POLICY);
    write(fixture.root(), "architecture.test.yaml", CARGO_CASES);
    assert_eq!(holds(fixture.root()), CARGO_VERDICTS);
}

#[test]
fn the_other_rules_answer_omnis_probes_as_it_does_but_where_they_diverge() {
    assert_eq!(holds(Path::new(FIXTURE)), OTHER_VERDICTS);
}

/// omni proves slack on its real tree, which the fixture is not: there, `database` drops `time`.
/// Here `database` takes everything it is granted, and then drops `time` too.
#[test]
fn the_slack_check_refuses_an_unused_grant() {
    let database = POLICY.split("  \"crates/database/\":").nth(1).unwrap();
    let database = database.split("\n  \"").next().unwrap();
    let policy = format!(
        "resolve: {{ scopes: [{{ files: \"\", language: rust }}] }}\ncargo:\n  slack:\n    message: \"[allowlist-slack] Delete the entry.\"\ntree:\n  \"crates/database/\":{}\n",
        database.replace("[pretty_assertions]", "[]")
    );
    let fixture = Fixture::new(&policy);
    for name in ["serde_json", "time", "tokio", "uuid"] {
        fixture.depend("crates/database/Cargo.toml", name);
    }
    assert_eq!(fixture.check(), Vec::<String>::new());
    let manifest = fixture.root().join("crates/database/Cargo.toml");
    let read = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        read.replacen(
            "time = \"1\"
",
            "",
            1,
        ),
    )
    .unwrap();
    assert_eq!(
        fixture.check(),
        [
            "[allowlist-slack] Delete the entry. (crates-database: external \"time\", which no crate uses)"
        ]
    );
}
