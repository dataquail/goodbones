//! The published JSON Schemas and this engine's decoder agree on what a manifest is: every
//! corpus manifest the decoder accepts, the schema accepts, and every one it refuses as a shape,
//! the schema refuses too, a deprecated form aside. Every tree node in the corpus is a node the node schema accepts.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::path::{Path, PathBuf};

use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::domain::expand::expand_manifest;
use goodbones_core::modules::manifest::domain::manifest::{DecodeOptions, decode_manifest};
use goodbones_core::modules::manifest::infrastructure::manifest_file::{
    find_manifest_file, read_manifest_file,
};
use support::DirectoryFileSystem;

fn schema(name: &str) -> jsonschema::Validator {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/core/schema")
        .join(name);
    let schema: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    jsonschema::validator_for(&schema).unwrap()
}

fn cases(dir: &Path, out: &mut Vec<PathBuf>) {
    if dir.join("expected.json").exists() {
        out.push(dir.to_path_buf());
        return;
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    entries.sort();
    for entry in entries {
        cases(&entry, out);
    }
}

/// Each corpus manifest that reads and expands, with its included files spliced in and its
/// `defs`/`use` expanded, and without the keys a family the core does not own claims: the
/// schema's half for those is the family's to hold.
fn manifests() -> Vec<(String, Value)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/manifests");
    let mut all = Vec::new();
    cases(&root, &mut all);
    let mut out = Vec::new();
    for dir in all {
        if dir.join("case.json").exists() {
            continue;
        }
        let fs = DirectoryFileSystem { root: dir.clone() };
        let Ok(found) = find_manifest_file(&fs, ".") else {
            continue;
        };
        let Ok(read) =
            read_manifest_file(&fs, None, &goodbones_core::kernel::paths::basename(&found))
        else {
            continue;
        };
        let Ok(expanded) = expand_manifest(&read.manifest) else {
            continue;
        };
        let value = match expanded.value {
            Value::Object(mut object) => {
                object.remove("campaigns");
                object.remove("ledger");
                Value::Object(object)
            }
            other @ (Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_)) => other,
        };
        out.push((
            dir.strip_prefix(&root).unwrap().display().to_string(),
            value,
        ));
    }
    out
}

#[test]
fn the_schema_accepts_what_the_decoder_accepts_and_refuses_what_it_refuses() {
    let validator = schema("architecture.schema.json");
    let mut disagreements = Vec::new();
    let mut refused = 0;
    let all = manifests();
    for (name, value) in &all {
        let decoded = match decode_manifest("architecture.yaml", value, &DecodeOptions::default()) {
            // A deprecated form still loads, with a notice; the schema describes only the
            // current one.
            Ok(decoded) if !decoded.notices.is_empty() => continue,
            outcome => outcome.is_ok(),
        };
        let valid = validator.is_valid(&value.to_serde());
        refused += usize::from(!decoded);
        if decoded != valid {
            disagreements.push(format!("{name}: decoder {decoded}, schema {valid}"));
        }
    }
    assert!(
        refused > 3,
        "the corpus must hold manifests the decoder refuses"
    );
    assert!(disagreements.is_empty(), "{}", disagreements.join("\n"));
}

#[test]
fn the_node_schema_accepts_every_node_of_a_manifest_that_decodes() {
    let validator = schema("architecture-node.schema.json");
    for (name, value) in manifests() {
        match decode_manifest("architecture.yaml", &value, &DecodeOptions::default()) {
            Ok(decoded) if decoded.notices.is_empty() => {}
            _ => continue,
        }
        let Value::Object(object) = &value else {
            continue;
        };
        let Some(Value::Object(tree)) = object.get("tree") else {
            continue;
        };
        for (key, node) in tree.iter() {
            assert!(
                validator.is_valid(&node.to_serde()),
                "{name}: tree[{key:?}]"
            );
        }
    }
}
