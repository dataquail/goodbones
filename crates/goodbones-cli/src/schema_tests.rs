//! The published JSON Schemas (`schema/` at the repository's root), held here because the bin is
//! where every family is visible: a committed file that is behind the codec fails. Regenerate with
//! `UPDATE_SCHEMA=1 cargo test -p goodbones-cli schema_tests`.

use std::path::{Path, PathBuf};

use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_core::modules::expectations::domain::expectations::{
    EXPECTATIONS_SCHEMA_ID, expectations_json_schema,
};
use goodbones_core::modules::manifest::domain::json_schema::{
    MANIFEST_NODE_SCHEMA_ID, MANIFEST_SCHEMA_ID, manifest_json_schema, manifest_node_json_schema,
};
use goodbones_core::modules::manifest::domain::manifest::ManifestExtension;
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::snapshot_schema::{
    SNAPSHOT_SCHEMA_ID, snapshot_json_schema,
};
use goodbones_core::testing::{rewrote, updating};
use serde_json::{Value, json};

use crate::composition::families;

const MANIFEST: &str = "architecture.schema.json";
const NODE: &str = "architecture-node.schema.json";
const CONFORMANCE: &str = "conformance.schema.json";
const EXPECTATIONS: &str = "architecture-test.schema.json";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(at: &Path) -> String {
    std::fs::read_to_string(at).unwrap_or_else(|error| panic!("{}: {error}", at.display()))
}

/// The documents, as the codecs of this build write them.
fn generated() -> [(&'static str, Value); 4] {
    let campaigns = CampaignsExtension::new();
    let families: Vec<&dyn ManifestExtension> = families(&campaigns)
        .into_iter()
        .map(|one| one as &dyn ManifestExtension)
        .collect();
    [
        (MANIFEST, manifest_json_schema(&families)),
        (NODE, manifest_node_json_schema(&families)),
        (CONFORMANCE, snapshot_json_schema()),
        (EXPECTATIONS, expectations_json_schema()),
    ]
}

fn schema(name: &str) -> Value {
    let found = generated().into_iter().find(|(one, _)| *one == name);
    found.unwrap().1
}

fn validator(name: &str) -> jsonschema::Validator {
    jsonschema::validator_for(&schema(name)).unwrap()
}

/// What `validator` says against a YAML file or text.
fn refusals(validator: &jsonschema::Validator, text: &str) -> Vec<String> {
    validator
        .iter_errors(&parse_yaml(text).unwrap().value.to_serde())
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect()
}

#[test]
fn the_committed_schemas_are_what_the_codecs_write() {
    let updating = updating("UPDATE_SCHEMA", |name| std::env::var_os(name)).unwrap();
    let mut rewritten = Vec::new();
    for (name, schema) in generated() {
        let at = root().join("schema").join(name);
        let text = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        if std::fs::read_to_string(&at).unwrap_or_default() == text {
            continue;
        }
        assert!(
            updating,
            "schema/{name} is behind: UPDATE_SCHEMA=1 cargo test -p goodbones-cli schema_tests"
        );
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, &text).unwrap();
        rewritten.push(format!("schema/{name}"));
    }
    assert!(
        rewritten.is_empty(),
        "{}",
        rewrote("UPDATE_SCHEMA", &rewritten)
    );
}

#[test]
fn each_schema_names_itself_at_the_url_the_docs_site_serves() {
    for (name, id) in [
        (MANIFEST, MANIFEST_SCHEMA_ID),
        (NODE, MANIFEST_NODE_SCHEMA_ID),
        (CONFORMANCE, SNAPSHOT_SCHEMA_ID),
        (EXPECTATIONS, EXPECTATIONS_SCHEMA_ID),
    ] {
        assert_eq!(
            id,
            format!("https://dataquail.github.io/goodbones/schema/{name}")
        );
        assert_eq!(schema(name)["$id"], json!(id));
    }
}

#[test]
fn this_repositorys_manifests_validate() {
    let manifest = validator(MANIFEST);
    let refused = refusals(&manifest, &read(&root().join("architecture.yaml")));
    assert!(refused.is_empty(), "{refused:#?}");
    let node = validator(NODE);
    let mut nodes = 0;
    let crates = std::fs::read_dir(root().join("crates")).unwrap();
    let folders = crates.map(|one| one.unwrap().path());
    for folder in folders.chain([root().join("browser")]) {
        let at = folder.join("architecture.yaml");
        if at.exists() {
            let refused = refusals(&node, &read(&at));
            assert!(refused.is_empty(), "{}: {refused:#?}", at.display());
            nodes += 1;
        }
    }
    assert!(nodes > 9, "the included nodes are missing: {nodes}");
    let expectations = read(&root().join("architecture.test.yaml"));
    let refused = refusals(&validator(EXPECTATIONS), &expectations);
    assert!(refused.is_empty(), "{refused:#?}");
}

#[test]
fn a_manifest_may_use_and_include_wherever_an_object_or_a_list_stands() {
    let manifest = validator(MANIFEST);
    let accepts = |text: &str| assert_eq!(refusals(&manifest, text), Vec::<String>::new());
    let refuses = |text: &str| assert!(!refusals(&manifest, text).is_empty(), "accepts {text}");
    accepts(
        r#"
$schema: https://dataquail.github.io/goodbones/schema/architecture.schema.json
defs: { include: defs.yaml }
resolve: { scopes: [] }
exports: { include: exports.yaml }
graph: { cycles: [{ include: cycles.yaml }, { use: rule }] }
tree:
  "src/": { include: src.yaml }
  "lib/":
    imports: { use: floor, message: m }
    members: [{ include: rule.yaml }, { use: rule, except: [x] }]
"#,
    );
    refuses("{ resolve: { scopes: [] }, tree: { a/: { include: a.yaml, layout: open } } }");
    refuses("{ resolve: { scopes: [] }, tree: { a/: { layout: shut } } }");
    accepts(
        "{ resolve: { scopes: [] }, tree: { a/: { layout: strict, children: { b/: { layout: closed } } } } }",
    );
    refuses("{ resolve: { scopes: [] }, tree: { a/: { layuot: open } } }");
}

#[test]
fn a_file_of_one_node_carries_its_own_defs_and_is_no_whole_manifest() {
    let node = validator(NODE);
    let accepted = r#"
$schema: https://dataquail.github.io/goodbones/schema/architecture-node.schema.json
defs: { rule: { message: m, subject: calls } }
layout: open
cargo: { package: a, external: [serde] }
children: { "domain/": { children: {}, members: [{ use: rule }] } }
"#;
    assert_eq!(refusals(&node, accepted), Vec::<String>::new());
    assert!(!refusals(&node, "{ children: {}, layuot: open }").is_empty());
    assert!(!refusals(&node, "{ resolve: { scopes: [] }, tree: {} }").is_empty());
}

#[test]
fn an_objective_is_held_to_its_keys_and_its_id() {
    let manifest = validator(MANIFEST);
    let with = |id: &str, detector: &str| {
        format!(
            "resolve: {{ scopes: [] }}\ntree: {{}}\ncampaigns: {{ {id}: {{ objectives: {{ o: {{ holdout: file, match: {detector} }} }} }} }}\n"
        )
    };
    let nested = "{ all: [{ not: { path: { file: a } } }, { content: { regex: x } }] }";
    assert_eq!(
        refusals(&manifest, &with("a-b", nested)),
        Vec::<String>::new()
    );
    assert!(!refusals(&manifest, &with("A_b", nested)).is_empty());
    assert!(!refusals(&manifest, &with("a-b", "{ all: [{ contents: x }] }")).is_empty());
}

#[test]
fn the_cargo_family_is_held_to_its_keys() {
    let manifest = validator(MANIFEST);
    let valid = |text: &str| refusals(&manifest, text).is_empty();
    for name in [
        "goodbones-rust/tests/fixtures/omni/architecture.yaml",
        "goodbones-cli/tests/fixtures/cargo-and-campaigns.yaml",
    ] {
        let fixture = root().join("crates").join(name);
        assert!(valid(&read(&fixture)), "{name}");
    }
    let with = |top: &str, node: &str| {
        format!(
            "resolve: {{ scopes: [{{ files: \"\", language: rust }}] }}\ncargo: {top}\ntree: {{ \"a/\": {{ cargo: {node} }} }}\n"
        )
    };
    assert!(valid(&with("{}", "{ use: shared, external: [x] }")));
    assert!(!valid(&with("{ check: {} }", "{}")));
    assert!(!valid(&with("{}", "{ externals: [x] }")));
    assert!(!valid(&with("{}", "{ external: x }")));
}

#[test]
fn an_expectation_is_held_to_its_keys_and_its_targets() {
    let expectations = validator(EXPECTATIONS);
    let with = |to: &str, rest: &str| {
        let text = format!("imports: [{{ name: n, from: a, to: {to}, expect: refused{rest} }}]");
        refusals(&expectations, &text)
    };
    for to in ["b", "{ external: e, path: p }", "{ builtin: std }"] {
        assert_eq!(
            with(to, ", by: r, symbol: s, kind: named"),
            Vec::<String>::new()
        );
    }
    assert!(!with("{ external: e, builtin: b }", "").is_empty());
    assert!(!with("b", ", bye: r").is_empty());
    let shape = "graph: [{ name: n, edges: { a: [b] }, files: [c], expect: allowed }]";
    assert_eq!(refusals(&expectations, shape), Vec::<String>::new());
    assert!(!refusals(&expectations, "graph: [{ name: n, expect: maybe }]").is_empty());
}
