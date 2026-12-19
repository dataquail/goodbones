//! The two families the core does not own, in one manifest: each verb answers for both.

use serde_json::Value;

use crate::tests::{invoke, write};

/// Held to the JSON Schema an editor reads by `crates/goodbones-cargo/tests/schema.rs`.
const POLICY: &str = include_str!("../tests/fixtures/cargo-and-campaigns.yaml");

fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "architecture.yaml", POLICY);
    write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    write(
        root,
        "crates/a/Cargo.toml",
        "[package]\nname = \"a\"\n\n[dependencies]\ntokio = \"1\"\n",
    );
    write(root, "crates/a/src/lib.rs", "pub fn a() { todo!() }\n");
    dir
}

#[test]
fn check_conformance_and_baseline_answer_for_both_families() {
    let dir = repository();
    let root = dir.path();
    let json = |verb: &str| -> (bool, Value) {
        let (result, terminal, _) = invoke(root, &[verb, "crates", "--json"], &[], false);
        let said = serde_json::from_str(&terminal.stdout.borrow()).unwrap();
        (result.is_ok(), said)
    };
    let kinds = |report: &Value| -> Vec<(String, Value)> {
        report["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                (
                    one["kind"].as_str().unwrap().to_owned(),
                    one["baselined"].clone(),
                )
            })
            .collect()
    };
    let (cargo, campaign) = ("cargo".to_owned(), "campaign".to_owned());

    let (ok, report) = json("check");
    assert!(!ok);
    assert_eq!(
        kinds(&report),
        [
            (cargo.clone(), Value::Bool(false)),
            (campaign.clone(), Value::Bool(false))
        ]
    );
    assert_eq!(report["campaigns"][0]["count"], 1);

    let (ok, snapshot) = json("conformance");
    assert!(ok);
    assert_eq!(kinds(&snapshot).len(), 2);
    assert_eq!(snapshot["campaigns"][0]["sectors"][0]["name"], "crates/a");

    // The baseline carries the manifest's finding; a campaign's hit is a ledger's to carry.
    assert_eq!(invoke(root, &["baseline", "crates"], &[], false).0, Ok(()));
    let baseline = std::fs::read_to_string(root.join(".architecture-baseline.json")).unwrap();
    assert!(baseline.contains("cargo|"), "{baseline}");
    assert!(!baseline.contains("campaign|"), "{baseline}");
    let (ok, report) = json("check");
    assert!(!ok);
    assert_eq!(
        kinds(&report),
        [(cargo, Value::Bool(true)), (campaign, Value::Bool(false))]
    );

    write(root, "crates/a/src/lib.rs", "pub fn a() {}\n");
    assert!(json("check").0);
}

#[test]
fn explain_answers_for_both_families() {
    let dir = repository();
    let explain = |file: &str| {
        let (result, terminal, _) = invoke(dir.path(), &["explain", file, "crates"], &[], false);
        assert_eq!(result, Ok(()));
        terminal.stdout.take()
    };
    // A `Cargo.toml` is in the campaign's scope, though no pack walks it.
    let manifest = explain("crates/a/Cargo.toml");
    let campaigns = manifest.find("  campaigns:").unwrap();
    let cargo = manifest.find("  as a Cargo.toml (cargo):").unwrap();
    assert!(campaigns < cargo, "{manifest}");
    assert!(manifest.contains("(file; no hit)"), "{manifest}");
    assert!(manifest.contains("external: serde"), "{manifest}");

    let source = explain("crates/a/src/lib.rs");
    assert!(
        source.contains("Nothing is left to do. (file; fires here)"),
        "{source}"
    );
    assert!(!source.contains("(cargo)"), "{source}");
}
