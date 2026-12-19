//! The names a manifest may have.

/// In discovery order. A repository with none is told all four; one with more than one is
/// refused, so nobody edits the wrong file for a week.
pub const MANIFEST_FILENAMES: [&str; 4] = [
    "architecture.yaml",
    "architecture.yml",
    "architecture.json",
    "architecture.config.mjs",
];
