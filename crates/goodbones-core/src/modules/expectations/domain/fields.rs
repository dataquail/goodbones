//! What the codecs of a file of expectations share: the shapes of its fields, and what is wrong
//! with a path in one.

use crate::kernel::manifest_path::ManifestPath;
use crate::kernel::paths;
use crate::kernel::value::{Value, json_quote};
use crate::modules::manifest::domain::schema::{Field, Refinement, Schema, described, required};

pub(super) type Issues = Vec<(ManifestPath, String)>;

/// Why a path would match no rule as it is written, whatever it names.
pub(super) fn stray(path: &str) -> Option<String> {
    let detail = if path.is_empty() {
        "a path is not empty".to_owned()
    } else if path.contains('\\') {
        format!("{} has a backslash", json_quote(path))
    } else if path == ".." || path.starts_with("../") {
        format!(
            "{} leaves the repository: paths are from the repository root, not from `from`",
            json_quote(path)
        )
    } else if path.starts_with('/') {
        format!("{} is outside the repository", json_quote(path))
    } else if paths::normalize(path) != path {
        format!(
            "{} is not normalized ({})",
            json_quote(path),
            json_quote(&paths::normalize(path))
        )
    } else {
        return None;
    };
    Some(format!(
        "{detail}. Rules match repo-relative paths, with forward slashes."
    ))
}

pub(super) fn stray_at(at: ManifestPath, path: &str, issues: &mut Issues) {
    if let Some(detail) = stray(path) {
        issues.push((at, detail));
    }
}

pub(super) fn filtered(schema: Schema, filter: fn(&Value) -> Issues) -> Schema {
    Schema::Refine(Box::new(schema), Refinement::Filter(filter))
}

pub(super) fn some_text() -> Schema {
    Schema::Refine(Box::new(Schema::String), Refinement::MinLength(1))
}

pub(super) fn array(item: Schema) -> Schema {
    Schema::Array(Box::new(item))
}

pub(super) fn name() -> Field {
    required(
        "name",
        described(
            "What is expected, in words. A failure prints it.",
            some_text(),
        ),
    )
}
