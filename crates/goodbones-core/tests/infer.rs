//! `infer_manifest` and `candidates_of` against the TypeScript core's, over the corpus
//! `scripts/rust-parity/dump-infer.mjs` writes: every round of `infer --yes`'s candidates, then the
//! manifest as YAML, byte for byte, and its counts.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::collections::HashMap;

use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::infer::{
    Candidate, Generalization, InferInput, InferOptions, InferPackage, InferredTarget,
    candidates_of, infer_manifest,
};
use goodbones_core::modules::manifest::infrastructure::yaml_format::format_manifest_yaml;
use serde_json::{Value as Json, json};

fn strings(value: &Json) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one.as_str().unwrap().to_owned())
        .collect()
}

fn target(value: &Json) -> InferredTarget {
    let text = |key: &str| value[key].as_str().unwrap().to_owned();
    match value["kind"].as_str().unwrap() {
        "local" => InferredTarget::Local { path: text("path") },
        "builtin" => InferredTarget::Builtin { path: text("path") },
        _ => InferredTarget::External {
            package: text("package"),
        },
    }
}

fn candidate_json(one: &Candidate) -> Json {
    json!({
        "parent": one.parent,
        "members": one.members,
        "sharedFolders": one.shared_folders,
        "sharedStereotypes": one.shared_stereotypes,
        "capture": one.capture,
        "crossEdges": one.cross_edges,
        "crossReach": one.cross_reach,
    })
}

#[test]
fn it_infers_what_the_typescript_core_infers() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/infer/cases.json"
    ))
    .unwrap();
    let cases: Json = serde_json::from_str(&text).unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.len() > 100);
    let mut failures = Vec::new();

    for case in cases {
        let name = case["name"].as_str().unwrap();
        let input = &case["input"];
        let files = strings(&input["files"]);
        let targets: HashMap<String, Vec<InferredTarget>> = input["targets"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(file, list)| {
                (
                    file.clone(),
                    list.as_array().unwrap().iter().map(target).collect(),
                )
            })
            .collect();
        let roots = strings(&input["roots"]);
        let packages: Vec<InferPackage> = input["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| InferPackage {
                root: one["root"].as_str().unwrap().to_owned(),
                source: one["source"].as_str().map(ToOwned::to_owned),
            })
            .collect();
        let input = InferInput {
            files: &files,
            targets: &targets,
            roots: &roots,
            packages: &packages,
            depth: usize::try_from(input["depth"].as_u64().unwrap()).unwrap(),
        };

        let options = &case["options"];
        let mut accepted: Vec<Generalization> = Vec::new();
        if options["answer"] == "yes" {
            for (round, expected) in case["rounds"].as_array().unwrap().iter().enumerate() {
                let candidates = candidates_of(&input, &accepted, &Collation::root());
                let actual = Json::Array(candidates.iter().map(candidate_json).collect());
                if &actual != expected {
                    failures.push(format!(
                        "{name}, round {round}\n  expected {expected}\n  actual   {actual}"
                    ));
                    break;
                }
                let Some(next) = candidates.first() else {
                    break;
                };
                accepted.push(Generalization {
                    parent: next.parent.clone(),
                    members: next.members.clone(),
                    capture: next.capture.clone(),
                    cross_reach: next.cross_reach.clone(),
                });
            }
        }

        let resolve = Value::from_serde(&json!({
            "scopes": [{ "files": "", "language": "typescript", "options": { "tsconfig": "tsconfig.json" } }],
            "unresolved": "error",
        }));
        let aliases = options
            .get("aliases")
            .map(|one| match Value::from_serde(one) {
                Value::Object(object) => object,
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_) => Object::new(),
            });
        let inferred = infer_manifest(
            &input,
            &InferOptions {
                generalize: &accepted,
                collapse: options["collapse"] == true,
                date: "2026-09-07",
                resolve,
                aliases,
                baseline: ".architecture-baseline.json",
                has_cycles: options["hasCycles"] == true,
            },
        );
        let yaml = format_manifest_yaml(&inferred.manifest);
        let expected = case["yaml"].as_str().unwrap();
        if yaml != expected {
            failures.push(format!(
                "{name}\n--- expected\n{expected}\n--- actual\n{yaml}"
            ));
        } else if inferred.nodes != usize::try_from(case["nodes"].as_u64().unwrap()).unwrap()
            || inferred.files != usize::try_from(case["files"].as_u64().unwrap()).unwrap()
        {
            failures.push(format!("{name}: counts differ"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
