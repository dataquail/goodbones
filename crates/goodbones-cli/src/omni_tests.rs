//! #171's acceptance: omni-template's `[[crate]]`, `[[crate_check]]` and `[[crate_feature]]`
//! rules in the cargo family's vocabulary (`tests/fixtures/omni-cargo.yaml`), through this bin's
//! own `check`, over a copy of omni's fixture workspace (#170's, taken at 35da018).
//!
//! Every rule's own probe in omni's `crates/architecture.toml` must be refused, and the cases of
//! `xtask/src/probes.rs`'s `table()` that judge these rules must answer as they do there. A
//! verdict is "a violation whose message begins `[<omni rule id>]`". A dependency on a crate the
//! fixture lacks is planted as omni plants it: a stub under `vendor/`, outside the workspace.
//! cargo-deny's verdicts in that table are its own, and out of scope.

use std::path::{Path, PathBuf};

use crate::tests::{invoke, write};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../goodbones-rust/tests/fixtures/omni"
);
const POLICY: &str = include_str!("../tests/fixtures/omni-cargo.yaml");

const DOMAIN: &str = "crates/modules/todos/domain";
const APPLICATION: &str = "crates/modules/todos/application";
const INFRASTRUCTURE: &str = "crates/modules/todos/infrastructure";

/// Each `[[crate]]` rule's probe: the rule, the crate, and what it may not take.
const CRATE_PROBES: [(&str, &str, &str); 20] = [
    ("module-domain", DOMAIN, "omni-cqrs"),
    ("module-application", APPLICATION, "tokio-postgres"),
    ("module-infrastructure", INFRASTRUCTURE, "todos-interface"),
    (
        "module-interface",
        "crates/modules/todos/interface",
        "database",
    ),
    (
        "module-imports",
        "crates/modules/todos/imports",
        "user-application",
    ),
    ("module-exports", "crates/modules/user/exports", "database"),
    ("module-module", "crates/modules/todos/module", "axum"),
    ("kernel", "crates/kernel", "database"),
    ("database", "crates/database", "axum"),
    ("contracts", "crates/contracts", "database"),
    ("platform-infra", "crates/platform-infra", "todos-domain"),
    ("app", "crates/app", "todos-application"),
    ("platform-worker", "crates/platform-worker", "todos-module"),
    ("platform-native", "crates/platform-native", "todos-module"),
    ("client", "crates/client", "app"),
    ("cli", "crates/cli", "app"),
    ("mcp", "crates/mcp", "app"),
    ("test-support", "crates/test-support", "todos-domain"),
    ("jobs", "crates/jobs", "axum"),
    ("xtask", "xtask", "kernel"),
];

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

    fn edit(&self, file: &str, change: impl Fn(String) -> String) {
        let before = std::fs::read_to_string(self.root().join(file)).unwrap();
        let after = change(before.clone());
        assert_ne!(before, after, "{file} is unchanged");
        write(self.root(), file, &after);
    }

    /// The fixture crate of that name, or a stub for it.
    fn crate_named(&self, name: &str) -> PathBuf {
        let mut pending = vec![self.root().join("crates")];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.ends_with("Cargo.toml")
                    && std::fs::read_to_string(&path)
                        .unwrap()
                        .contains(&format!("name = \"{name}\""))
                {
                    return path.parent().unwrap().to_path_buf();
                }
            }
        }
        let stub = format!("vendor/{name}");
        if !self.root().join(&stub).exists() {
            self.plant_crate(&stub, name);
        }
        self.root().join(stub)
    }

    fn plant_crate(&self, dir: &str, name: &str) {
        write(
            self.root(),
            &format!("{dir}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n"
            ),
        );
        write(
            self.root(),
            &format!("{dir}/src/lib.rs"),
            "#![forbid(unsafe_code)]\n",
        );
    }

    /// Adds a dependency under `key`, with whatever else its table says.
    fn depend(&self, crate_dir: &str, key: &str, package: &str, rest: &str) {
        let up = "../".repeat(crate_dir.split('/').count());
        let target = self.crate_named(package);
        let path = format!(
            "{up}{}",
            target.strip_prefix(self.root()).unwrap().display()
        );
        let line = format!("{key} = {{ path = \"{path}\"{rest} }}\n");
        self.edit(&format!("{crate_dir}/Cargo.toml"), |text| {
            let mut kept: String = text
                .lines()
                .filter(|one| !one.starts_with(&format!("{key} = {{")))
                .map(|one| format!("{one}\n"))
                .collect();
            if !kept.contains("[dependencies]\n") {
                kept.push_str("\n[dependencies]\n");
            }
            kept.replacen("[dependencies]\n", &format!("[dependencies]\n{line}"), 1)
        });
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

    fn refuses(&self, id: &str) -> bool {
        self.check()
            .iter()
            .any(|one| one.starts_with(&format!("[{id}]")))
    }
}

#[test]
fn the_fixture_as_it_stands_is_allowed() {
    assert_eq!(Fixture::new(POLICY).check(), Vec::<String>::new());
}

#[test]
fn every_crate_rule_refuses_its_own_probe() {
    let mut silent = Vec::new();
    for (id, crate_dir, dependency) in CRATE_PROBES {
        let fixture = Fixture::new(POLICY);
        fixture.depend(crate_dir, dependency, dependency, "");
        if !fixture.refuses(id) {
            silent.push(id);
        }
    }
    assert_eq!(silent, Vec::<&str>::new());
}

/// A check's id, and its probe.
type CheckProbe = (&'static str, fn(&Fixture));

#[test]
fn every_crate_check_refuses_its_own_probe() {
    let probes: [CheckProbe; 6] = [
        ("workspace-forbids-unsafe", |one| {
            write(
                one.root(),
                "Cargo.toml",
                "[workspace]\nresolver = \"3\"\nmembers = [\"xtask\"]\n",
            );
        }),
        ("crate-kind-declared", |one| {
            one.plant_crate("crates/modules/todos/zz_extra", "zz-probe");
        }),
        ("workspace-member", |one| {
            one.plant_crate("crates/zz_stray", "zz-probe");
        }),
        ("no-renamed-workspace-deps", |one| {
            one.depend(
                APPLICATION,
                "todos_domain_alias",
                "todos-domain",
                ", package = \"todos-domain\"",
            );
        }),
        ("lints-workspace", |one| {
            one.edit("crates/kernel/Cargo.toml", |text| {
                text.replace("[lints]\nworkspace = true\n", "")
            });
        }),
        ("forbid-unsafe-code", |one| {
            write(
                one.root(),
                "crates/kernel/src/lib.rs",
                "pub fn probe() {}\n",
            );
        }),
    ];
    for (id, plant) in probes {
        let fixture = Fixture::new(POLICY);
        plant(&fixture);
        assert!(fixture.refuses(id), "{id}");
    }
}

const FEATURES: &str = "domain-kernel-without-application";

#[test]
fn the_crate_feature_rule_refuses_its_own_probe() {
    let fixture = Fixture::new(POLICY);
    fixture.depend(DOMAIN, "kernel", "kernel", ", features = [\"application\"]");
    assert!(fixture.refuses(FEATURES));
}

#[test]
fn the_feature_table_cases_answer_as_in_omni() {
    let fixture = Fixture::new(POLICY);
    fixture.edit("crates/kernel/Cargo.toml", |text| {
        text.replace(
            "[features]\n",
            "[features]\ndefault = [\"full\"]\nfull = [\"application\"]\n",
        )
    });
    assert!(fixture.refuses(FEATURES));

    let fixture = Fixture::new(POLICY);
    fixture.depend(
        APPLICATION,
        "kernel",
        "kernel",
        ", features = [\"application\"]",
    );
    assert_eq!(fixture.check(), Vec::<String>::new());
}

#[test]
fn the_dependency_table_cases_answer_as_in_omni() {
    let refused = [
        ("module-infrastructure", INFRASTRUCTURE, "deadpool"),
        ("module-domain", DOMAIN, "axum"),
        ("module-application", APPLICATION, "reqwest"),
        ("module-infrastructure", INFRASTRUCTURE, "reqwest"),
        ("platform-infra", "crates/platform-infra", "openssl"),
        ("module-application", APPLICATION, "user-exports"),
        ("module-domain", DOMAIN, "omni-unit-of-work"),
    ];
    for (id, crate_dir, dependency) in refused {
        let fixture = Fixture::new(POLICY);
        fixture.depend(crate_dir, dependency, dependency, "");
        assert!(fixture.refuses(id), "{id} takes {dependency}");
    }
    let fixture = Fixture::new(POLICY);
    fixture.depend(INFRASTRUCTURE, "platform-infra", "platform-infra", "");
    assert_eq!(fixture.check(), Vec::<String>::new());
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
        fixture.depend("crates/database", name, name, "");
    }
    assert_eq!(fixture.check(), Vec::<String>::new());
    fixture.edit("crates/database/Cargo.toml", |text| {
        text.lines()
            .filter(|one| !one.starts_with("time = "))
            .map(|one| format!("{one}\n"))
            .collect()
    });
    assert_eq!(
        fixture.check(),
        [
            "[allowlist-slack] Delete the entry. (crates-database: external \"time\", which no crate uses)"
        ]
    );
}
