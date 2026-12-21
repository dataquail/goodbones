//! Primitives the pack's modules share: repo-relative path arithmetic (the repository root is
//! the empty string) and a position in a source text.

use goodbones_core::kernel::paths;

/// `dir/name`, where the repository root is `""`.
pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// The folder holding a repo-relative file, `""` at the root.
pub(crate) fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(at) => path.get(..at).unwrap_or("").to_owned(),
        None => String::new(),
    }
}

/// A repo-relative path normalized, or `None` when it climbs out of the repository.
pub(crate) fn inside(path: &str) -> Option<String> {
    let normal = paths::normalize(path);
    if normal == "." {
        return Some(String::new());
    }
    (!normal.starts_with("..") && !normal.starts_with('/')).then_some(normal)
}

/// Whether `path` is `dir` or lies under it.
pub(crate) fn is_under(path: &str, dir: &str) -> bool {
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A 1-based line and a 1-based column counted in UTF-16 code units, as an editor and the
/// language server count them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

impl Position {
    /// The start of a text.
    pub const START: Position = Position { line: 1, column: 1 };
}

/// Converts proc-macro2's positions (1-based line, 0-based column in chars) to [`Position`]s,
/// which needs the line's text to count UTF-16 units.
#[derive(Debug, Clone)]
pub struct LineTable {
    lines: Vec<String>,
}

impl LineTable {
    pub fn new(text: &str) -> Self {
        Self {
            lines: text.split('\n').map(ToOwned::to_owned).collect(),
        }
    }

    pub fn position(&self, start: proc_macro2::LineColumn) -> Position {
        let line = start.line.max(1);
        let units: usize = self
            .lines
            .get(line - 1)
            .map(|text| {
                text.chars()
                    .take(start.column)
                    .map(char::len_utf16)
                    .sum::<usize>()
            })
            .unwrap_or(start.column);
        Position {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            column: u32::try_from(units + 1).unwrap_or(u32::MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{inside, is_under, join, parent};

    #[test]
    fn it_does_path_arithmetic_from_the_empty_root() {
        assert_eq!(join("", "Cargo.toml"), "Cargo.toml");
        assert_eq!(join("crates/a", "src"), "crates/a/src");
        assert_eq!(parent("Cargo.toml"), "");
        assert_eq!(parent("crates/a/Cargo.toml"), "crates/a");
        assert_eq!(inside("crates/a/../b"), Some("crates/b".to_owned()));
        assert_eq!(inside("crates/../.."), None);
        assert_eq!(inside("crates/.."), Some(String::new()));
        assert!(is_under("crates/a/src/x.rs", "crates/a"));
        assert!(!is_under("crates/ab/src/x.rs", "crates/a"));
        assert!(is_under("x.rs", ""));
    }
}
