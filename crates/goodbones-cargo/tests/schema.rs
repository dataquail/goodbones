//! The JSON Schemas of a manifest with the cargo family, for an editor and for readers of
//! `conformance --json`: the published TypeScript ones, with this family's additions. They are
//! this engine's artifacts (ADR 3), so nothing under `packages/` changes. Regenerate with
//! `UPDATE_SCHEMA=1 cargo test -p goodbones-cargo --test schema`.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::path::{Path, PathBuf};

use goodbones_cargo::{cargo_node_schema, cargo_schema};
use goodbones_core::kernel::violation::ViolationKind;
use goodbones_core::modules::manifest::domain::schema::Schema;
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use serde_json::{Map, Value, json};

const TOP: &str = "What the workspace's Cargo.toml files may say, as a whole. Read by the Rust engine only: the npm packages refuse this key.";
const NODE: &str = "What the Cargo.toml of each crate at or beneath this folder may say: its dependencies, deny by default, and the features it may turn on. Read by the Rust engine only: the npm packages refuse this key.";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A schema as the TypeScript generator writes one: an object or a list may also be an
/// `include`, and an object a `use`.
fn json_of(schema: &Schema) -> Value {
    let list = |items: Value| json!({ "anyOf": [{ "$ref": "#/$defs/Include" }, { "type": "array", "items": items }] });
    match schema {
        Schema::String => json!({ "type": "string" }),
        Schema::Boolean => json!({ "type": "boolean" }),
        Schema::Finite => json!({ "type": "number" }),
        Schema::Unknown => json!({}),
        Schema::Literals(literals) => json!({ "type": "string", "enum": literals }),
        Schema::Array(items) => list(json_of(items)),
        Schema::Record(of) => json!({ "type": "object", "additionalProperties": json_of(of) }),
        Schema::Union(members) => {
            json!({ "anyOf": members.iter().map(json_of).collect::<Vec<_>>() })
        }
        Schema::Lazy(build) => json_of(&build()),
        Schema::True | Schema::KeyedRecord(..) | Schema::Refine(..) => {
            panic!("no key of the cargo family is written with this")
        }
        Schema::Struct(fields) => {
            let properties: Map<String, Value> = fields
                .iter()
                .map(|field| (field.name.to_owned(), json_of(&field.schema)))
                .collect();
            let required: Vec<&str> = fields
                .iter()
                .filter(|field| !field.optional)
                .map(|field| field.name)
                .collect();
            let mut object = json!({ "type": "object", "properties": properties });
            if !required.is_empty() {
                object["required"] = json!(required);
            }
            object["additionalProperties"] = json!(false);
            json!({ "anyOf": [{ "$ref": "#/$defs/Use" }, { "$ref": "#/$defs/Include" }, object] })
        }
    }
}

fn described(schema: &Schema, description: &str) -> Value {
    let mut out = json!({ "description": description });
    out["anyOf"] = json_of(schema)["anyOf"].clone();
    out
}

fn published(name: &str) -> Value {
    let at = root().join("packages/core/schema").join(name);
    serde_json::from_str(&std::fs::read_to_string(at).unwrap()).unwrap()
}

fn manifest_schema() -> Value {
    let mut schema = published("architecture.schema.json");
    schema["properties"]["cargo"] = described(&cargo_schema(), TOP);
    let node = schema["$defs"]["ManifestNode"]["anyOf"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|one| one.get("properties").is_some())
        .unwrap();
    node["properties"]["cargo"] = described(&cargo_node_schema(), NODE);
    schema
}

/// Adds the family's kind to every list of violation kinds.
fn with_kind(value: &mut Value) -> usize {
    match value {
        Value::Array(items) => {
            let kind = |one: ViolationKind| json!(one.as_str());
            if items.contains(&kind(ViolationKind::Surface))
                && items.contains(&kind(ViolationKind::Campaign))
            {
                items.push(kind(ViolationKind::Cargo));
                return 1;
            }
            items.iter_mut().map(with_kind).sum()
        }
        Value::Object(object) => object.values_mut().map(with_kind).sum(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => 0,
    }
}

fn conformance_schema() -> Value {
    let mut schema = published("conformance.schema.json");
    assert!(with_kind(&mut schema) > 0, "no list of kinds to add to");
    schema
}

#[test]
fn the_committed_schemas_are_the_published_ones_with_the_familys_keys() {
    for (name, schema) in [
        ("architecture.schema.json", manifest_schema()),
        ("conformance.schema.json", conformance_schema()),
    ] {
        let at = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("schema")
            .join(name);
        let text = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        if std::env::var_os("UPDATE_SCHEMA").is_some() {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, &text).unwrap();
        }
        let committed = std::fs::read_to_string(&at).unwrap_or_default();
        assert!(
            committed == text,
            "{name} is behind: UPDATE_SCHEMA=1 cargo test -p goodbones-cargo --test schema"
        );
    }
}

#[test]
fn the_schema_holds_the_family_to_its_keys() {
    let schema = jsonschema::validator_for(&manifest_schema()).unwrap();
    let valid = |text: &str| schema.is_valid(&parse_yaml(text).unwrap().value.to_serde());
    for name in ["omni-cargo.yaml", "cargo-and-campaigns.yaml"] {
        let fixture = root()
            .join("crates/goodbones-cli/tests/fixtures")
            .join(name);
        assert!(valid(&std::fs::read_to_string(fixture).unwrap()), "{name}");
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
