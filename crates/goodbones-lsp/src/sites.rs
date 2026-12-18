//! Where in a file each fact was written. The core is position-free; a pack keeps a span on every
//! fact for this host (ADR 3), and the host asks the pack of a file's language for them.

use goodbones_core::kernel::facts::BindingKind;

/// A byte range in the file's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteBinding {
    pub symbol: String,
    pub kind: BindingKind,
    /// Empty for a form that binds no name.
    pub local: String,
    pub span: Span,
}

/// One place that names a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteEdge {
    pub specifier: String,
    /// Whether the edge is an `import` declaration: the one form an `exports` fix rewrites.
    pub rewritable: bool,
    pub span: Span,
    pub bindings: Vec<SiteBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteName {
    pub name: String,
    pub span: Span,
}

/// A file's facts, each where it was written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sites {
    pub edges: Vec<SiteEdge>,
    pub member_sites: Vec<SiteName>,
    pub export_sites: Vec<SiteName>,
}

/// What a language pack offers this host: the facts of a file with their positions. A file of a
/// language with no reader is placed at its first line.
pub trait SiteReader {
    /// `None` when the file is not of this reader's language.
    fn sites_of(&self, file: &str, text: &str) -> Option<Sites>;
}

/// The first reader that reads the file, or nothing.
pub fn sites_of(readers: &[&dyn SiteReader], file: &str, text: &str) -> Sites {
    readers
        .iter()
        .find_map(|reader| reader.sites_of(file, text))
        .unwrap_or_default()
}
