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
    assert_eq!(printed, "6 expectations, 0 failed\n");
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
                "  architecture.test.yaml:3  a domain naming infra\n      expected refused by src-domain/imports; allowed by every rule asked: "
            ),
            "{printed}"
        );
        assert!(printed.ends_with("6 expectations, 1 failed\n"), "{printed}");
    }
}

#[test]
fn a_file_git_ignores_is_asked_about_only_where_check_would_read_it() {
    let asked = |file: &str| {
        let stated = format!(
            "imports: [{{ name: n, from: src/domain/{file}, to: src/infra/x.ts, expect: refused }}]\n"
        );
        let dir = repository(TYPESCRIPT, &stated);
        write(dir.path(), ".gitignore", "built.*\n");
        test(dir.path(), &[]).0
    };
    assert_eq!(asked("written.js"), Ok(()));
    assert_eq!(asked("built.ts"), Ok(()));
    let refused = asked("built.js").unwrap_err();
    assert_eq!(refused.code, 1);
    assert!(
        refused
            .message
            .contains("a `.gitignore` leaves src/domain/built.js out"),
        "{}",
        refused.message
    );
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
            "vacuous": false,
        })
    );
    let shape = &read["expectations"][5];
    assert_eq!(shape["family"], "graph");
    assert_eq!(
        shape["selectedBy"],
        serde_json::json!(["domain-reaches-no-infra"])
    );
    assert_eq!(shape["refusedBy"][0]["ruleName"], "domain-reaches-no-infra");
}

#[test]
fn files_are_named_or_the_one_beside_the_manifest() {
    let dir = repository(TYPESCRIPT, TYPESCRIPT_EXPECTATIONS);
    write(
        dir.path(),
        "more/web.json",
        r#"{ "graph": [{ "name": "n", "edges": { "src/infra/x.ts": ["src/domain/a.ts"] }, "expect": "allowed" }] }"#,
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

/// Each of these is `refused` or `allowed` by the rules as a file of that name, while the import
/// that was meant is not.
#[test]
fn a_target_no_import_has_is_refused_with_the_one_that_was_meant() {
    let refused = |dir: &tempfile::TempDir, from: &str, to: &str, said: &str| {
        let text =
            format!("imports:\n  - {{ name: n, from: {from}, to: {to}, expect: refused }}\n");
        write(dir.path(), "architecture.test.yaml", &text);
        let (result, printed) = test(dir.path(), &[]);
        let failure = result.unwrap_err();
        assert!(failure.message.contains(said), "{to}: {}", failure.message);
        assert_eq!(printed, "");
    };
    let aliased = |manifest: &str| format!("aliases: {{ \"@\": src }}\n{manifest}");

    let dir = repository(&aliased(TYPESCRIPT), "");
    write(dir.path(), "tsconfig.json", "{}");
    for (to, said) in [
        ("effect", r#"`{ external: "effect" }`"#),
        ("\"@/infra/x.ts\"", "Write src/infra/x.ts."),
        ("{ external: crypto }", r#"`{ builtin: "node:crypto" }`"#),
        ("{ builtin: \"node:cyrpto\" }", "Node has no builtin module"),
    ] {
        refused(&dir, "src/domain/a.ts", to, said);
    }

    let dir = rust_repository(&aliased(RUST));
    write(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.0.0\"\n[workspace]\nmembers = [\"my-b\"]\n[dependencies]\nmy-b = { path = \"my-b\" }\nproc-macro2 = \"1\"\n",
    );
    write(dir.path(), "src/lib.rs", "");
    write(
        dir.path(),
        "my-b/Cargo.toml",
        "[package]\nname = \"my-b\"\nversion = \"0.0.0\"\n",
    );
    write(dir.path(), "my-b/src/lib.rs", "");
    for (to, said) in [
        ("serde_json", r#"`{ external: "serde_json" }`"#),
        ("\"@/infra/x.rs\"", "Write src/infra/x.rs."),
        ("{ external: my-b }", "`to: my-b/src/lib.rs`"),
        ("{ external: proc_macro2 }", "`{ external: proc-macro2 }`"),
        ("{ builtin: sdt }", "is no crate the compiler ships"),
    ] {
        refused(&dir, "src/domain/a.rs", to, said);
    }
}

#[test]
fn an_allowed_that_no_rule_had_a_say_in_fails() {
    for (dir, extension) in [
        (repository(TYPESCRIPT, ""), "ts"),
        (rust_repository(RUST), "rs"),
    ] {
        let text = format!(
            "imports:\n  - {{ name: a, from: src/domian/a.{extension}, to: src/infra/x.{extension}, expect: allowed }}\ngraph:\n  - {{ name: b, edges: {{ src/domian/a.{extension}: [src/infra/x.{extension}] }}, expect: allowed }}\n"
        );
        write(dir.path(), "architecture.test.yaml", &text);
        let (result, printed) = test(dir.path(), &[]);
        assert!(result.is_err());
        assert_eq!(
            printed,
            "  architecture.test.yaml:2  a\n      expected allowed; allowed, but only because no rule names the importing file, or makes an exception of it for this target. Is its path right?\n  architecture.test.yaml:4  b\n      expected allowed; allowed, but only because no graph rule was asked about it. Are the paths right? An orphans rule is asked only about the files under `files`.\n\n2 expectations, 2 failed\n"
        );
        let (_, printed) = test(dir.path(), &["--json"]);
        let read: serde_json::Value = serde_json::from_str(&printed).unwrap();
        for one in read["expectations"].as_array().unwrap() {
            assert_eq!(
                (&one["vacuous"], &one["holds"]),
                (&true.into(), &false.into())
            );
        }
    }
}

/// `use std::*` and a default import, by the symbol alone.
#[test]
fn a_symbol_is_judged_as_the_import_that_takes_it() {
    let glob = "  - { name: no-glob, message: Name it., module: std, kinds: [namespace] }\ngraph:";
    let dir = rust_repository(&RUST.replace("graph:", glob));
    let text = "imports:\n  - { name: n, from: src/domain/a.rs, to: { builtin: std }, symbol: \"*\", expect: refused, by: no-glob }\n  - { name: n, from: src/domain/a.rs, to: src/domain/b.rs, symbol: default, expect: allowed }\n";
    write(dir.path(), "architecture.test.yaml", text);
    assert_eq!(test(dir.path(), &[]).0, Ok(()));

    let default = "  - { name: no-default, message: Name it., module: src/domain/**, kinds: [default] }\ngraph:";
    let text = "imports:\n  - { name: n, from: src/domain/a.ts, to: src/domain/b.ts, symbol: default, expect: refused, by: no-default }\n";
    let dir = repository(&TYPESCRIPT.replace("graph:", default), text);
    assert_eq!(test(dir.path(), &[]).0, Ok(()));
}

/// The policy speaks of each of these, and an import or a shape beside it that it does not speak
/// of fails.
#[test]
fn an_allowed_the_policy_speaks_of_holds() {
    let more = r#"tree:
  "src/free/": { layout: open, imports: { unrestricted: true }, children: {} }
  "src/tools/":
    layout: open
    importedBy: { message: Tools are the scripts'., allow: ["src/scripts/**"] }
    children: {}
"#;
    let cycles =
        "graph:\n  cycles: [{ name: no-cycles, message: A cycle., within: \"src/app/**\" }]\n";
    let with = |manifest: &str| {
        manifest
            .replace("tree:\n", more)
            .replace("graph:\n", cycles)
    };
    for (dir, extension) in [
        (repository(&with(TYPESCRIPT), ""), "ts"),
        (rust_repository(&with(RUST)), "rs"),
    ] {
        let judged = |free: &str, script_to: &str, app: &str| {
            let text = r"
imports:
  - { name: root, from: src/FREE/main.EXT, to: src/infra/x.EXT, expect: allowed }
  - { name: script, from: src/scripts/a.EXT, to: src/SCRIPT_TO/x.EXT, expect: allowed }
graph:
  - name: diamond
    edges: { src/APP/a.EXT: [src/APP/b.EXT, src/APP/c.EXT], src/APP/b.EXT: [src/APP/d.EXT], src/APP/c.EXT: [src/APP/d.EXT] }
    expect: allowed
"
            .replace("FREE", free)
            .replace("SCRIPT_TO", script_to)
            .replace("APP", app)
            .replace("EXT", extension);
            write(dir.path(), "architecture.test.yaml", &text);
            test(dir.path(), &[]).1
        };
        assert_eq!(judged("free", "tools", "app"), "3 expectations, 0 failed\n");
        let printed = judged("fre", "other", "ap");
        assert!(printed.ends_with("3 expectations, 3 failed\n"), "{printed}");
    }
}

#[test]
fn a_target_written_as_its_import_is_refused_with_the_file_it_resolves_to() {
    let text = "imports:\n  - { name: n, from: src/domain/a.ts, to: src/infra/x.js, expect: refused, by: src-domain/imports }\n";
    let dir = repository(TYPESCRIPT, text);
    write(dir.path(), "tsconfig.json", "{}");
    // Nothing says what an import of it resolves to until the file is there.
    assert_eq!(test(dir.path(), &[]).0, Ok(()));
    write(dir.path(), "src/infra/x.ts", "export const x = 1;\n");
    let failure = test(dir.path(), &[]).0.unwrap_err();
    assert!(
        failure.message.contains("Write `to: src/infra/x.ts`"),
        "{}",
        failure.message
    );
}

#[test]
fn a_path_from_the_importing_file_is_refused_as_one() {
    for (dir, extension) in [
        (repository(TYPESCRIPT, ""), "ts"),
        (rust_repository(RUST), "rs"),
    ] {
        let text = format!(
            "imports:\n  - {{ name: n, from: src/domain/a.{extension}, to: ../infra/x.{extension}, expect: refused }}\n"
        );
        write(dir.path(), "architecture.test.yaml", &text);
        let failure = test(dir.path(), &[]).0.unwrap_err();
        let said = "paths are from the repository root, not from `from`";
        assert!(failure.message.contains(said), "{}", failure.message);
    }
}
