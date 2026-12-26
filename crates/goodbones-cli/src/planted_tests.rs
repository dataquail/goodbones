//! `test` over planted source: what it finds is what `check` would, were the files written, and
//! none of them is.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};

use crate::tests::{invoke, write};

const TYPESCRIPT: &str = r#"
resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
aliases: { "@app": packages/app }
graph:
  cycles: [{ name: no-cycles, message: These import each other., within: "packages/**" }]
  orphans: [{ name: no-orphans, message: Nobody imports it., within: "packages/lib/**", entry: ["packages/lib/src/index.ts"] }]
exports:
  - { name: no-secret, message: Not this name., module: "packages/lib/**", symbols: [secret], except: ["packages/app/src/root.ts"] }
tree:
  "packages/{name}/src/":
    layout: open
    imports: { message: Not on the list., allow: ["packages/{name}/src/**", "packages/lib/src/**"], external: [effect] }
    members: [{ id: no-eval, message: No eval., subject: calls, match: "eval*" }]
    children:
      "*.view.ts": { requires: ["{base}.test.ts"], message: A view owes its test. }
      "{concept}.port.ts":
        surface: [{ id: one-export, message: A port exports once., count: { max: 1 } }]
campaigns:
  tidy:
    why: They are old.
    how: Rename them.
    scope: ["packages/**"]
    objectives:
      renamed:
        holdout: match
        match: { syntax: { pattern: throw $X } }
        probes: { fires: [{ path: packages/app/src/a.ts, source: "throw 1;" }] }
"#;

/// Two packages, the second reached through a link in `node_modules`, as pnpm lays one out.
fn typescript_repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (file, text) in [
        ("architecture.yaml", TYPESCRIPT),
        (
            "tsconfig.json",
            "{ \"compilerOptions\": { \"module\": \"nodenext\" } }\n",
        ),
        (
            "packages/app/package.json",
            "{ \"name\": \"app\", \"type\": \"module\" }\n",
        ),
        (
            "packages/app/src/a.ts",
            "import { b } from \"./b.js\";\nexport const a = b;\n",
        ),
        ("packages/app/src/b.ts", "export const b = 1;\n"),
        ("packages/app/src/c.view.ts", "export const c = 1;\n"),
        ("packages/app/src/c.view.test.ts", "export {};\n"),
        (
            "packages/lib/package.json",
            "{ \"name\": \"lib\", \"type\": \"module\", \"exports\": { \"./*\": \"./src/*.ts\" } }\n",
        ),
        ("packages/lib/src/index.ts", "export const lib = 1;\n"),
        (
            "node_modules/effect/package.json",
            "{ \"name\": \"effect\", \"main\": \"index.js\" }\n",
        ),
        ("node_modules/effect/index.js", "module.exports = {};\n"),
    ] {
        write(root, file, text);
    }
    std::os::unix::fs::symlink("../packages/lib", root.join("node_modules/lib")).unwrap();
    dir
}

const RUST: &str = r#"
resolve:
  scopes: [{ files: "", language: rust }]
cargo:
  checks:
    lints: { message: The workspace's lints. }
  slack: { message: Delete the grant. }
tree:
  "crates/{name}/":
    layout: open
    cargo: { message: Not on its list., workspace: [base], external: [serde] }
    children:
      "src/":
        layout: open
        imports: { message: Not on the list., allow: ["crates/{name}/src/**", std], external: [serde] }
        members: [{ id: no-panics, message: No panics., subject: calls, match: unwrap, probe: { source: "fn f() { a.unwrap() }", name: unwrap } }]
"#;

fn rust_repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "architecture.yaml", RUST);
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    for (name, dependencies) in [
        ("base", "serde = \"1\"\n"),
        ("app", "base = { path = \"../base\" }\nserde = \"1\"\n"),
    ] {
        write(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n\n[dependencies]\n{dependencies}"
            ),
        );
        write(
            root,
            &format!("crates/{name}/src/lib.rs"),
            "pub fn f() {}\n",
        );
    }
    dir
}

fn printed(root: &Path, argv: &[&str]) -> (bool, String) {
    let (result, terminal, _) = invoke(root, argv, &[], true);
    let said = result
        .as_ref()
        .err()
        .map_or("", |error| error.message.as_str());
    let printed = terminal.stdout.take();
    let is_refused = printed.is_empty();
    (
        result.is_ok(),
        if is_refused { said.to_owned() } else { printed },
    )
}

fn expect(root: &Path, expectations: &Value) {
    write(root, "architecture.test.yaml", &expectations.to_string());
}

fn rows(root: &Path, expectations: &Value) -> Vec<Value> {
    expect(root, expectations);
    let (_, said) = printed(root, &["test", "--json"]);
    let read: Value = serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said}"));
    read["expectations"].as_array().unwrap().clone()
}

type Finding = (String, String, String);

fn finding(one: &Value) -> Finding {
    let text = |key: &str| one[key].as_str().unwrap_or_default().to_owned();
    (text("ruleName"), text("file"), text("subject"))
}

fn checked(root: &Path) -> BTreeSet<Finding> {
    let (_, said) = printed(root, &["check", ".", "--json"]);
    let read: Value = serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said}"));
    let violations = read["violations"].as_array().unwrap();
    violations.iter().map(finding).collect()
}

/// The files of a tree, each with its text, but for those of the test itself.
fn on_disk(root: &Path) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_symlink() || path.ends_with("architecture.test.yaml") {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
            } else {
                let text = std::fs::read_to_string(&path).unwrap();
                out.insert((path.to_string_lossy().into_owned(), text));
            }
        }
    }
    out
}

fn write_out(root: &Path, plant: &Value) {
    for one in plant.as_array().unwrap() {
        let text = |key: &str| one[key].as_str().map(ToOwned::to_owned);
        let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        let with = text("text").unwrap_or_default();
        if let Some(file) = text("write") {
            write(root, &file, &with);
        } else if let Some(file) = text("append") {
            write(root, &file, &(read(&file) + &with));
        } else if let Some(file) = text("replace") {
            write(
                root,
                &file,
                &read(&file).replacen(&with, &text("with").unwrap(), 1),
            );
        } else if let Some(file) = text("remove") {
            std::fs::remove_file(root.join(file)).unwrap();
        }
    }
}

/// Each plant, judged in memory and then written over a tree of its own and checked there.
fn agrees(repository: fn() -> tempfile::TempDir, rule: &str, plants: &[(Value, &[&str])]) {
    let dir = repository();
    let before = on_disk(dir.path());
    let had = checked(dir.path());
    let entries: Vec<Value> = plants
        .iter()
        .map(|(plant, _)| json!({ "name": "n", "plant": plant, "refused": [rule] }))
        .collect();
    let judged = rows(dir.path(), &json!({ "plants": entries }));
    assert_eq!(judged.len(), plants.len());
    for (row, (plant, reports)) in judged.iter().zip(plants) {
        assert_eq!(row["planted"]["failure"], Value::Null, "{row}");
        let own = row["refusedBy"].as_array().unwrap().iter();
        let others = row["planted"]["alsoRefusedBy"].as_array().unwrap().iter();
        let found: BTreeSet<Finding> = own.chain(others).map(finding).collect();

        let written = repository();
        write_out(written.path(), plant);
        let expected: BTreeSet<Finding> = &checked(written.path()) - &had;
        assert_eq!(found, expected, "{plant}");
        let names: BTreeSet<&str> = found.iter().map(|(name, _, _)| name.as_str()).collect();
        assert_eq!(names, reports.iter().copied().collect(), "{plant}");
    }
    assert_eq!(on_disk(dir.path()), before);
}

#[test]
fn a_typescript_plant_is_judged_as_the_same_files_on_disk_are() {
    let a = "packages/app/src/a.ts";
    let imports = "packages-name-src/imports";
    agrees(
        typescript_repository,
        "no-eval",
        &[
            (
                json!([{ "append": a, "text": "eval(\"1\");\n" }]),
                &["no-eval"],
            ),
            // An import of a file that is planted too, by its path and through the link.
            (
                json!([
                    { "write": "packages/lib/src/x.ts", "text": "export const secret = 1;\n" },
                    { "append": a, "text": "import { secret } from \"lib/x\";\nexport { secret };\n" }
                ]),
                &["no-secret"],
            ),
            (
                json!([
                    { "write": "packages/app/other/z.ts", "text": "export const z = 1;\n" },
                    { "append": a, "text": "import { z } from \"../other/z.js\";\nexport { z };\n" }
                ]),
                &[imports],
            ),
            (
                json!([{ "replace": "packages/app/src/b.ts", "text": "export", "with": "import \"./a.js\";\nexport" }]),
                &["no-cycles"],
            ),
            (
                json!([{ "write": "packages/lib/src/alone.ts", "text": "export {};\n" }]),
                &["no-orphans"],
            ),
            (
                json!([{ "remove": "packages/app/src/c.view.test.ts" }]),
                &["packages-name-src/*.view.ts/requires"],
            ),
            (
                json!([{ "write": "packages/app/src/x.port.ts", "text": "export const a = 1;\nexport const b = 1;\n" }]),
                &["one-export"],
            ),
            // A dependency that is not installed, planted with the import of it.
            (
                json!([
                    { "write": "node_modules/lodash/package.json", "text": "{ \"name\": \"lodash\", \"main\": \"m.js\" }" },
                    { "write": "node_modules/lodash/m.js", "text": "" },
                    { "append": a, "text": "import \"lodash\";\n" }
                ]),
                &[imports],
            ),
            (
                json!([{ "append": a, "text": "import \"effect\";\n" }]),
                &[],
            ),
        ],
    );
}

#[test]
fn a_rust_plant_is_judged_as_the_same_files_on_disk_are() {
    let lib = "crates/app/src/lib.rs";
    let manifest = "crates/app/Cargo.toml";
    let imports = "crates-name/src/imports";
    let cargo = "crates-name/cargo";
    agrees(
        rust_repository,
        "no-panics",
        &[
            (
                json!([{ "append": lib, "text": "fn g() { None::<u8>.unwrap(); }\n" }]),
                &["no-panics"],
            ),
            // A module that is planted, and a crate with its manifest.
            (
                json!([
                    { "append": lib, "text": "mod inner;\nuse crate::inner::deep::T;\n" },
                    { "write": "crates/app/src/inner/mod.rs", "text": "pub mod deep;\n" },
                    { "write": "crates/app/src/inner/deep.rs", "text": "pub struct T;\npub fn t() { x.unwrap() }\n" }
                ]),
                &["no-panics"],
            ),
            (
                json!([{ "append": lib, "text": "use base::f as _;\n" }]),
                &[imports],
            ),
            (
                json!([
                    { "write": "crates/new/Cargo.toml", "text": "[package]\nname = \"new\"\nversion = \"0.0.0\"\nedition = \"2024\"\n" },
                    { "write": "crates/new/src/lib.rs", "text": "" },
                    { "replace": manifest, "text": "[dependencies]\n", "with": "[dependencies]\nnew = { path = \"../new\" }\n" }
                ]),
                &[cargo, "cargo/lints"],
            ),
            (
                json!([
                    { "replace": manifest, "text": "serde = \"1\"\n", "with": "" },
                    { "replace": "crates/base/Cargo.toml", "text": "serde = \"1\"\n", "with": "" }
                ]),
                &["cargo/slack"],
            ),
            (
                json!([{ "append": lib, "text": "use serde::Serialize as _;\n" }]),
                &[],
            ),
        ],
    );
}

fn verdicts(rows: &[Value]) -> Vec<(bool, bool)> {
    let flag = |one: &Value, key: &str| one[key].as_bool().unwrap();
    rows.iter()
        .map(|one| (flag(one, "holds"), flag(one, "vacuous")))
        .collect()
}

#[test]
fn an_allowed_that_proves_nothing_fails() {
    let dir = rust_repository();
    let lib = "crates/app/src/lib.rs";
    let entry =
        |plant: Value, allowed: &[&str]| json!({ "name": "n", "plant": plant, "allowed": allowed });
    let of = |entries: &[Value]| verdicts(&rows(dir.path(), &json!({ "plants": entries })));
    let (yes, no, vacuous) = ((true, false), (false, false), (false, true));
    assert_eq!(
        of(&[
            entry(
                json!([{ "append": lib, "text": "fn g() {}\n" }]),
                &["no-panics", "crates-name/cargo"]
            ),
            entry(
                json!([{ "write": "crate/app/src/lib.rs", "text": "" }]),
                &["no-panics"]
            ),
            entry(
                json!([{ "write": "crates/app/dist/x.rs", "text": "" }]),
                &["no-panics"]
            ),
            entry(
                json!([{ "append": "crates/app/Cargo.toml", "text": "\n" }]),
                &["crates-name/cargo", "cargo/slack", "no-panics"]
            ),
            // Nobody is asked about an import that was not read.
            entry(
                json!([{ "append": lib, "text": "use nowhere::T;\n" }]),
                &["crates-name/src/imports"]
            ),
            entry(
                json!([{ "append": lib, "text": "mod gone;\n" }]),
                &["crates-name/src/imports"]
            ),
            entry(
                json!([{ "append": lib, "text": "macro_rules! m { () => {} }\n" }]),
                &["crates-name/src/imports"]
            ),
            // A tree as it is.
            entry(json!([]), &["no-panics", "cargo/slack", "cargo/lints"]),
        ]),
        [
            yes, vacuous, vacuous, vacuous, yes, yes, vacuous, no, no, yes, yes, yes, yes
        ]
    );
    let dir = typescript_repository();
    let a = "packages/app/src/a.ts";
    let read = rows(
        dir.path(),
        &json!({ "plants": [
            entry(json!([{ "append": a, "text": "import \"nowhere\";\n" }]), &["no-eval"]),
        ] }),
    );
    assert_eq!(verdicts(&read), [no]);
    assert_eq!(read[0]["planted"]["unresolved"][0]["specifier"], "nowhere");
}

#[test]
fn a_plant_that_does_not_parse_or_load_holds_nothing_and_says_why() {
    let dir = rust_repository();
    let entries = json!({ "plants": [
        { "name": "broken", "plant": [{ "append": "crates/app/src/lib.rs", "text": "fn g() { x.unwrap(); }\nfn (" }], "refused": ["no-panics"] },
        { "name": "no crate", "plant": [{ "write": "crates/app/Cargo.toml", "text": "[package" }], "refused": ["cargo/lints"] },
        { "name": "limits", "plant": [{ "append": "crates/app/src/lib.rs", "text": "use nowhere::T;\n" }], "refused": ["no-panics"] },
        { "name": "beside", "plant": [{ "append": "crates/app/src/lib.rs", "text": "use base::f as _;\n" }], "refused": ["no-panics"] },
        { "name": "unwalked", "plant": [{ "write": "crates/app/dist/a.rs", "text": "" }], "allowed": ["no-panics"] },
    ] });
    expect(dir.path(), &entries);
    let (is_ok, said) = printed(dir.path(), &["test"]);
    assert!(!is_ok);
    for one in [
        "broken\n      crates/app/src/lib.rs does not parse, so what is planted proves nothing",
        "the planted tree cannot be judged: the manifest's `cargo` rules cannot judge what they cannot read",
        "limits\n      expected no-panics to refuse; it reports nothing that it does not without the plant",
        "not read: crates/app/src/lib.rs:2:14  `nowhere::T` starts with `nowhere`",
        "other rules refuse it:\n        crates/app/src/lib.rs (crates/base/src/lib.rs)  [crates-name/src/imports]",
        "crates/app/dist/a.rs is asked about by no rule",
        "5 expectations, 5 failed",
    ] {
        assert!(said.contains(one), "{one}\n---\n{said}");
    }
}

#[test]
fn a_tree_is_a_folder_or_nothing_and_its_roots_are_the_ones_stated() {
    let dir = rust_repository();
    let copy = dir.path().join("fixture");
    for (file, text) in on_disk(dir.path()) {
        let file = file
            .split("/crates/")
            .nth(1)
            .map_or("Cargo.toml".to_owned(), |rest| format!("crates/{rest}"));
        if !text.contains("resolve:") {
            write(&copy, &file, &text);
        }
    }
    let panics = json!([{ "append": "crates/app/src/lib.rs", "text": "fn g() { x.unwrap(); }\n" }]);
    let read = rows(
        dir.path(),
        &json!({ "over": "fixture", "roots": ["crates"], "plants": [
            { "name": "a folder", "plant": panics, "refused": ["no-panics"] },
            { "name": "outside of the roots", "roots": ["crates/base"], "plant": panics, "refused": ["no-panics"] },
            { "name": "nothing", "over": "nothing", "plant": [
                { "write": "Cargo.toml", "text": "[workspace]\nmembers = [\"crates/*\"]\n" },
                { "write": "crates/one/Cargo.toml", "text": "[package]\nname = \"one\"\nversion = \"0.0.0\"\nedition = \"2024\"\n" },
                { "write": "crates/one/src/lib.rs", "text": "fn g() { x.unwrap(); }\n" },
            ], "refused": ["no-panics", "cargo/lints"] },
        ] }),
    );
    assert_eq!(
        verdicts(&read),
        [(true, false), (false, true), (true, false), (true, false)],
        "{read:#?}"
    );
    assert_eq!(read[0]["refusedBy"][0]["file"], "crates/app/src/lib.rs");

    let dir = typescript_repository();
    let read = rows(
        dir.path(),
        &json!({ "over": "nothing", "plants": [{ "name": "the repository's packages are not there", "plant": [
            { "write": "tsconfig.json", "text": "{}" },
            { "write": "packages/app/src/a.ts", "text": "import \"effect\";\neval(\"1\");\n" },
        ], "refused": ["no-eval"] }] }),
    );
    assert_eq!(verdicts(&read), [(true, false)]);
    assert_eq!(read[0]["planted"]["unresolved"][0]["specifier"], "effect");
}

#[test]
fn what_cannot_be_planted_is_refused_before_any_pass() {
    let dir = typescript_repository();
    let with = |entry: &Value| {
        expect(dir.path(), &json!({ "plants": [entry] }));
        let (is_ok, said) = printed(dir.path(), &["test"]);
        assert!(!is_ok);
        said
    };
    for (entry, said) in [
        (
            json!({ "name": "n", "refused": ["nobody"] }),
            "the policy has no rule named nobody",
        ),
        (
            json!({ "name": "n", "refused": ["tidy/renamed"] }),
            "tidy is a campaign",
        ),
        (
            json!({ "name": "n", "over": "gone", "refused": ["no-eval"] }),
            "there is no folder gone",
        ),
        (
            json!({ "name": "n", "refused": ["no-eval"], "plant": [{ "write": "@app/src/a.ts", "text": "" }] }),
            "Write packages/app/src/a.ts",
        ),
        (
            json!({ "name": "n", "refused": ["no-eval"], "plant": [{ "write": "node_modules/lib/src/a.ts", "text": "" }] }),
            "\"node_modules/lib\" is a symbolic link",
        ),
    ] {
        let refused = with(&entry);
        assert!(refused.contains(said), "{said}\n---\n{refused}");
    }
}

#[test]
fn an_entry_that_plants_nothing_asks_what_the_tree_says_as_it_is() {
    let dir = rust_repository();
    write(
        dir.path(),
        "crates/app/src/lib.rs",
        "use base::f as _;\nuse nowhere::T;\nfn g() { x.unwrap(); }\n",
    );
    let read = rows(
        dir.path(),
        &json!({ "plants": [
            { "name": "n", "refused": ["no-panics"], "allowed": ["cargo/lints"] },
        ] }),
    );
    assert_eq!(verdicts(&read), [(true, false), (true, false)]);
    expect(
        dir.path(),
        &json!({ "plants": [{ "name": "n", "refused": ["cargo/lints"] }] }),
    );
    // Neither the finding of another rule nor the import nobody could resolve is its concern.
    assert_eq!(
        printed(dir.path(), &["test"]).1,
        "  architecture.test.yaml:1  n\n      expected cargo/lints to refuse; it reports nothing of the tree as it is\n\n1 expectation, 1 failed\n"
    );
}

#[test]
fn a_rule_has_no_say_in_a_planted_file_that_no_pack_reads() {
    let dir = rust_repository();
    let policy = RUST.replace(
        "[{ files: \"\", language: rust }]",
        "[{ files: \"^crates/(alpha|base)/\", language: rust }]",
    );
    write(dir.path(), "architecture.yaml", &policy);
    let plants = json!({ "plants": [{
        "name": "n",
        "plant": [{ "append": "crates/app/src/lib.rs", "text": "fn g() { x.unwrap(); }\n" }],
        "allowed": ["no-panics"],
    }] });
    let read = rows(dir.path(), &plants);
    assert_eq!(verdicts(&read), [(false, true)]);
    assert_eq!(
        read[0]["planted"]["unread"][0]["files"],
        json!(["crates/app/src/lib.rs"])
    );
    let (_, said) = printed(dir.path(), &["test"]);
    assert!(
        said.contains("no pack reads crates/app/src/lib.rs: under"),
        "{said}"
    );
    assert!(said.contains("no resolve scope covers it"), "{said}");
}
