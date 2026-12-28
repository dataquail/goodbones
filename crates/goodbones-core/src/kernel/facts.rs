//! What a policy can know about one source file, read once (ADR 3, "The fact model").
//!
//! A language pack produces this vocabulary out of its syntax tree, and every host reads it. The
//! serde shapes carry their fields in the order `goodbones facts --json` prints them, with an
//! absent optional key omitted rather than written as `null`.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Which binding form an import site used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BindingKind {
    Named,
    Default,
    Namespace,
}

impl BindingKind {
    /// Every kind, in the order the manifest schema lists them.
    pub const ALL: [BindingKind; 3] = [Self::Named, Self::Default, Self::Namespace];

    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Named => "named",
            Self::Default => "default",
            Self::Namespace => "namespace",
        }
    }
}

/// What a name was declared as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclarationKind {
    Function,
    Class,
    Variable,
    Type,
    Interface,
    Enum,
    Expression,
    Other,
}

impl DeclarationKind {
    /// Every kind, in the order the manifest schema lists them.
    pub const ALL: [DeclarationKind; 8] = [
        Self::Function,
        Self::Class,
        Self::Variable,
        Self::Type,
        Self::Interface,
        Self::Enum,
        Self::Expression,
        Self::Other,
    ];

    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Class => "class",
            Self::Variable => "variable",
            Self::Type => "type",
            Self::Interface => "interface",
            Self::Enum => "enum",
            Self::Expression => "expression",
            Self::Other => "other",
        }
    }
}

/// What kind of name a `members` rule is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberSubject {
    Members,
    Calls,
}

impl MemberSubject {
    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Members => "members",
            Self::Calls => "calls",
        }
    }
}

/// One name pulled across one import edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub symbol: String,
    pub kind: BindingKind,
    /// The name the binding is known by in the importing file; absent for a form that binds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
}

/// One declared or called name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberSite {
    pub file: String,
    pub subject: MemberSubject,
    pub name: String,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<DeclarationKind>,
}

/// One name a file offers at its top level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportSite {
    pub file: String,
    pub name: String,
    pub kind: BindingKind,
    pub declares: DeclarationKind,
    pub reexport: bool,
}

/// A fact the pack knows it could not read (ADR 3, "What a pack cannot see is a limit").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    pub reason: String,
    pub line: u32,
    pub column: u32,
    /// Whether what was lost is a path: the pack could name no file and no package for it, so an
    /// import went by unjudged. For the engine alone: no reader of the facts is shown it.
    #[serde(skip)]
    pub lost_path: bool,
}

/// Everything a pack read out of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceFacts {
    /// One entry per import edge, in the order first written, each once.
    pub specifiers: Vec<String>,
    /// The names pulled across each edge, keyed by specifier, in the order first written.
    pub bindings: IndexMap<String, Vec<Binding>>,
    pub member_sites: Vec<MemberSite>,
    /// In source order; the file's whole surface, top-level statements only.
    pub export_sites: Vec<ExportSite>,
    /// What the pack could not read. The TypeScript pack never fills it.
    pub limits: Vec<Limit>,
    /// How often each specifier is written that is written more than once.
    pub repeated: BTreeMap<String, usize>,
}

impl SourceFacts {
    /// One place that names a module, and what it pulls across.
    pub fn add_edge(&mut self, specifier: &str, bindings: impl IntoIterator<Item = Binding>) {
        if let Some(found) = self.bindings.get_mut(specifier) {
            found.extend(bindings);
            *self.repeated.entry(specifier.to_owned()).or_insert(1) += 1;
        } else {
            self.specifiers.push(specifier.to_owned());
            self.bindings
                .insert(specifier.to_owned(), bindings.into_iter().collect());
        }
    }

    /// How many places name a specifier the file has.
    pub fn times(&self, specifier: &str) -> usize {
        self.repeated.get(specifier).copied().unwrap_or(1)
    }
}
