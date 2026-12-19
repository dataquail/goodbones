//! `format_manifest_yaml` against the TypeScript core's `formatManifestYaml`, over the corpus
//! `scripts/rust-parity/dump-yaml.mjs` writes: byte for byte.
#![forbid(unsafe_code)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::infrastructure::yaml_format::format_manifest_yaml;

#[test]
fn it_writes_what_the_typescript_core_writes() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/yaml-format/cases.json"
    ))
    .unwrap();
    let cases: serde_json::Value = serde_json::from_str(&text).unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.len() > 500);
    let mut failures = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let expected = case["yaml"].as_str().unwrap();
        let actual = format_manifest_yaml(&Value::from_serde(&case["value"]));
        if actual != expected {
            failures.push(format!(
                "{name}\n--- expected\n{expected}\n--- actual\n{actual}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n\n")
    );
}
