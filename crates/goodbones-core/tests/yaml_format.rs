//! `format_manifest_yaml`, byte for byte, over every manifest of the corpora and a set of
//! adversarial strings and numbers, each a value at three depths, a list item and a key. The
//! TypeScript core wrote the first answers; `UPDATE_CORPUS=1 cargo test -p goodbones-core --test yaml_format`
//! rewrites the ones that differ. A new case has a `name`, a `value` and a `yaml` of `""`.
#![forbid(unsafe_code)]

use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::infrastructure::yaml_format::format_manifest_yaml;
use goodbones_core::testing::{rewrote, updating};

#[test]
fn it_writes_what_is_recorded() {
    let at = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/yaml-format/cases.json"
    );
    let updating = updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap();
    let text = std::fs::read_to_string(at).unwrap();
    let mut cases: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    assert!(cases.len() > 500);
    let mut failures = Vec::new();
    for case in &mut cases {
        let actual = format_manifest_yaml(&Value::from_serde(&case["value"]));
        let name = case["name"].as_str().unwrap();
        let expected = case["yaml"].as_str().unwrap();
        if actual != expected {
            failures.push(format!(
                "{name}\n--- expected\n{expected}\n--- actual\n{actual}"
            ));
            case["yaml"] = actual.into();
        }
    }
    if !failures.is_empty() && updating {
        let text = serde_json::to_string_pretty(&cases).unwrap();
        std::fs::write(at, format!("{text}\n")).unwrap();
        panic!("{}", rewrote("UPDATE_CORPUS", &[at.to_owned()]));
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n\n")
    );
}
