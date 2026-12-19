//! The Rust pack against the TypeScript pack, over the committed corpus in `tests/fixtures/corpus`:
//! every file's facts byte for byte and every specifier's resolution as a value. `expected.jsonl`
//! is the TypeScript pack's answer; after changing the corpus, regenerate it from that folder with
//!
//!   node ../../../../../scripts/rust-parity/ts-pack-dump.mjs . --widen .js --root-as . --out expected.jsonl
#![forbid(unsafe_code)]

mod support;

use std::path::Path;

fn read(root: &str, file: &str) -> Option<String> {
    let bytes = std::fs::read(Path::new(root).join(file)).ok()?;
    Some(goodbones_core::kernel::js_text::decode_text(&bytes))
}

#[test]
fn answers_as_the_typescript_pack_does() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/corpus");
    let root = corpus.canonicalize().unwrap();
    let dump = std::fs::read_to_string(corpus.join("expected.jsonl")).unwrap();

    let report =
        support::parity::compare(&dump, Some(root.to_str().unwrap()), &read, true).unwrap();

    assert!(report.files >= 31, "read {} files", report.files);
    assert!(
        report.differences.is_empty(),
        "{}",
        report.differences.join("\n\n")
    );
}
