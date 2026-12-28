//! Where in a file each fact was written. The core is position-free; a pack keeps a span on every
//! fact for this host (ADR 3), and the host asks the pack of a file's language for them.

use goodbones_core::kernel::facts::{BindingKind, ExportSite, ItemSite, MemberSite, Site};

/// A byte range in the file's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteBinding {
    pub symbol: String,
    pub kind: BindingKind,
    /// Empty for a form that binds no name.
    pub local: String,
    /// As a `Binding` has the two.
    pub path: Option<String>,
    pub glob: bool,
    /// `mod x;`, which takes nothing of the module.
    pub declares: bool,
    pub span: Span,
}

/// One place that names a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteEdge {
    pub specifier: String,
    /// Whether the edge is an `import` declaration: the one form an `exports` fix rewrites.
    pub rewritable: bool,
    pub span: Span,
    pub bindings: Vec<SiteBinding>,
}

/// A fact the core judges, and where it was written: the rule itself says which sites it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed<T> {
    pub site: T,
    pub span: Span,
}

/// A file's facts, each where it was written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_field_names,
    reason = "each field is named as the `SourceFacts` field whose facts it places"
)]
pub(crate) struct Sites {
    pub edges: Vec<SiteEdge>,
    pub member_sites: Vec<Placed<MemberSite>>,
    pub export_sites: Vec<Placed<ExportSite>>,
    pub sites: Vec<Placed<Site>>,
    pub items: Vec<Placed<ItemSite>>,
    pub reads_paths: bool,
}

/// What a language pack offers this host: the facts of a file with their positions. A file of a
/// language with no reader is placed at its first line.
pub(crate) trait SiteReader {
    /// `None` when the file is not of this reader's language. Its strings are many, and are read only
    /// `with_literals`.
    fn sites_of(&self, file: &str, text: &str, with_literals: bool) -> Option<Sites>;
    /// Whether the text parses; `None` as for `sites_of`.
    fn parses(&self, file: &str, text: &str) -> Option<bool>;
}

/// The first reader that reads the file, or nothing.
pub(crate) fn sites_of(
    readers: &[&dyn SiteReader],
    file: &str,
    text: &str,
    with_literals: bool,
) -> Sites {
    readers
        .iter()
        .find_map(|reader| reader.sites_of(file, text, with_literals))
        .unwrap_or_default()
}

/// Whether the first reader that reads the file parses the text; a file of no reader's does.
pub(crate) fn parses(readers: &[&dyn SiteReader], file: &str, text: &str) -> bool {
    readers
        .iter()
        .find_map(|reader| reader.parses(file, text))
        .unwrap_or(true)
}
