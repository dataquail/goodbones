//! What a policy can know about one source file, read once (ADR 3, "The fact model").
//!
//! A language pack produces this vocabulary out of its syntax tree, and every host reads it. The
//! serde shapes carry their fields in the order `goodbones facts --json` prints them, with an
//! absent optional key omitted rather than written as `null`.

use std::borrow::Cow;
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
    /// A word of the language that a rule may be about, such as `unsafe`.
    Keywords,
    /// An attribute, by its path.
    Attributes,
    /// A predicate of conditional compilation, by its name.
    Cfg,
    /// A module that a file declares, by its name.
    Modules,
    /// A type that something is implemented for, held by the name of what is.
    Implementations,
    /// A name that a macro is handed at the top level of a file, held by the name of the macro.
    #[serde(rename = "macroNames")]
    MacroNames,
    /// A string, by its value. Only a reading that is asked for them has them
    /// ([`FactExtractor::read_with_literals`](crate::ports::FactExtractor::read_with_literals)).
    Literals,
}

impl MemberSubject {
    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Members => "members",
            Self::Calls => "calls",
            Self::Keywords => "keywords",
            Self::Attributes => "attributes",
            Self::Cfg => "cfg",
            Self::Modules => "modules",
            Self::Implementations => "implementations",
            Self::MacroNames => "macroNames",
            Self::Literals => "literals",
        }
    }
}

/// What a declared or a called name is, below its subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SiteKind {
    /// A member that is a function, or a call of one by its bare name: `f()`.
    Function,
    Field,
    Type,
    Constant,
    /// `x.f()`.
    Method,
    /// `a::f()`.
    Path,
    /// A call of one, or a keyword or a predicate among the tokens of one.
    Macro,
    Block,
    Closure,
    Impl,
    Trait,
    /// An `extern` block.
    Extern,
    /// A keyword in the arguments of an attribute.
    Attribute,
    /// `#![…]`, about what holds it.
    Inner,
    /// `#[…]`, about what follows it.
    Outer,
    /// A name that a `cfg` asks for.
    Predicate,
    /// A module in a file of its own.
    File,
    /// A module written where it is declared.
    Inline,
    /// A string of the code, or of the tokens of a macro.
    Code,
    /// A doc comment.
    Doc,
    /// A string in the value of an attribute: `#[name = "…"]`.
    NameValue,
    /// A string in the arguments of an attribute: `#[name("…")]`.
    List,
}

impl SiteKind {
    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Field => "field",
            Self::Type => "type",
            Self::Constant => "constant",
            Self::Method => "method",
            Self::Path => "path",
            Self::Macro => "macro",
            Self::Block => "block",
            Self::Closure => "closure",
            Self::Impl => "impl",
            Self::Trait => "trait",
            Self::Extern => "extern",
            Self::Attribute => "attribute",
            Self::Inner => "inner",
            Self::Outer => "outer",
            Self::Predicate => "predicate",
            Self::File => "file",
            Self::Inline => "inline",
            Self::Code => "code",
            Self::Doc => "doc",
            Self::NameValue => "nameValue",
            Self::List => "list",
        }
    }
}

/// What a top-level item of a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Function,
    Struct,
    Union,
    Enum,
    Trait,
    Type,
    Constant,
    Static,
    Module,
    Use,
    Impl,
    /// A call of one, such as `thread_local! { … }`.
    Macro,
    MacroDefinition,
    ExternCrate,
    ExternBlock,
    Other,
}

impl ItemKind {
    /// Every kind, in the order the manifest schema lists them.
    pub const ALL: [ItemKind; 16] = [
        Self::Function,
        Self::Struct,
        Self::Union,
        Self::Enum,
        Self::Trait,
        Self::Type,
        Self::Constant,
        Self::Static,
        Self::Module,
        Self::Use,
        Self::Impl,
        Self::Macro,
        Self::MacroDefinition,
        Self::ExternCrate,
        Self::ExternBlock,
        Self::Other,
    ];

    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Struct => "struct",
            Self::Union => "union",
            Self::Enum => "enum",
            Self::Trait => "trait",
            Self::Type => "type",
            Self::Constant => "constant",
            Self::Static => "static",
            Self::Module => "module",
            Self::Use => "use",
            Self::Impl => "impl",
            Self::Macro => "macro",
            Self::MacroDefinition => "macroDefinition",
            Self::ExternCrate => "externCrate",
            Self::ExternBlock => "externBlock",
            Self::Other => "other",
        }
    }
}

/// Who may name an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemVisibility {
    /// A plain `pub`.
    Public,
    /// `pub(…)`.
    Restricted,
    Private,
}

impl ItemVisibility {
    /// The word the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Restricted => "restricted",
            Self::Private => "private",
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
    /// Absent where the pack tells no kinds apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SiteKind>,
}

/// One name of a file that `member_sites` leaves out, since what counts those would count it: one
/// in test code, and every one of a subject that is not `members` or `calls`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub subject: MemberSubject,
    pub name: String,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<DeclarationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SiteKind>,
    /// Under a `#[cfg(test)]` in the file itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
}

/// One top-level item of a file, exported or not. A `use` is one for each name it binds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSite {
    pub name: String,
    pub item: ItemKind,
    /// Absent for an item that has none, such as an `impl`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<ItemVisibility>,
    /// Under a `#[cfg(test)]` in the file itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
}

impl ItemSite {
    /// What a finding is about. An item without a name of its own, such as an `impl` or a `const _`,
    /// has its kind before it, so that a baseline tells it from another of the same name.
    pub fn subject(&self) -> Cow<'_, str> {
        let has_its_own = match self.item {
            ItemKind::Impl | ItemKind::Macro | ItemKind::ExternBlock | ItemKind::Other => false,
            ItemKind::Function
            | ItemKind::Struct
            | ItemKind::Union
            | ItemKind::Enum
            | ItemKind::Trait
            | ItemKind::Type
            | ItemKind::Constant
            | ItemKind::Static
            | ItemKind::Module
            | ItemKind::Use
            | ItemKind::MacroDefinition
            | ItemKind::ExternCrate => self.name != "_" && self.name != "*",
        };
        if has_its_own {
            Cow::Borrowed(&self.name)
        } else {
            Cow::Owned(format!("{} {}", self.item.as_str(), self.name))
        }
    }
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
    /// In source order. Only a pack whose vocabulary has them fills these two.
    pub sites: Vec<Site>,
    /// In source order; top-level statements only.
    pub items: Vec<ItemSite>,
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
