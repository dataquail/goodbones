//! The files the CLI writes: a starter manifest, an inferred one, a migrated one.

pub(crate) trait FileWriter {
    /// Writes `text` to the absolute path `path`, or answers Node's `String(error)` for
    /// `writeFileSync` (`EACCES: permission denied, open '<path>'`).
    fn write(&self, path: &str, text: &str) -> Result<(), String>;
}
