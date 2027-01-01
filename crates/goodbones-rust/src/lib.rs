#![forbid(unsafe_code)]
//! The Rust language pack, over syn and the Cargo manifests (ADR 3,
//! `docs/adr/0003-a-rust-engine.md`, "The fact model").
//!
//! - **The workspace index** is read from the `Cargo.toml` files and the sources through the
//!   core's `FileSystem` port, never a `cargo` subprocess, so the index of a ref is read from the
//!   tree git holds there. It belongs to one [`RustLanguage`] (one policy, one tree): the
//!   language server or a base-mode host builds another for another tree.
//! - **Facts** follow ADR 3's rules: `use` leaves and paths of two or more segments, classified
//!   in Rust's scopes, split where the index says a module ends, spelled by crate identity.
//! - **`#[cfg(test)]`**: every item under it is recorded as a limit, since an inline test
//!   module has no path a policy could tell it apart by. Only its names are read, apart from the
//!   others, for a rule with `tests: true`. A file reached through an
//!   out-of-line `#[cfg(test)] mod x;` is read: the declaration is still an edge, and the file's
//!   own items are read with the package's dev-dependencies in its extern prelude, since a
//!   policy tells that file apart by its path.
//! - **Limits** (`facts --json`'s `limits`) carry a 1-based line and a 1-based column counted in
//!   UTF-16 code units. A limit on a `Cargo.toml` is carried by each of its targets' root files.

mod calls;
mod cfgs;
mod declared;
mod extent;
mod groups;
mod items;
mod kernel;
mod literals;
pub mod modules;
mod paths;
pub mod scope;
mod syntax;
mod words;

use std::cell::RefCell;
use std::rc::Rc;

use goodbones_core::kernel::errors::ScopeInvalid;
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind, MemberSubject, SiteKind};
use goodbones_core::ports::{
    ExportFix, Extraction, FactExtractor, FileSystem, Language, ModuleResolver, NameOf,
    ResolveScope, Vocabulary,
};
use indexmap::IndexMap;
use serde_json::Value;

pub use kernel::Position;
use kernel::inside;
pub use modules::facts::domain::read_facts::{
    Literals, ReadEdge, ReadExportSite, ReadFacts, ReadItemSite, ReadLimit, ReadMemberSite,
    ReadSite, source_facts_of,
};
pub use modules::facts::use_cases::read_file_facts::read_file_facts_use_case;
pub use modules::resolve::RustModuleResolver;
use modules::workspace::domain::cargo_manifest::read_cargo_manifest;
pub use modules::workspace::domain::workspace_index::WorkspaceIndex;
pub use modules::workspace::use_cases::read_workspace_index::{
    IndexUnreadable, read_workspace_index_use_case,
};

/// The name a `resolve.scopes` entry selects the pack by.
pub const RUST: &str = "rust";

/// The manifest a scope reads the workspace from when its options name none.
pub const DEFAULT_MANIFEST: &str = "Cargo.toml";

/// A Rust scope's options: `{ manifest?: "<path to a Cargo.toml>" }`, decoded strictly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustScopeOptions {
    pub manifest: String,
}

pub fn decode_rust_scope_options(scope: &ResolveScope) -> Result<RustScopeOptions, ScopeInvalid> {
    let refuse = |detail: String| ScopeInvalid {
        files: scope.files.source().to_owned(),
        language: scope.language.clone(),
        detail,
    };
    let empty = serde_json::Map::new();
    let object = match &scope.options {
        None => &empty,
        Some(Value::Object(object)) => object,
        Some(_) => return Err(refuse("options must be an object".to_owned())),
    };
    let mut options = RustScopeOptions {
        manifest: DEFAULT_MANIFEST.to_owned(),
    };
    for (key, value) in object {
        match (key.as_str(), value) {
            ("manifest", Value::String(path)) => {
                options.manifest = inside(path).ok_or_else(|| {
                    refuse(format!(
                        "`manifest` ({path}) is not a path inside the repository"
                    ))
                })?;
            }
            ("manifest", _) => return Err(refuse("`manifest` must be a string".to_owned())),
            (other, _) => return Err(refuse(format!("`{other}` is not a Rust resolver option"))),
        }
    }
    Ok(options)
}

/// The extractor: the facts of a file, read over the index whose crates hold it.
pub struct RustFactExtractor<'fs> {
    file_system: &'fs dyn FileSystem,
    /// The indexes read so far, by manifest; the default one first once read.
    indexes: RefCell<IndexMap<String, Rc<WorkspaceIndex>>>,
    /// The empty index that stands for a default one that cannot be read. Kept apart from the
    /// ones that were, so that asking for that manifest by name still says why it was not.
    absent: RefCell<Option<Rc<WorkspaceIndex>>>,
}

impl RustFactExtractor<'_> {
    /// The index read from `manifest`, once.
    pub fn index(&self, manifest: &str) -> Result<Rc<WorkspaceIndex>, IndexUnreadable> {
        if let Some(found) = self.indexes.borrow().get(manifest) {
            return Ok(Rc::clone(found));
        }
        let index = Rc::new(read_workspace_index_use_case(self.file_system, manifest)?);
        self.indexes
            .borrow_mut()
            .insert(manifest.to_owned(), Rc::clone(&index));
        Ok(index)
    }

    /// The index a file is read over: the first that places it, else the default one (empty
    /// when the repository has no root `Cargo.toml`).
    pub fn index_for(&self, file: &str) -> Rc<WorkspaceIndex> {
        let absent = self.absent.borrow().clone();
        let default = absent.unwrap_or_else(|| {
            self.index(DEFAULT_MANIFEST).unwrap_or_else(|_| {
                let empty = Rc::new(WorkspaceIndex::default());
                *self.absent.borrow_mut() = Some(Rc::clone(&empty));
                empty
            })
        });
        let placed = self
            .indexes
            .borrow()
            .values()
            .find(|index| index.place_of(file).is_some())
            .cloned();
        placed.unwrap_or(default)
    }

    /// The facts with the position each came from.
    pub fn read_facts(&self, file: &str, text: &str) -> ReadFacts {
        read_file_facts_use_case(&self.index_for(file), file, text, Literals::Left)
    }

    /// Those facts, and every string of the file.
    pub fn read_facts_with_literals(&self, file: &str, text: &str) -> ReadFacts {
        read_file_facts_use_case(&self.index_for(file), file, text, Literals::Read)
    }
}

/// What was read of a file, as the core's port answers it.
pub fn extraction_of(read: &ReadFacts) -> Extraction {
    Extraction {
        facts: source_facts_of(read),
        unparsed: read.unparsed,
        unsure: false,
    }
}

impl FactExtractor for RustFactExtractor<'_> {
    fn read(&self, file: &str, text: &str) -> Extraction {
        extraction_of(&self.read_facts(file, text))
    }

    fn read_with_literals(&self, file: &str, text: &str) -> Extraction {
        extraction_of(&self.read_facts_with_literals(file, text))
    }
}

/// Whether the pack can read a text: a `Cargo.toml`, or a Rust source. One it cannot contributes
/// no facts and declares no modules, which a host that holds a document being typed in must tell
/// from a file that has none.
pub fn parses(file: &str, text: &str) -> bool {
    if goodbones_core::kernel::paths::basename(file) == DEFAULT_MANIFEST {
        read_cargo_manifest(text).is_ok()
    } else {
        syn::parse_file(text).is_ok()
    }
}

/// Rust, as one language pack behind the core's `Language` port, over one tree.
pub struct RustLanguage<'fs> {
    extensions: Vec<String>,
    package_markers: Vec<String>,
    source_roots: Vec<String>,
    extractor: RustFactExtractor<'fs>,
}

/// The pack over the tree a `FileSystem` reads. A host constructs it once per tree, at its
/// composition root.
pub fn rust_language(file_system: &dyn FileSystem) -> RustLanguage<'_> {
    RustLanguage {
        extensions: vec![".rs".to_owned()],
        package_markers: vec!["Cargo.toml".to_owned()],
        source_roots: vec!["src".to_owned()],
        extractor: RustFactExtractor {
            file_system,
            indexes: RefCell::new(IndexMap::new()),
            absent: RefCell::new(None),
        },
    }
}

/// The declaration kinds a Rust file can produce: every one but `expression`.
const DECLARATION_KINDS: [DeclarationKind; 7] = [
    DeclarationKind::Function,
    DeclarationKind::Class,
    DeclarationKind::Variable,
    DeclarationKind::Type,
    DeclarationKind::Interface,
    DeclarationKind::Enum,
    DeclarationKind::Other,
];

/// What an `unsafe` may be of. One in a place that has no word here has no kind.
const UNSAFE: &[SiteKind] = &[
    SiteKind::Function,
    SiteKind::Block,
    SiteKind::Impl,
    SiteKind::Trait,
    SiteKind::Extern,
    SiteKind::Type,
    SiteKind::Attribute,
    SiteKind::Macro,
];

/// What a keyword may be of, whichever it is.
const KEYWORDS: &[SiteKind] = &[
    SiteKind::Function,
    SiteKind::Block,
    SiteKind::Closure,
    SiteKind::Impl,
    SiteKind::Trait,
    SiteKind::Extern,
    SiteKind::Type,
    SiteKind::Attribute,
    SiteKind::Macro,
];

/// What an `async` may be of.
const ASYNC: &[SiteKind] = &[SiteKind::Function, SiteKind::Block, SiteKind::Closure];

/// What a trait and an `impl` block hold.
const HELD: &[SiteKind] = &[SiteKind::Function, SiteKind::Type, SiteKind::Constant];

const VOCABULARY: Vocabulary = Vocabulary {
    subjects: &[
        (
            MemberSubject::Members,
            &[
                SiteKind::Function,
                SiteKind::Field,
                SiteKind::Type,
                SiteKind::Constant,
            ],
        ),
        (
            MemberSubject::Calls,
            &[
                SiteKind::Function,
                SiteKind::Method,
                SiteKind::Path,
                SiteKind::Macro,
                SiteKind::Value,
            ],
        ),
        (MemberSubject::Keywords, KEYWORDS),
        (
            MemberSubject::Attributes,
            &[SiteKind::Inner, SiteKind::Outer],
        ),
        (MemberSubject::Cfg, &[SiteKind::Predicate, SiteKind::Macro]),
        (MemberSubject::Modules, &[SiteKind::File, SiteKind::Inline]),
        (MemberSubject::Implementations, &[]),
        (MemberSubject::MacroNames, &[]),
        (
            MemberSubject::Literals,
            &[
                SiteKind::Code,
                SiteKind::Doc,
                SiteKind::NameValue,
                SiteKind::List,
            ],
        ),
    ],
    keywords: &[("unsafe", UNSAFE), ("async", ASYNC)],
    handed_to_macros: cfgs::TARGETS,
    // An `impl` block's members are of the type it is for, by what this file declares that to be.
    holders: &[
        (
            DeclarationKind::Class,
            &[
                SiteKind::Function,
                SiteKind::Field,
                SiteKind::Type,
                SiteKind::Constant,
            ],
        ),
        (DeclarationKind::Interface, HELD),
        (DeclarationKind::Enum, HELD),
        (DeclarationKind::Type, HELD),
        (DeclarationKind::Other, HELD),
    ],
    items: items::ITEMS,
    build_targets: true,
    paths: true,
};

impl RustLanguage<'_> {
    pub fn rust_extractor(&self) -> &RustFactExtractor<'_> {
        &self.extractor
    }
}

impl Language for RustLanguage<'_> {
    fn id(&self) -> &str {
        RUST
    }

    fn extensions(&self) -> &[String] {
        &self.extensions
    }

    fn emitted_endings(&self) -> &[String] {
        &[]
    }

    fn package_markers(&self) -> &[String] {
        &self.package_markers
    }

    fn source_roots(&self) -> &[String] {
        &self.source_roots
    }

    fn extractor(&self) -> &dyn FactExtractor {
        &self.extractor
    }

    fn fixes(&self) -> &[ExportFix] {
        &[]
    }

    fn binding_kinds(&self) -> &[BindingKind] {
        &[BindingKind::Named, BindingKind::Namespace]
    }

    fn declaration_kinds(&self) -> &[DeclarationKind] {
        &DECLARATION_KINDS
    }

    fn vocabulary(&self) -> Vocabulary {
        VOCABULARY
    }

    fn may_name(&self, of: NameOf, name: &str) -> bool {
        let name = match of {
            // `self()`, `Self(x)` and `m!(crate(x))` are calls too.
            NameOf::Call => {
                let name = name.strip_suffix('!').unwrap_or(name);
                let mut all = name.chars();
                let is_first = |one: char| one == '_' || unicode_ident::is_xid_start(one);
                return name != "_"
                    && all.next().is_some_and(is_first)
                    && all.all(unicode_ident::is_xid_continue);
            }
            // `pub const _`, and the `*` of a glob.
            NameOf::Export if matches!(name, "_" | "*") => return true,
            NameOf::Export | NameOf::Member | NameOf::Holder => name,
        };
        let is_first = |one: char| one == '_' || one.is_alphabetic();
        name != "_"
            && name.starts_with(is_first)
            && name.chars().all(|one| one == '_' || one.is_alphanumeric())
    }

    fn make_resolver(
        &self,
        _repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        let options = decode_rust_scope_options(scope)?;
        let index = self
            .extractor
            .index(&options.manifest)
            .map_err(|error| ScopeInvalid {
                files: scope.files.source().to_owned(),
                language: scope.language.clone(),
                detail: error.to_string(),
            })?;
        Ok(Box::new(RustModuleResolver::new(index)))
    }
}
