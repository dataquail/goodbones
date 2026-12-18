//! Sibling-parity rules ask whether another file exists, and the loader reads the manifest, its
//! includes and the baseline. A port keeps each testable without a tree on disk.

/// The repository's files, by repo-relative path (or, for the manifest reader, any path the
/// host hands in).
pub trait FileSystem {
    fn exists(&self, path: &str) -> bool;
    /// The file's text, or `None` when it is absent or unreadable.
    fn read_text(&self, path: &str) -> Option<String>;
    /// The names in a folder, sorted. Empty when the folder is absent.
    fn list(&self, dir: &str) -> Vec<String>;
}
