//! `infer_manifest` and `candidates_of`, over a corpus of trees: every round of `infer --yes`'s
//! candidates, then the manifest as YAML, byte for byte, and its counts. The TypeScript core wrote
//! the first answers; `UPDATE_CORPUS=1 cargo test -p goodbones-core --test infer` rewrites the ones that
//! differ. A new case has a `name`, an `input`, its `options`, `rounds` of `[]` and a `yaml` of `""`.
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
use goodbones_core::testing::{rewrote, updating};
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

/// The part of a case the engine answers: `infer --yes` accepts each round's first candidate, with
/// its tightening, until a round has none.
fn answer(case: &Json) -> Json {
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
    let mut rounds = Vec::new();
    if options["answer"] == "yes" {
        loop {
            let candidates = candidates_of(&input, &accepted, &Collation::root());
            rounds.push(Json::Array(candidates.iter().map(candidate_json).collect()));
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
    json!({
        "rounds": rounds,
        "yaml": format_manifest_yaml(&inferred.manifest),
        "nodes": inferred.nodes,
        "files": inferred.files,
    })
}

#[test]
fn it_infers_what_is_recorded() {
    let at = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/infer/cases.json"
    );
    let updating = updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap();
    let text = std::fs::read_to_string(at).unwrap();
    let mut cases: Vec<Json> = serde_json::from_str(&text).unwrap();
    assert!(cases.len() > 100);
    let mut failures = Vec::new();

    for case in &mut cases {
        let actual = answer(case);
        for (key, value) in actual.as_object().unwrap() {
            if &case[key] != value {
                failures.push(format!(
                    "{}: {key}\n--- expected\n{}\n--- actual\n{}",
                    case["name"],
                    shown(&case[key]),
                    shown(value)
                ));
                case[key] = value.clone();
            }
        }
    }
    if !failures.is_empty() && updating {
        std::fs::write(at, format!("{}\n", Json::from(cases))).unwrap();
        panic!("{}", rewrote("UPDATE_CORPUS", &[at.to_owned()]));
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

/// A manifest as it is written, anything else as JSON.
fn shown(value: &Json) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), ToOwned::to_owned)
}
