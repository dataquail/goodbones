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
/// which needs to know the characters of the line that are two UTF-16 units. A file may be one line
/// with a name at every few characters, so a line is counted once and not for each position in it.
#[derive(Debug, Clone)]
pub struct LineTable {
    lines: Vec<Line>,
}

#[derive(Debug, Clone)]
struct Line {
    /// In characters.
    length: usize,
    /// The characters of two units, by their place in the line.
    wide: Vec<usize>,
}

impl LineTable {
    pub fn new(text: &str) -> Self {
        Self {
            lines: text
                .split('\n')
                .map(|line| Line {
                    length: line.chars().count(),
                    wide: line
                        .chars()
                        .enumerate()
                        .filter(|(_, one)| one.len_utf16() > 1)
                        .map(|(at, _)| at)
                        .collect(),
                })
                .collect(),
        }
    }

    pub fn position(&self, start: proc_macro2::LineColumn) -> Position {
        let line = start.line.max(1);
        let units = self.lines.get(line - 1).map_or(start.column, |line| {
            let before = start.column.min(line.length);
            before + line.wide.partition_point(|at| *at < before)
        });
        Position {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            column: u32::try_from(units + 1).unwrap_or(u32::MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LineTable, inside, is_under, join, parent};

    #[test]
    fn a_column_counts_utf_16_units() {
        let lines = LineTable::new("ab\na\u{1f600}é\u{1f600}b\n");
        for (line, column, expected) in [
            (1, 0, (1, 1)),
            (1, 9, (1, 3)),
            (2, 1, (2, 2)),
            (2, 2, (2, 4)),
            (2, 3, (2, 5)),
            (2, 4, (2, 7)),
            (2, 5, (2, 8)),
            (9, 4, (9, 5)),
        ] {
            let at = lines.position(proc_macro2::LineColumn { line, column });
            assert_eq!((at.line, at.column), expected);
        }
    }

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
