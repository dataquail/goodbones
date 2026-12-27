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
        (
            json!({ "name": "n", "refused": ["no-eval"], "plant": [{ "write": "node_modules/lib", "text": "" }] }),
            "is a symbolic link. Plant in the file it names",
        ),
        (
            json!({ "name": "n", "allowed": ["no-eval"], "plant": [{ "append": "packages/app/src/a.ts", "text": "" }] }),
            "it leaves \"packages/app/src/a.ts\" as it was",
        ),
        (
            json!({ "name": "n", "allowed": ["no-eval"], "plant": [{ "write": "packages/zz.ts", "text": "1" }, { "remove": "packages/zz.ts" }] }),
            "plants[0].plant: together they leave the tree as it was",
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

/// The verdict `holds` of each entry that plants in a tree and names one rule.
fn holds(root: &Path, plants: &[(Value, &str, &str)]) -> Vec<bool> {
    let entries: Vec<Value> = plants
        .iter()
        .map(|(plant, expected, rule)| json!({ "name": "n", "plant": plant, "roots": ["packages"], (*expected): [rule] }))
        .collect();
    let read = rows(root, &json!({ "plants": entries }));
    verdicts(&read)
        .into_iter()
        .map(|(holds, _)| holds)
        .collect()
}

#[test]
fn a_rule_that_is_broken_once_more_has_reported() {
    let dir = typescript_repository();
    let root = dir.path();
    let a = "packages/app/src/a.ts";
    let old = "eval(\"1\");\nimport \"gone\";\nimport { z } from \"../other/z.js\";\nz;\n";
    write(root, "packages/app/other/z.ts", "export const z = 1;\n");
    write(root, a, old);
    let more = json!([{ "append": a, "text": "eval(\"2\");\n" }]);
    let import =
        json!([{ "append": a, "text": "import { z as y } from \"../other/z.js\";\ny;\n" }]);
    let lost = json!([{ "append": a, "text": "import { g } from \"gone\";\ng;\n" }]);
    let comment = json!([{ "append": a, "text": "// nothing\n" }]);
    let imports = "packages-name-src/imports";
    let plants = [
        (more.clone(), "allowed", "no-eval"),
        (more, "refused", "no-eval"),
        (import.clone(), "allowed", imports),
        (import, "refused", imports),
        (lost, "allowed", "no-eval"),
        (comment.clone(), "allowed", "no-eval"),
        (comment, "refused", "no-eval"),
    ];
    let expected = [false, true, false, true, false, true, false];
    assert_eq!(holds(root, &plants), expected);
    // A rule with no `id`, which `check` lists twice, and one whose old finding is in the baseline.
    let policy = TYPESCRIPT.replace("id: no-eval, ", "");
    write(root, "architecture.yaml", &policy);
    let more = |expected| {
        let plant = json!([{ "append": a, "text": "eval(\"2\");\n" }]);
        (plant, expected, "packages-name-src/members-0")
    };
    let both = [more("allowed"), more("refused")];
    assert_eq!(holds(root, &both), [false, true]);
    write(
        root,
        "architecture.yaml",
        &format!("baseline: b.json\n{policy}"),
    );
    let (_, said) = printed(root, &["baseline", "packages"]);
    assert!(root.join("b.json").exists(), "{said}");
    assert_eq!(holds(root, &both), [false, true]);
}

#[test]
fn an_import_that_resolves_to_nothing_holds_no_allowed_unless_the_policy_names_it() {
    let a = "packages/app/src/a.ts";
    let typo = "import { x } from \"../lib/typo\";\nx;\n";
    for (resolve, is_held) in [
        ("unresolved: off", false),
        ("ignoreUnresolved: [\"typo$\"]", true),
        ("unresolved: off\n  ignoreUnresolved: [\"typo$\"]", true),
    ] {
        let dir = typescript_repository();
        let policy = TYPESCRIPT.replacen("resolve:\n", &format!("resolve:\n  {resolve}\n"), 1);
        write(dir.path(), "architecture.yaml", &policy);
        let plant = json!([{ "append": a, "text": typo }]);
        let entry = json!({ "plants": [{ "name": "n", "plant": plant, "allowed": ["no-eval"] }] });
        let both = [
            (plant.clone(), "allowed", "no-eval"),
            (plant, "allowed", "packages-name-src/imports"),
        ];
        assert_eq!(holds(dir.path(), &both), [is_held, is_held], "{resolve}");
        let read = rows(dir.path(), &entry);
        let planted = &read[0]["planted"];
        assert_eq!(planted["note"].is_string(), is_held, "{resolve}");
        assert_eq!(
            planted["ignored"].as_array().unwrap().len(),
            usize::from(is_held)
        );
        let (_, said) = printed(dir.path(), &["test"]);
        assert_eq!(
            said.contains("which `ignoreUnresolved` names"),
            is_held,
            "{said}"
        );
    }
    // A file that no rule of the imports is over.
    let dir = typescript_repository();
    let plant = json!([{ "write": "packages/app/tools/t.ts", "text": typo }]);
    let one = json!({ "plants": [{ "name": "n", "plant": plant, "allowed": ["no-secret"] }] });
    let read = rows(dir.path(), &one);
    assert_eq!(verdicts(&read), [(false, false)]);
    assert_eq!(
        read[0]["planted"]["unresolved"][0]["specifier"],
        "../lib/typo"
    );
}

#[test]
fn a_cargo_rule_has_a_say_only_in_a_member_it_is_about() {
    let dir = rust_repository();
    let root = dir.path();
    let policy = format!(
        "{RUST}  \"tools/{{name}}/\":\n    layout: open\n    cargo: {{ message: Its list., features: [{{ id: no-tls, message: No TLS., dependency: reqwest, forbid: [tls] }}] }}\n"
    );
    write(root, "architecture.yaml", &policy);
    let read = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let with = read.replacen(
        "members = [\"crates/*\"]",
        "members = [\"crates/*\"]\nexclude = [\"crates/out\"]",
        1,
    );
    write(root, "Cargo.toml", &with);
    let out = json!([{ "write": "crates/out/Cargo.toml", "text": "[package]\nname = \"out\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\ntokio = \"1\"\nreqwest = { version = \"1\", features = [\"tls\"] }\n" }]);
    let app = |line: &str| json!([{ "replace": "crates/app/Cargo.toml", "text": "serde = \"1\"\n", "with": format!("serde = \"1\"\n{line}\n") }]);
    let free = app("reqwest = { version = \"1\", features = [\"tls\"] }");
    let other = app("# nothing");
    let inherited =
        json!([{ "append": "Cargo.toml", "text": "\n[workspace.dependencies]\nx = \"1\"\n" }]);
    let entry = |plant: &Value, allowed: &[&str]| json!({ "name": "n", "plant": plant, "allowed": allowed });
    let read = rows(
        root,
        &json!({ "plants": [
            entry(&out, &["crates-name/cargo", "cargo/lints", "cargo/slack", "no-tls"]),
            // A crate outside of the rule that takes what the rule is about, and one that does not.
            entry(&free, &["no-tls"]),
            entry(&other, &["no-tls", "cargo/lints"]),
            // A root manifest that no member reads otherwise for.
            entry(&inherited, &["crates-name/cargo"]),
        ] }),
    );
    let (yes, vacuous) = ((true, false), (false, true));
    assert_eq!(
        verdicts(&read),
        [
            vacuous, vacuous, vacuous, vacuous, yes, vacuous, yes, vacuous
        ]
    );
}

#[test]
fn an_entry_that_holds_says_what_of_its_plant_was_not_judged() {
    let dir = rust_repository();
    let lib = "crates/app/src/lib.rs";
    let entry = |plant: Value| json!({ "name": "n", "plant": plant, "allowed": ["no-panics"] });
    let entries = json!({ "plants": [
        entry(json!([{ "append": lib, "text": "foo! { use base::f as _; }\n" }])),
        entry(json!([
            { "append": lib, "text": "// nothing\n" },
            { "write": "crates/app/dist/x.rs", "text": "fn g() { x.unwrap(); }\n" }
        ])),
        entry(json!([{ "append": lib, "text": "// nothing\n" }])),
    ] });
    let read = rows(dir.path(), &entries);
    let notes: Vec<&Value> = read.iter().map(|one| &one["planted"]["note"]).collect();
    assert_eq!(
        notes,
        [
            &json!("it holds, but a part of what is planted was not judged"),
            &json!("it holds, but a part of what is planted was not judged"),
            &Value::Null
        ]
    );
    let (is_ok, said) = printed(dir.path(), &["test"]);
    assert!(is_ok);
    for one in [
        "was not judged:\n      not read: crates/app/src/lib.rs:2:1  the body of `foo!`",
        "was not judged:\n      crates/app/dist/x.rs is asked about by no rule",
        "3 expectations, 0 failed",
    ] {
        assert!(said.contains(one), "{one}\n---\n{said}");
    }
    // Planting a package is how an import of it is resolved, and no news.
    let dir = typescript_repository();
    let package = json!([
        { "write": "node_modules/lodash/package.json", "text": "{ \"name\": \"lodash\", \"main\": \"m.js\" }" },
        { "write": "node_modules/lodash/m.js", "text": "" },
        { "append": "packages/app/src/a.ts", "text": "import \"lodash\";\n" }
    ]);
    let read = rows(
        dir.path(),
        &json!({ "plants": [{ "name": "n", "plant": package, "allowed": ["no-eval"] }] }),
    );
    assert_eq!(verdicts(&read), [(true, false)]);
    assert_eq!(read[0]["planted"]["note"], Value::Null);
}

/// [`typescript_repository`], where a file and a folder of `lib` are also at a path of `app`.
#[cfg(unix)]
fn linked_repository() -> tempfile::TempDir {
    use std::os::unix::fs::symlink;

    let dir = typescript_repository();
    let root = dir.path();
    write(root, "packages/lib/deep/d.ts", "export const d = 1;\n");
    write(root, "packages/lib/deep/e.ts", "export const e = 1;\n");
    symlink("../../lib/deep/d.ts", root.join("packages/app/src/ln.ts")).unwrap();
    symlink("../../lib/deep", root.join("packages/app/src/linked")).unwrap();
    dir
}

#[cfg(unix)]
#[test]
fn a_plant_behind_a_link_is_judged_as_the_same_files_on_disk_are() {
    agrees(
        linked_repository,
        "no-eval",
        &[
            (
                json!([{ "append": "packages/lib/deep/d.ts", "text": "eval(\"1\");\n" }]),
                &["no-eval"],
            ),
            (
                json!([{ "write": "packages/lib/deep/new/f.ts", "text": "eval(\"1\");\n" }]),
                &["no-eval", "no-orphans"],
            ),
            (json!([{ "remove": "packages/lib/deep/e.ts" }]), &[]),
        ],
    );
    let dir = linked_repository();
    let entries = json!({ "plants": [
        { "name": "seen twice", "plant": [{ "append": "packages/lib/deep/d.ts", "text": "eval(\"1\");\n" }], "refused": ["no-eval"] },
        { "name": "a link to nothing", "plant": [{ "remove": "packages/lib/deep/d.ts" }], "allowed": ["no-eval"] },
    ] });
    let read = rows(dir.path(), &entries);
    let files: BTreeSet<&str> = read[0]["refusedBy"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["file"].as_str().unwrap())
        .collect();
    let expected = ["packages/app/src/linked/d.ts", "packages/app/src/ln.ts"];
    assert_eq!(files, BTreeSet::from(expected));
    let failure = read[1]["planted"]["failure"].as_str().unwrap();
    assert!(failure.starts_with("ENOENT"), "{failure}");
    assert!(failure.contains("packages/app/src/ln.ts"), "{failure}");
    std::fs::remove_file(dir.path().join("packages/lib/deep/d.ts")).unwrap();
    let (is_ok, said) = printed(dir.path(), &["check", "."]);
    assert!(!is_ok && said.contains("ENOENT"), "{said}");
}

#[test]
fn a_root_is_what_check_would_be_given_and_an_entry_fails_alone() {
    let text = "eval(\"1\");\n";
    let dir = typescript_repository();
    let plant = |file: &str| json!([{ "write": file, "text": text }]);
    let entry = |root: &str, file: &str| json!({ "name": "n", "roots": [root], "plant": plant(file), "refused": ["no-eval"] });
    let cases = [
        // A folder no walk enters from above, and one that is not there.
        ("packages/app/src/dist", "packages/app/src/dist/x.ts"),
        ("packages/app/src/fresh", "packages/app/src/fresh/x.ts"),
        ("packages/app/src/one.ts", "packages/app/src/one.ts"),
    ];
    std::fs::create_dir_all(dir.path().join("packages/app/src/dist")).unwrap();
    let mut entries: Vec<Value> = cases.iter().map(|(root, file)| entry(root, file)).collect();
    entries.push(entry("packages/gone", "packages/app/src/x.ts"));
    let read = rows(dir.path(), &json!({ "plants": entries }));
    let (yes, no) = ((true, false), (false, false));
    assert_eq!(verdicts(&read), [yes, yes, yes, no], "{read:#?}");
    let failure = read[3]["planted"]["failure"].as_str().unwrap();
    assert!(failure.contains("ENOENT") && failure.contains("packages/gone"));
    for (root, file) in cases {
        let written = typescript_repository();
        write(written.path(), file, text);
        let (_, said) = printed(written.path(), &["check", root, "--json"]);
        let report: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(report["violations"][0]["ruleName"], "no-eval", "{root}");
    }
}

#[test]
fn a_tree_that_cannot_be_judged_fails_the_entries_over_it_and_no_others() {
    let dir = rust_repository();
    write(dir.path(), "broken/Cargo.toml", "[workspace");
    let panics = json!([{ "append": "crates/app/src/lib.rs", "text": "fn g() { x.unwrap(); }\n" }]);
    let read = rows(
        dir.path(),
        &json!({ "plants": [
            { "name": "a", "over": "broken", "plant": [{ "write": "crates/a/src/lib.rs", "text": "" }], "allowed": ["no-panics"] },
            { "name": "b", "plant": panics, "refused": ["no-panics"] },
        ] }),
    );
    assert_eq!(verdicts(&read), [(false, false), (true, false)]);
    let failure = read[0]["planted"]["failure"].as_str().unwrap();
    assert!(failure.starts_with("without the plant, it could not be judged either"));
}

/// What a feature rule is about may be named with what it captures from the crate it selects.
#[test]
fn a_feature_rule_has_a_say_in_the_crate_its_capture_names() {
    let dir = rust_repository();
    let root = dir.path();
    let policy = format!(
        "{RUST}  \"mods/{{m}}/app/\":\n    layout: open\n    cargo: {{ message: Its list., features: [{{ id: feat, message: No wild., dependency: \"{{m}}-dom\", forbid: [wild] }}] }}\n"
    );
    write(root, "architecture.yaml", &policy);
    let read = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let with = read.replacen("\"crates/*\"", "\"crates/*\", \"mods/*/*\"", 1);
    write(root, "Cargo.toml", &with);
    let krate = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n{rest}")
    };
    let app = krate("t-app", "[dependencies]\nt-dom = { path = \"../dom\" }\n");
    write(root, "mods/t/app/Cargo.toml", &app);
    write(root, "mods/t/app/src/lib.rs", "");
    write(root, "mods/t/dom/Cargo.toml", &krate("t-dom", ""));
    write(root, "mods/t/dom/src/lib.rs", "");
    let features = |file: &str, text: &str| json!([{ "append": file, "text": text }]);
    let dom = "mods/t/dom/Cargo.toml";
    let on = features(dom, "[features]\ndefault = [\"wild\"]\nwild = []\n");
    let free = features(dom, "[features]\nwild = []\n");
    let other = features("crates/app/Cargo.toml", "\n# nothing\n");
    let read = rows(
        root,
        &json!({ "plants": [
            { "name": "on", "plant": on, "refused": ["feat"] },
            { "name": "free", "plant": free, "allowed": ["feat"] },
            { "name": "other", "plant": other, "allowed": ["feat"] },
        ] }),
    );
    let (yes, vacuous) = ((true, false), (false, true));
    assert_eq!(verdicts(&read), [yes, yes, vacuous], "{read:#?}");
}

/// A ceiling on lines, and a file that no pack walks, owed with some text in it.
fn texts_repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (file, text) in [
        (
            "architecture.yaml",
            r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
tree:
  src/:
    layout: open
    lines: [{ id: short, message: Split it., max: 2 }]
    requires: [{ id: says-why, message: Say why., files: "{m}/index.ts", paths: ["{dir}/WHY.md"], content: { regex: ^because } }]
"#,
        ),
        ("tsconfig.json", "{}"),
        ("src/a/index.ts", "export {};\n"),
        ("src/a/WHY.md", "because\n"),
    ] {
        write(dir.path(), file, text);
    }
    dir
}

#[test]
fn a_planted_text_is_judged_as_the_same_file_on_disk_is() {
    let why = "src/a/WHY.md";
    agrees(
        texts_repository,
        "short",
        &[
            (
                json!([{ "append": "src/a/index.ts", "text": "//\n//\n" }]),
                &["short"],
            ),
            (json!([{ "append": "src/a/index.ts", "text": "//\n" }]), &[]),
            (json!([{ "write": why, "text": "no\n" }]), &["says-why"]),
            (json!([{ "remove": why }]), &["says-why"]),
            (
                json!([{ "write": "src/b/index.ts", "text": "" }, { "write": "src/b/WHY.md", "text": "" }]),
                &["says-why"],
            ),
        ],
    );
}

#[test]
fn a_required_file_that_is_planted_is_asked_about_though_no_pack_walks_it() {
    let dir = texts_repository();
    let allowed = |file: &str, text: &str| json!({ "name": "n", "plant": [{ "write": file, "text": text }], "allowed": ["says-why"] });
    let judged = rows(
        dir.path(),
        &json!({ "plants": [
            allowed("src/a/WHY.md", "because of it\n"),
            allowed("src/a/WHY.md", "no\n"),
            // Nobody asks for this one.
            allowed("src/a/README.md", "because\n"),
        ] }),
    );
    assert_eq!(
        verdicts(&judged),
        [(true, false), (false, false), (false, true)]
    );
}

const STRICT: &str = r#"
resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
tree:
  "src/":
    layout: strict
    message: Not in src.
    children:
      "README.md": {}
      "a.ts": {}
      "part/": { children: { "x.ts": {} } }
      "free/": { layout: open }
"#;

fn strict_repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (file, text) in [
        ("architecture.yaml", STRICT),
        ("tsconfig.json", "{}"),
        (".gitignore", "*.log\n/src/out/\n"),
        ("src/a.ts", "export const a = 1;\n"),
        ("src/part/x.ts", "export const x = 1;\n"),
        ("src/part/old.md", "It was here.\n"),
        ("src/x.log", ""),
        ("lib/b.ts", "export const b = 1;\n"),
    ] {
        write(root, file, text);
    }
    std::os::unix::fs::symlink("../lib", root.join("src/linked")).unwrap();
    dir
}

#[test]
fn a_strict_folder_judges_a_plant_of_any_ending_as_it_does_the_file_on_disk() {
    let (top, part): (&[&str], &[&str]) = (&["src/layout"], &["src/part/layout"]);
    let one = |file: &str| json!([{ "write": file, "text": "" }]);
    agrees(
        strict_repository,
        "src/layout",
        &[
            (one("src/notes.md"), top),
            (one("src/.hidden"), top),
            (one("src/README.md"), &[]),
            (one("src/b.ts"), top),
            (one("src/part/deep/y.json"), part),
            (one("src/part/deep/y.ts"), part),
            (one("src/dist/x.js"), top),
            (one("src/free/any.md"), &[]),
            (one("src/free/deep/any.md"), &[]),
            (one("lib/any.md"), &[]),
            // Through a link, which is one entry and is not followed, only the source of it is seen.
            (one("lib/c.md"), &[]),
            (one("lib/c.ts"), top),
            (json!([{ "remove": "src/part/old.md" }]), &[]),
        ],
    );
}

#[test]
fn an_allowed_of_a_strict_folder_means_that_it_looked() {
    let dir = strict_repository();
    let entry = |file: &str, rule: &str| {
        json!({
            "name": file,
            "plant": [{ "write": file, "text": "" }],
            "allowed": [rule],
        })
    };
    let of = |file: &str, rule: &str| {
        let row = rows(dir.path(), &json!({ "plants": [entry(file, rule)] })).remove(0);
        let failure = row["planted"]["failure"].as_str().unwrap_or_default();
        (row["holds"] == true, failure.to_owned())
    };
    assert_eq!(of("src/README.md", "src/layout"), (true, String::new()));
    // Another folder's rule, one that looks at source alone, and nobody's.
    assert!(!of("src/README.md", "src/part/layout").0);
    assert!(!of("src/free/any.md", "src/free/layout").0);
    assert!(!of("lib/any.md", "src/layout").0);
    // git leaves these out, so `check` would never see them.
    for file in ["src/y.log", "src/out/y.md"] {
        let (holds, why) = of(file, "src/layout");
        assert!(!holds);
        assert!(
            why.contains(&format!(
                "a .gitignore names {file}, so src/layout never judges it"
            )),
            "{why}"
        );
    }
}

#[test]
fn what_a_strict_folder_finds_joins_no_count() {
    let dir = strict_repository();
    let (_, said) = printed(dir.path(), &["check", "src", "--json"]);
    let read: Value = serde_json::from_str(&said).unwrap();
    // `a.ts`, `part/x.ts` and `linked/b.ts`.
    assert_eq!(read["files"], 3);
    let found: BTreeSet<Finding> = checked(dir.path());
    let all = |rule: &str, file: &str, subject: &str| {
        (rule.to_owned(), file.to_owned(), subject.to_owned())
    };
    assert_eq!(
        found,
        BTreeSet::from([
            all("src/layout", "src/linked", "linked"),
            all("src/layout", "src/linked/b.ts", "src/linked"),
            all("src/part/layout", "src/part/old.md", "old.md"),
        ])
    );
    let (_, coverage) = printed(dir.path(), &["coverage", "src"]);
    assert!(coverage.contains('3'), "{coverage}");
    // What it reports, a baseline holds like any other.
    let base = STRICT.replace("resolve:", "baseline: base.json\nresolve:");
    write(dir.path(), "architecture.yaml", &base);
    assert!(printed(dir.path(), &["baseline", "src"]).0);
    assert!(printed(dir.path(), &["check", "src"]).0);
    write(dir.path(), "src/part/new.md", "");
    assert!(!printed(dir.path(), &["check", "src"]).0);
}

#[test]
fn explain_says_what_a_strict_folder_makes_of_a_file() {
    let dir = strict_repository();
    let taken = format!(
        "{STRICT}  \"mods/{{m}}/\": {{ layout: strict, children: {{ \"x.ts\": {{}} }} }}\n  \"mods/own/\": {{ layout: open }}\n"
    );
    write(dir.path(), "architecture.yaml", &taken);
    for (file, said) in [
        (
            "src/README.md",
            "is in a strict folder: a key names it  [src/layout] Not in src.",
        ),
        ("src/notes.md", "no key names it  [src/layout]"),
        (
            "src/part/deep/y.md",
            "no key names its folder  [src/part/layout]",
        ),
        (
            "mods/own/y.md",
            "is judged only as source: \"mods/own/\" takes the folder out of mods-m/layout, which is strict",
        ),
    ] {
        let (_, printed) = printed(dir.path(), &["explain", file]);
        assert!(printed.contains(said), "{said}\n---\n{printed}");
    }
    let (_, open) = printed(dir.path(), &["explain", "src/free/any.md"]);
    assert!(!open.contains("whatever its ending"), "{open}");
}

/// A tree whose keys are the ones given, over the files given, each empty.
fn repository_of(tree: &str, ignored: &str, files: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let scopes = r#"resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }"#;
    write(
        dir.path(),
        "architecture.yaml",
        &format!("{scopes}\ntree:\n{tree}"),
    );
    write(dir.path(), "tsconfig.json", "{}");
    write(dir.path(), ".gitignore", ignored);
    for file in files {
        write(dir.path(), file, "");
    }
    dir
}

/// The rule and the file of each finding of `check` over `roots`.
fn reported(root: &Path, roots: &[&str]) -> Vec<(String, String)> {
    let args: Vec<&str> = ["check"]
        .iter()
        .chain(roots)
        .chain(&["--json"])
        .copied()
        .collect();
    let (_, said) = printed(root, &args);
    let read: Value = serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said}"));
    let all = read["violations"].as_array().unwrap().iter().map(finding);
    all.map(|(rule, file, _)| (rule, file)).collect()
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |one: &(&str, &str)| (one.0.to_owned(), one.1.to_owned());
    all.iter().map(own).collect()
}

const CAPTURED: &str = "  \"src/{m}/\": { layout: strict, children: { \"x.ts\": {} } }\n";

#[test]
fn a_folder_no_walk_enters_is_asked_under_its_own_key() {
    let files = [
        "src/dist/n.md",
        "src/build/x.ts",
        "src/node_modules/a.md",
        "src/todo/n.md",
    ];
    let rule = "src-m/layout";
    for tree in [
        CAPTURED,
        "  src/: { layout: open, children: { \"{m}/\": { id: x, layout: strict, children: { \"x.ts\": {} } } } }\n",
    ] {
        let tree = tree.replace(" id: x,", "");
        let dir = repository_of(&tree, "", &files);
        let found = reported(dir.path(), &["src"]);
        let at: Vec<&str> = found.iter().map(|(_, file)| file.as_str()).collect();
        assert_eq!(
            at,
            ["src/build", "src/dist", "src/node_modules", "src/todo/n.md"]
        );
    }
    let dir = repository_of(CAPTURED, "", &["src/todo/x.ts"]);
    let plant = json!({ "name": "n", "plant": [{ "write": "src/dist/n.md", "text": "" }], "refused": [rule] });
    let row = rows(dir.path(), &json!({ "plants": [plant] })).remove(0);
    assert_eq!(row["holds"], true, "{row}");
    assert_eq!(row["refusedBy"][0]["file"], "src/dist");
}

#[test]
fn an_ignored_package_may_be_planted_beneath_a_strict_folder() {
    let tree = "  \"packages/{p}/\": { layout: strict, children: { \"a.ts\": { imports: { allow: [\"packages/base/**\"], message: No. } } } }\n";
    let dir = repository_of(tree, "node_modules/\n", &["packages/app/a.ts"]);
    let zod = "packages/app/node_modules/zod";
    let package = json!({ "name": "zod", "main": "i.js", "types": "i.d.ts" }).to_string();
    let plant = json!([
        { "write": format!("{zod}/package.json"), "text": package },
        { "write": format!("{zod}/i.js"), "text": "" },
        { "write": format!("{zod}/i.d.ts"), "text": "export {};\n" },
        { "write": "packages/app/a.ts", "text": "import \"zod\";\n" },
    ]);
    let of = |rule: &str| {
        let entry = json!({ "name": "n", "plant": plant, "refused": [rule] });
        rows(dir.path(), &json!({ "plants": [entry] })).remove(0)
    };
    let imports = of("packages-p/a.ts/imports");
    assert_eq!(imports["holds"], true, "{imports}");
    let layout = of("packages-p/layout");
    assert_eq!(layout["holds"], false);
    let why = layout["planted"]["failure"].as_str().unwrap();
    assert!(
        why.contains("so packages-p/layout never judges it"),
        "{why}"
    );
}

#[test]
fn a_folder_that_a_key_allows_is_not_looked_in() {
    use std::os::unix::fs::PermissionsExt;
    let tree =
        "  src/: { layout: strict, children: { \"a.ts\": {}, \"dist/\": { layout: open } } }\n";
    let dir = repository_of(tree, "", &["src/a.ts", "src/dist/in/x.md"]);
    let allow = |mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(dir.path().join("src/dist/in"), mode).unwrap();
    };
    allow(0);
    let found = printed(dir.path(), &["check", "src"]);
    allow(0o755);
    assert!(found.0, "{}", found.1);
    let (_, said) = printed(dir.path(), &["explain", "src/dist/in/x.md", "src"]);
    assert!(
        said.contains("no walk enters src/dist, which a key allows"),
        "{said}"
    );
    let (_, said) = printed(dir.path(), &["explain", "src/dist", "src"]);
    assert!(
        said.contains("no walk enters src/dist, which a key allows"),
        "{said}"
    );
}

#[test]
fn what_git_ignores_is_judged_where_it_is_source_and_explain_says_which() {
    let tree = "  src/: { layout: strict, message: No., children: { \"index.ts\": {} } }\n";
    let files = ["src/gen.ts", "src/out/x.ts", "src/out/y.md"];
    let dir = repository_of(tree, "gen.ts\n/src/out/\n", &files);
    let found = pairs(&[("src/layout", "src/gen.ts"), ("src/layout", "src/out/x.ts")]);
    assert_eq!(reported(dir.path(), &["src"]), found);
    for (file, what) in [
        (
            "src/gen.ts",
            "is in a strict folder: no key names it  [src/layout]",
        ),
        (
            "src/out/x.ts",
            "is in a strict folder: no key names its folder  [src/layout]",
        ),
        (
            "src/out/y.md",
            "a .gitignore names it, and the walk for source does not take it in, so it is not judged",
        ),
    ] {
        let (_, said) = printed(dir.path(), &["explain", file, "src"]);
        assert!(said.contains(what), "{said}");
    }
    // The key judges the other folders, so it loads, and `check` has nothing to say of this one.
    let within = "  \"src/{m}/in/\": { layout: strict, children: { \"k.ts\": {} } }\n";
    let dir = repository_of(within, "", &["src/dist/in/z.md", "src/todo/in/z.md"]);
    assert_eq!(
        reported(dir.path(), &["src"]),
        pairs(&[("src-m-in/layout", "src/todo/in/z.md")])
    );
    let (_, said) = printed(dir.path(), &["explain", "src/dist/in/z.md", "src"]);
    let what = "no walk enters src/dist, so it is judged only where a root leads into that  [src-m-in/layout]";
    assert!(said.contains(what), "{said}");
    // A source all the same, in a folder that no walk enters.
    let dir = repository_of(tree, "dist/\n", &["src/dist/q.ts"]);
    let (_, said) = printed(dir.path(), &["explain", "src/dist/q.ts", "src"]);
    let what =
        "a .gitignore names it, and the walk for source does not take it in, so it is not judged";
    assert!(said.contains(what), "{said}");
    assert!(!said.contains("no source"), "{said}");
    let dir = repository_of(CAPTURED, "", &["src/build/x.ts"]);
    let (_, said) = printed(dir.path(), &["explain", "src/build/x.ts", "src"]);
    let what = "no walk enters src/build, which is one finding if git keeps a file in it";
    assert!(said.contains(what), "{said}");
}

#[test]
fn a_root_of_a_name_no_walk_enters_may_be_strict() {
    let tree = "  dist/: { layout: strict, children: { \"a.ts\": {} } }\n";
    let dir = repository_of(tree, "", &["dist/a.ts", "dist/c.ts", "dist/c.md"]);
    let found = pairs(&[("dist/layout", "dist/c.ts"), ("dist/layout", "dist/c.md")]);
    assert_eq!(reported(dir.path(), &["dist"]), found);
    // From above, it is what no walk enters. As a root beside, it is judged by what is in it.
    assert_eq!(
        reported(dir.path(), &["."]),
        pairs(&[("dist/layout", "dist")])
    );
    assert_eq!(reported(dir.path(), &[".", "dist"]), found);
}
