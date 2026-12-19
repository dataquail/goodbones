//! Where in the manifest a value was written. A decode error that names a line is something an
//! editor can jump to; the reader that parsed the file knows the lines, the decoder knows the
//! path, and a locator is how the second asks the first.

use std::fmt;
use std::rc::Rc;

use crate::kernel::value::json_quote;

/// One step into the manifest: an object key or an array index.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Segment {
    Key(String),
    Index(usize),
}

impl Segment {
    /// The segment as JavaScript's `String(segment)` reads it, which is how a path is matched
    /// against a document's keys.
    pub fn as_key(&self) -> String {
        match self {
            Segment::Key(key) => key.clone(),
            Segment::Index(index) => index.to_string(),
        }
    }
}

impl From<&str> for Segment {
    fn from(key: &str) -> Self {
        Segment::Key(key.to_owned())
    }
}

impl From<String> for Segment {
    fn from(key: String) -> Self {
        Segment::Key(key)
    }
}

impl From<usize> for Segment {
    fn from(index: usize) -> Self {
        Segment::Index(index)
    }
}

impl fmt::Display for Segment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_key())
    }
}

/// A path into the manifest, root first.
pub type ManifestPath = Vec<Segment>;

/// Builds a path from keys and indices, as an array: `manifest_path!["tree", "src/", 0usize]`.
#[macro_export]
macro_rules! manifest_path {
    ($($segment:expr),* $(,)?) => {
        [$($crate::kernel::manifest_path::Segment::from($segment)),*]
    };
}

/// A 1-based line and column, and the file when it is not the manifest itself (a file the
/// manifest `include`d, relative to the manifest's own directory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestPosition {
    pub line: usize,
    pub column: usize,
    pub file: Option<String>,
}

/// Answers with the position of the value at a path, or of its nearest ancestor that exists, or
/// `None` when the source has no positions to give.
pub type ManifestLocator = Rc<dyn Fn(&[Segment]) -> Option<ManifestPosition>>;

fn is_identifier(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' || first == '$' => {}
        _ => return false,
    }
    chars.all(|one| one.is_ascii_alphanumeric() || one == '_' || one == '$')
}

/// `tree["~/core/"].members[0].subject`: dotted where a key reads as a name, bracketed where it
/// does not, `(root)` for the empty path.
pub fn render_manifest_path(path: &[Segment]) -> String {
    if path.is_empty() {
        return "(root)".to_owned();
    }
    let mut out = String::new();
    for (index, segment) in path.iter().enumerate() {
        match segment {
            Segment::Index(at) => {
                out.push('[');
                out.push_str(&at.to_string());
                out.push(']');
            }
            Segment::Key(key) if is_identifier(key) => {
                if index > 0 {
                    out.push('.');
                }
                out.push_str(key);
            }
            Segment::Key(key) => {
                out.push('[');
                out.push_str(&json_quote(key));
                out.push(']');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::render_manifest_path;

    #[test]
    fn renders_as_the_typescript_engine_does() {
        assert_eq!(render_manifest_path(&[]), "(root)");
        assert_eq!(
            render_manifest_path(&manifest_path![
                "tree", "~/core/", "members", 0usize, "subject"
            ]),
            "tree[\"~/core/\"].members[0].subject"
        );
        assert_eq!(render_manifest_path(&manifest_path!["$schema"]), "$schema");
        assert_eq!(render_manifest_path(&manifest_path!["0"]), "[\"0\"]");
    }
}
