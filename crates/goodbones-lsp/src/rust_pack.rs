//! The Rust pack as a host that lives long holds it. The pack's facts are read over an index of
//! the whole Cargo workspace — every module's file and what it declares — so an edit to one file
//! can move another's facts, and a pack belongs to one state of the tree. This holds the pack of
//! the current state behind the one `Language` the policy was loaded with, and replaces it when
//! the index has moved.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use goodbones_core::kernel::errors::ScopeInvalid;
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind, SourceFacts};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::paths;
use goodbones_core::ports::{
    ExportFix, FactExtractor, FileSystem, Language, ModuleResolver, ResolveScope,
};
use goodbones_rust::{
    DEFAULT_MANIFEST, IndexUnreadable, Position, ReadFacts, RustLanguage, WorkspaceIndex,
    decode_rust_scope_options, parses, rust_language,
};

use crate::sites::{Placed, SiteBinding, SiteEdge, SiteReader, Sites, Span};

pub struct RustPack<'fs> {
    file_system: &'fs dyn FileSystem,
    /// Answers what no tree changes: the extensions, the kinds.
    shape: RustLanguage<'fs>,
    held: RefCell<Rc<RustLanguage<'fs>>>,
    /// Each workspace manifest the policy reads an index from, and the index it was given; `None`
    /// for one that could not be read.
    asked: RefCell<BTreeMap<String, Option<Rc<WorkspaceIndex>>>>,
}

/// Whether the pack reads a file: a Rust source, or a `Cargo.toml`.
pub fn is_rust_input(file: &str) -> bool {
    is_rust(file) || paths::basename(file) == DEFAULT_MANIFEST
}

pub fn is_rust(file: &str) -> bool {
    paths::extname(file) == ".rs"
}

impl<'fs> RustPack<'fs> {
    pub fn new(file_system: &'fs dyn FileSystem) -> Self {
        Self {
            file_system,
            shape: rust_language(file_system),
            held: RefCell::new(Rc::new(rust_language(file_system))),
            asked: RefCell::new(BTreeMap::new()),
        }
    }

    fn held(&self) -> Rc<RustLanguage<'fs>> {
        Rc::clone(&self.held.borrow())
    }

    /// The index read from a workspace manifest, in the tree's current state.
    pub fn index(&self, manifest: &str) -> Result<Rc<WorkspaceIndex>, IndexUnreadable> {
        let index = self.held().rust_extractor().index(manifest);
        self.asked
            .borrow_mut()
            .entry(manifest.to_owned())
            .or_insert_with(|| index.as_ref().ok().cloned());
        index
    }

    /// Whether anything read so far came from a workspace index.
    pub fn is_asked(&self) -> bool {
        !self.asked.borrow().is_empty()
    }

    /// Reads every index asked for again, and holds the new ones when one of them moved: the
    /// facts and the resolvers made from the old ones are then out of date.
    pub fn refresh(&self) -> bool {
        let fresh = rust_language(self.file_system);
        let now: BTreeMap<String, Option<Rc<WorkspaceIndex>>> = self
            .asked
            .borrow()
            .keys()
            .map(|manifest| {
                (
                    manifest.clone(),
                    fresh.rust_extractor().index(manifest).ok(),
                )
            })
            .collect();
        if now == *self.asked.borrow() {
            return false;
        }
        *self.held.borrow_mut() = Rc::new(fresh);
        *self.asked.borrow_mut() = now;
        true
    }

    fn read(&self, file: &str, text: &str) -> ReadFacts {
        // A file no other index places is read over the default one.
        let _ = self.index(DEFAULT_MANIFEST);
        self.held().rust_extractor().read(file, text)
    }
}

impl FactExtractor for RustPack<'_> {
    fn facts_of(&self, file: &str, text: &str) -> SourceFacts {
        goodbones_rust::source_facts_of(&self.read(file, text))
    }
}

impl Language for RustPack<'_> {
    fn id(&self) -> &str {
        self.shape.id()
    }

    fn extensions(&self) -> &[String] {
        self.shape.extensions()
    }

    fn ignored_files(&self) -> &[JsRegex] {
        self.shape.ignored_files()
    }

    fn package_markers(&self) -> &[String] {
        self.shape.package_markers()
    }

    fn source_roots(&self) -> &[String] {
        self.shape.source_roots()
    }

    fn extractor(&self) -> &dyn FactExtractor {
        self
    }

    fn fixes(&self) -> &[ExportFix] {
        self.shape.fixes()
    }

    fn binding_kinds(&self) -> &[BindingKind] {
        self.shape.binding_kinds()
    }

    fn declaration_kinds(&self) -> &[DeclarationKind] {
        self.shape.declaration_kinds()
    }

    fn make_resolver(
        &self,
        repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        if let Ok(options) = decode_rust_scope_options(scope) {
            let _ = self.index(&options.manifest);
        }
        self.held().make_resolver(repo_root, scope)
    }
}

/// The byte offsets a file's positions stand for, and the path written at each.
struct Written<'t> {
    text: &'t str,
    starts: Vec<usize>,
}

impl<'t> Written<'t> {
    fn new(text: &'t str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        Self { text, starts }
    }

    /// From a position (1-based, its column in UTF-16 units) to the end of the path there.
    fn span(&self, position: Position) -> Span {
        let line = usize::try_from(position.line).unwrap_or(1).max(1) - 1;
        let start = self.starts.get(line).copied().unwrap_or(0);
        let mut units = usize::try_from(position.column).unwrap_or(1).max(1) - 1;
        let rest = self.text.get(start..).unwrap_or("");
        let mut at = start;
        for one in rest.chars() {
            if units == 0 || one == '\n' {
                break;
            }
            units = units.saturating_sub(one.len_utf16());
            at += one.len_utf8();
        }
        let path = self.text.get(at..).unwrap_or("");
        let length = path
            .find(|one: char| !(one.is_alphanumeric() || one == '_' || one == ':'))
            .unwrap_or(path.len());
        // `pub mod x:` is no path: a colon alone ends it.
        let token = path.get(..length).unwrap_or("").trim_end_matches(':');
        Span {
            start: at,
            end: at + token.len().max(1),
        }
    }
}

/// The Rust pack's positions, for the files it reads.
impl SiteReader for RustPack<'_> {
    fn sites_of(&self, file: &str, text: &str) -> Option<Sites> {
        if !is_rust(file) {
            return None;
        }
        let read = self.read(file, text);
        let written = Written::new(text);
        Some(Sites {
            edges: read
                .edges
                .into_iter()
                .map(|edge| {
                    let span = written.span(edge.position);
                    SiteEdge {
                        specifier: edge.specifier,
                        rewritable: false,
                        span,
                        bindings: edge
                            .binding
                            .into_iter()
                            .map(|binding| SiteBinding {
                                symbol: binding.symbol,
                                kind: binding.kind,
                                local: binding.local.unwrap_or_default(),
                                span,
                            })
                            .collect(),
                    }
                })
                .collect(),
            member_sites: read
                .member_sites
                .into_iter()
                .map(|one| Placed {
                    span: written.span(one.position),
                    site: one.site,
                })
                .collect(),
            export_sites: read
                .export_sites
                .into_iter()
                .map(|one| Placed {
                    span: written.span(one.position),
                    site: one.site,
                })
                .collect(),
        })
    }

    fn parses(&self, file: &str, text: &str) -> Option<bool> {
        is_rust_input(file).then(|| parses(file, text))
    }
}
