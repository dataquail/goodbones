//! The pack over the committed corpus in `tests/fixtures/corpus`: every file's facts byte for byte
//! and every specifier's resolution as a value, against `expected.jsonl`. The TypeScript pack gave
//! the first answers; `UPDATE_CORPUS=1 cargo test -p goodbones-typescript --test corpus` rewrites
//! the ones that differ. A new file needs a line of its own first:
//! `{"file":"src/new.ts","facts":"","resolutions":[]}`.
//!
//! A package the corpus imports is named under `@corpus/`, where nothing can be installed. The
//! resolver looks in every `node_modules` above the corpus and in those `NODE_PATH` names, which
//! pnpm's bin shims set to this workspace's store: a real package's answer depends on both.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::path::Path;

use goodbones_core::ports::ResolveScope;
use goodbones_core::testing::{rewrote, updating};
use goodbones_typescript::make_module_resolver;
use serde_json::{Value, json};

fn read(root: &str, file: &str) -> Option<String> {
    let bytes = std::fs::read(Path::new(root).join(file)).ok()?;
    Some(goodbones_core::kernel::js_text::decode_text(&bytes))
}

/// The corpus with each line the pack answers differently replaced by its answer.
fn rewritten(dump: &str, root: &str) -> String {
    let header: Value = serde_json::from_str(dump.lines().next().unwrap()).unwrap();
    let scopes: Vec<ResolveScope> = serde_json::from_value(header["scopes"].clone()).unwrap();
    let resolver = make_module_resolver(root, &scopes).unwrap();
    let mut out = String::new();
    for (index, line) in dump.lines().enumerate() {
        let entry: Value = serde_json::from_str(line).unwrap();
        let answered = if index == 0 {
            entry.clone()
        } else {
            let file = entry["file"].as_str().unwrap();
            let text = read(root, file).unwrap();
            let (facts, resolutions) = support::parity::answer(&resolver, file, &text).unwrap();
            json!({ "file": file, "facts": facts, "resolutions": resolutions })
        };
        if answered == entry {
            out.push_str(line);
        } else {
            out.push_str(&answered.to_string());
        }
        out.push('\n');
    }
    out
}

#[test]
fn an_unresolved_package_is_one_nothing_can_install() {
    let dump = include_str!("fixtures/corpus/expected.jsonl");
    let mut packages = 0;
    for line in dump.lines().skip(1) {
        let entry: Value = serde_json::from_str(line).unwrap();
        for one in entry["resolutions"].as_array().unwrap() {
            let specifier = one["specifier"].as_str().unwrap();
            if one["unresolved"].is_string() && !specifier.starts_with('.') {
                assert!(specifier.starts_with("@corpus/"), "{specifier}");
                packages += 1;
            }
        }
    }
    assert!(packages > 0);
}

#[test]
fn answers_as_recorded() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/corpus");
    let root = corpus.canonicalize().unwrap();
    let at = corpus.join("expected.jsonl");
    let dump = std::fs::read_to_string(&at).unwrap();
    if updating("UPDATE_CORPUS", |name| std::env::var_os(name)).unwrap() {
        let answered = rewritten(&dump, root.to_str().unwrap());
        if answered != dump {
            std::fs::write(&at, answered).unwrap();
            panic!("{}", rewrote("UPDATE_CORPUS", &[at.display().to_string()]));
        }
    }

    let report =
        support::parity::compare(&dump, Some(root.to_str().unwrap()), &read, true).unwrap();

    assert!(report.files >= 31, "read {} files", report.files);
    assert!(
        report.differences.is_empty(),
        "{}",
        report.differences.join("\n\n")
    );
}
