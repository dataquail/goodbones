//! `test` over a repository on disk, under a TypeScript scope and under a Rust one. None of the
//! source files the expectations name exists.

use std::path::Path;

use crate::domain::CliFailure;
use crate::tests::{invoke, write};

fn test(root: &Path, argv: &[&str]) -> (Result<(), CliFailure>, String) {
    let argv: Vec<&str> = std::iter::once("test")
        .chain(argv.iter().copied())
        .collect();
    let (result, terminal, _) = invoke(root, &argv, &[], true);
    (result, terminal.stdout.take())
}

fn repository(manifest: &str, expectations: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "architecture.yaml", manifest);
    write(dir.path(), "architecture.test.yaml", expectations);
    dir
}

const TYPESCRIPT: &str = r#"
resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
deny:
  - { match: "**/node_modules/effect/dist/rpc/**", message: No rpc. }
exports:
  - name: no-barrel
    message: Take the module.
    module: "**/node_modules/effect/dist/index.js"
    symbols: [Effect]
graph:
  reach: [{ name: domain-reaches-no-infra, message: Reached., from: "src/domain/**", to: "src/infra/**" }]
tree:
  "src/domain/":
    layout: open
    imports: { message: Not on the list., allow: ["src/domain/**"], external: [effect] }
    children: {}
"#;

const TYPESCRIPT_EXPECTATIONS: &str = r#"
imports:
  - { name: a domain naming infra, from: src/domain/a.ts, to: src/infra/x.ts, expect: refused, by: src-domain/imports }
  - { name: a domain naming effect, from: src/domain/a.ts, to: { external: effect }, expect: allowed }
  - { name: a domain naming rpc, from: src/domain/a.ts, to: { external: effect, path: dist/rpc/Rpc.js }, expect: refused, by: repo/deny-0 }
  - { name: Effect off the barrel, from: src/a.svelte, to: { external: effect, path: dist/index.js }, symbol: Effect, expect: refused, by: no-barrel }
  - { name: a domain naming crypto, from: src/domain/a.ts, to: { builtin: "node:crypto" }, expect: refused }
graph:
  - name: a domain reaching infra
    edges: { src/domain/a.ts: [src/app/b.ts], src/app/b.ts: [src/infra/x.ts] }
    expect: refused
    by: domain-reaches-no-infra
"#;

const RUST: &str = r#"
resolve:
  scopes: [{ files: "", language: rust }]
exports:
  - { name: no-fs, message: Take the port., module: std, symbols: [fs], except: ["src/infra/**"] }
graph:
  reach: [{ name: domain-reaches-no-infra, message: Reached., from: "src/domain/**", to: "src/infra/**" }]
tree:
  "src/domain/":
    layout: open
    imports: { message: Not on the list., allow: ["src/domain/**", std], external: [serde_json] }
    children: {}
"#;

const RUST_EXPECTATIONS: &str = r"
imports:
  - { name: a domain naming infra, from: src/domain/a.rs, to: src/infra/x.rs, expect: refused, by: src-domain/imports }
  - { name: a domain naming serde_json, from: src/domain/a.rs, to: { external: serde_json }, expect: allowed }
  - { name: a domain naming syn, from: src/domain/a.rs, to: { external: syn }, expect: refused }
  - { name: a domain naming fs, from: src/domain/a.rs, to: { builtin: std }, symbol: fs, expect: refused, by: no-fs }
  - { name: an adapter naming fs, from: src/infra/x.rs, to: { builtin: std }, symbol: fs, expect: allowed }
graph:
  - name: a domain reaching infra
    edges: { src/domain/a.rs: [src/app/b.rs], src/app/b.rs: [src/infra/x.rs] }
    expect: refused
    by: domain-reaches-no-infra
";

fn rust_repository(manifest: &str) -> tempfile::TempDir {
    let dir = repository(manifest, RUST_EXPECTATIONS);
    write(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    );
    dir
}

#[test]
fn a_policy_that_says_what_is_expected_passes() {
    let dir = repository(TYPESCRIPT, TYPESCRIPT_EXPECTATIONS);
    let (result, printed) = test(dir.path(), &[]);
    assert_eq!(printed, "6 expectations, 0 failed\n");
    assert_eq!(result, Ok(()));

    let dir = rust_repository(RUST);
    let (result, printed) = test(dir.path(), &[]);
    // Nothing but the restriction it is exempt from is written over the adapter.
    assert_eq!(
        printed,
        "  architecture.test.yaml:7  an adapter naming fs\n      note: allowed, but only because no rule selects the file\n\n6 expectations, 0 failed\n"
    );
    assert_eq!(result, Ok(()));
}

#[test]
fn a_loosened_rule_fails_and_names_the_expectation() {
    let allow = r#"allow: ["src/domain/**""#;
    let loose = r#"allow: ["src/infra/**", "src/domain/**""#;
    for dir in [
        repository(&TYPESCRIPT.replace(allow, loose), TYPESCRIPT_EXPECTATIONS),
        rust_repository(&RUST.replace(allow, loose)),
    ] {
        let (result, printed) = test(dir.path(), &[]);
        assert_eq!(result.unwrap_err().code, 1);
        assert!(
            printed.starts_with(
                "  architecture.test.yaml:3  a domain naming infra\n      expected refused by src-domain/imports; allowed by every rule over the file: "
            ),
            "{printed}"
        );
        assert!(printed.ends_with("6 expectations, 1 failed\n"), "{printed}");
    }
}

#[test]
fn a_refusal_for_another_reason_fails_with_the_rule_that_decided() {
    let stated = "imports:\n  - { name: n, from: src/domain/a.ts, to: src/infra/x.ts, expect: refused, by: gone }\n";
    let dir = repository(TYPESCRIPT, stated);
    let (result, printed) = test(dir.path(), &[]);
    assert!(result.is_err());
    assert_eq!(
        printed,
        "  architecture.test.yaml:2  n\n      expected refused by gone; refused by:\n        [src-domain/imports] Not on the list.\n      the policy has no import rule named gone\n\n1 expectation, 1 failed\n"
    );
}

#[test]
fn json_holds_every_expectation_and_the_rules_that_refused() {
    let dir = repository(TYPESCRIPT, TYPESCRIPT_EXPECTATIONS);
    let (result, printed) = test(dir.path(), &["--json"]);
    assert_eq!(result, Ok(()));
    let read: serde_json::Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(read["files"], serde_json::json!(["architecture.test.yaml"]));
    assert_eq!((&read["total"], &read["failed"]), (&6.into(), &0.into()));
    assert_eq!(
        read["expectations"][0],
        serde_json::json!({
            "file": "architecture.test.yaml",
            "line": 3,
            "family": "imports",
            "name": "a domain naming infra",
            "expected": "refused",
            "by": "src-domain/imports",
            "actual": "refused",
            "holds": true,
            "refusedBy": [{
                "ruleName": "src-domain/imports",
                "kind": "import",
                "message": "Not on the list.",
                "subject": "src/infra/x.ts",
            }],
            "selectedBy": ["repo/deny-0", "src-domain/imports"],
        })
    );
    let shape = &read["expectations"][5];
    assert_eq!(shape["family"], "graph");
    assert_eq!(shape["selectedBy"], serde_json::Value::Null);
    assert_eq!(shape["refusedBy"][0]["ruleName"], "domain-reaches-no-infra");
}

#[test]
fn files_are_named_or_the_one_beside_the_manifest() {
    let dir = repository(TYPESCRIPT, TYPESCRIPT_EXPECTATIONS);
    write(
        dir.path(),
        "more/web.json",
        r#"{ "graph": [{ "name": "n", "files": ["src/a.ts"], "expect": "allowed" }] }"#,
    );
    let (result, printed) = test(dir.path(), &["architecture.test.yaml", "more/web.json"]);
    assert_eq!(result, Ok(()));
    assert_eq!(printed, "7 expectations, 0 failed\n");

    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "architecture.yaml", TYPESCRIPT);
    let (result, printed) = test(dir.path(), &[]);
    assert_eq!(printed, "");
    assert!(
        result
            .unwrap_err()
            .message
            .starts_with("there is no architecture.test.yaml.")
    );
}

#[test]
fn what_cannot_be_tested_fails_and_prints_nothing() {
    for (argv, text, said) in [
        (&[][..], "# nothing yet\n", "tests nothing"),
        (
            &[],
            "imports:\n  - { name: n, form: a }\n",
            "architecture.test.yaml:2:16  imports[0].form: Unexpected key",
        ),
        (&["gone.yaml"], TYPESCRIPT_EXPECTATIONS, "ENOENT"),
        (
            &["--jsn"],
            TYPESCRIPT_EXPECTATIONS,
            "test does not take --jsn",
        ),
    ] {
        let dir = repository(TYPESCRIPT, text);
        let (result, printed) = test(dir.path(), argv);
        let failure = result.unwrap_err();
        assert!(failure.message.contains(said), "{}", failure.message);
        assert_eq!((failure.code, printed.as_str()), (1, ""));
    }
}
