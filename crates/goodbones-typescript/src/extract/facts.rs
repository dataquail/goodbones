//! The facts of one program, each with the span it was read at: what `read` collects and
//! `exports` answers in.

use std::collections::HashSet;

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind, MemberSubject};
use oxc_span::Span;

/// The syntactic form an edge was written in. Only an `import` declaration can be rewritten by
/// an `exports` fix; the rest are reported and left as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeForm {
    Import,
    Export,
    ImportEquals,
    ImportExpression,
    Require,
}

/// One binding, with the span it was declared at. `local` is empty for a form that binds no
/// name (`import("m")`, `require("m")`, `export * from "m"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadBinding {
    pub symbol: String,
    pub kind: BindingKind,
    pub local: String,
    pub span: Span,
}

/// One place in the source that names a module. The same specifier written twice is two edges
/// here and one in `SourceFacts::specifiers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadEdge {
    pub specifier: String,
    pub form: EdgeForm,
    pub span: Span,
    pub bindings: Vec<ReadBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMemberSite {
    pub subject: MemberSubject,
    pub name: String,
    pub in_: Option<String>,
    pub declares: Option<DeclarationKind>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadExportSite {
    pub name: String,
    pub kind: BindingKind,
    pub declares: DeclarationKind,
    pub reexport: bool,
    pub span: Span,
}

/// Every fact in one program, with the span each came from: what a host that reports at a
/// position needs (the language server), and what the core, which is position-free, never sees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadFacts {
    pub edges: Vec<ReadEdge>,
    pub member_sites: Vec<ReadMemberSite>,
    pub export_sites: Vec<ReadExportSite>,
    /// The text was refused by every parse it is given, or a script of a component was that is
    /// certainly the component's own.
    pub unparsed: bool,
    /// A script of a component was refused, or lacks a tag, that may be its own or none at all.
    pub unsure: bool,
}

/// What a fact is known again by: its kind, its place and its name. What it is said to declare is
/// left out, since that depends on how much of the text around it was read.
trait Known {
    fn key(&self) -> String;
}

impl Known for ReadEdge {
    fn key(&self) -> String {
        format!("edge {:?} {:?} {}", self.form, self.span, self.specifier)
    }
}

impl Known for ReadMemberSite {
    fn key(&self) -> String {
        format!("member {:?} {:?} {}", self.subject, self.span, self.name)
    }
}

impl Known for ReadExportSite {
    fn key(&self) -> String {
        format!("export {:?} {:?} {}", self.kind, self.span, self.name)
    }
}

impl ReadFacts {
    /// The same facts of a text that stands `by` bytes further on.
    pub(super) fn moved(mut self, by: usize) -> Self {
        // A span counts in `u32`, and oxc reads no text that is longer.
        let by = u32::try_from(by).unwrap_or(u32::MAX);
        let edges = self.edges.iter_mut().flat_map(|edge| {
            edge.bindings
                .iter_mut()
                .map(|one| &mut one.span)
                .chain([&mut edge.span])
        });
        let sites = self.member_sites.iter_mut().map(|site| &mut site.span);
        let exports = self.export_sites.iter_mut().map(|site| &mut site.span);

        for span in edges.chain(sites).chain(exports) {
            *span = Span::new(span.start.saturating_add(by), span.end.saturating_add(by));
        }
        self
    }

    /// Adds the other's facts, but for those that are in `seen`.
    pub(super) fn add(&mut self, other: Self, seen: &HashSet<String>) {
        fn new<T: Known>(facts: Vec<T>, seen: &HashSet<String>) -> impl Iterator<Item = T> {
            facts
                .into_iter()
                .filter(|fact| seen.is_empty() || !seen.contains(&fact.key()))
        }

        self.edges.extend(new(other.edges, seen));
        self.member_sites.extend(new(other.member_sites, seen));
        self.export_sites.extend(new(other.export_sites, seen));
    }

    /// Each fact as `add` knows it again.
    pub(super) fn keys(&self) -> impl Iterator<Item = String> {
        let edges = self.edges.iter().map(Known::key);
        let sites = self.member_sites.iter().map(Known::key);
        let exports = self.export_sites.iter().map(Known::key);

        edges.chain(sites).chain(exports)
    }
}
