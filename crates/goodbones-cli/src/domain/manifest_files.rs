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

#[cfg(test)]
mod tests {
    use super::present_manifests;

    #[test]
    fn it_names_the_manifests_present_in_discovery_order() {
        assert_eq!(
            present_manifests(|name| name == "architecture.json" || name == "architecture.yaml"),
            ["architecture.yaml", "architecture.json"]
        );
        assert!(present_manifests(|_| false).is_empty());
    }
}
