//! What the commands that write a manifest share: the comment that heads one, and which
//! manifests a repository already holds.

use goodbones_core::modules::manifest::domain::file_names::MANIFEST_FILENAMES;

/// The comment that points an editor at the manifest's JSON Schema.
pub(crate) const SCHEMA_HEADER: &str = "# yaml-language-server: $schema=https://dataquail.github.io/goodbones/schema/architecture.schema.json\n";

/// The manifests present, by name, in discovery order, as `exists` answers for each name.
pub(crate) fn present_manifests(exists: impl Fn(&str) -> bool) -> Vec<&'static str> {
    MANIFEST_FILENAMES
        .iter()
        .copied()
        .filter(|name| exists(name))
        .collect()
}

/// Whether a tree holds a manifest to load: the one `config` names, or any discovery looks for,
/// as `exists` answers for a path relative to the tree. A tree with none is no policy, not a
/// broken one: the base of the change that adopts one.
pub(crate) fn holds_manifest(config: Option<&str>, exists: impl Fn(&str) -> bool) -> bool {
    match config {
        Some(named) => exists(named),
        None => !present_manifests(exists).is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::{holds_manifest, present_manifests};

    #[test]
    fn a_tree_holds_the_manifest_named_or_any_discovered() {
        assert!(!holds_manifest(None, |_| false));
        assert!(holds_manifest(None, |name| name == "architecture.json"));
        assert!(!holds_manifest(Some("policy/strict.yml"), |name| {
            name == "architecture.yaml"
        }));
        assert!(holds_manifest(Some("policy/strict.yml"), |name| {
            name == "policy/strict.yml"
        }));
    }

    #[test]
    fn it_names_the_manifests_present_in_discovery_order() {
        assert_eq!(
            present_manifests(|name| name == "architecture.json" || name == "architecture.yaml"),
            ["architecture.yaml", "architecture.json"]
        );
        assert!(present_manifests(|_| false).is_empty());
    }
}
