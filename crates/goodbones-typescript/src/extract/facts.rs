//! The facts of one program, each with the span it was read at: what `read` collects and
//! `exports` answers in.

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
}
