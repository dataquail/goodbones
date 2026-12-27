//! The Rust pack as a host that lives long holds it. The pack's facts are read over an index of
//! the whole Cargo workspace — every module's file and what it declares — so an edit to one file
//! can move another's facts, and a pack belongs to one state of the tree. This holds the pack of
//! the current state behind the one `Language` the policy was loaded with, and replaces it when
//! the index has moved.

use std::cell::RefCell;
use std::rc::Rc;

use goodbones_core::kernel::errors::ScopeInvalid;
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::kernel::paths;
use goodbones_core::ports::{
    ExportFix, Extraction, FactExtractor, FileSystem, Language, ModuleResolver, NameOf,
    ResolveScope, Vocabulary,
};
use goodbones_rust::{
    DEFAULT_MANIFEST, IndexUnreadable, Literals, Position, ReadFacts, RustLanguage, WorkspaceIndex,
    decode_rust_scope_options, parses, rust_language,
};

use crate::sites::{Placed, SiteBinding, SiteEdge, SiteReader, Sites, Span};
use crate::text::LineIndex;
use crate::text::is_or_holds;

pub(crate) struct RustPack<'fs> {
    file_system: &'fs dyn FileSystem,
    /// Answers what no tree changes: the extensions, the kinds.
    shape: RustLanguage<'fs>,
    held: RefCell<Rc<RustLanguage<'fs>>>,
    /// Each workspace manifest an index was read from, and what it gave, in the order they were
    /// first asked for: a file two indexes hold is read over the first.
    asked: RefCell<Vec<(String, Given)>>,
    /// The manifests the scopes of the policy loaded last name, in their order.
    scoped: RefCell<Vec<String>>,
}

/// An index, or why there is none.
type Given = Result<Rc<WorkspaceIndex>, String>;

/// Whether the pack reads a file: a Rust source, or a `Cargo.toml`.
pub(crate) fn is_rust_input(file: &str) -> bool {
    is_rust(file) || paths::basename(file) == DEFAULT_MANIFEST
}

pub(crate) fn is_rust(file: &str) -> bool {
    paths::extname(file) == ".rs"
}

fn given(index: &Result<Rc<WorkspaceIndex>, IndexUnreadable>) -> Given {
    index.as_ref().map(Rc::clone).map_err(ToString::to_string)
}

impl<'fs> RustPack<'fs> {
    pub(crate) fn new(file_system: &'fs dyn FileSystem) -> Self {
        Self {
            file_system,
            shape: rust_language(file_system),
            held: RefCell::new(Rc::new(rust_language(file_system))),
            asked: RefCell::new(Vec::new()),
            scoped: RefCell::new(Vec::new()),
        }
    }

    fn held(&self) -> Rc<RustLanguage<'fs>> {
        Rc::clone(&self.held.borrow())
    }

    /// The index read from a workspace manifest, in the tree's current state.
    pub(crate) fn index(&self, manifest: &str) -> Result<Rc<WorkspaceIndex>, IndexUnreadable> {
        let index = self.held().rust_extractor().index(manifest);
        let mut asked = self.asked.borrow_mut();
        if !asked.iter().any(|(one, _)| one == manifest) {
            asked.push((manifest.to_owned(), given(&index)));
        }
        index
    }

    /// Whether anything read so far came from a workspace index.
    pub(crate) fn is_asked(&self) -> bool {
        !self.asked.borrow().is_empty()
    }

    /// Reads every index asked for again, and holds the new ones when one of them moved: the
    /// facts and the resolvers made from the old ones are then out of date.
    pub(crate) fn refresh(&self) -> bool {
        let fresh = rust_language(self.file_system);
        let now: Vec<(String, Given)> = self
            .asked
            .borrow()
            .iter()
            .map(|(manifest, _)| {
                let index = fresh.rust_extractor().index(manifest);
                (manifest.clone(), given(&index))
            })
            .collect();
        if now == *self.asked.borrow() {
            return false;
        }
        *self.held.borrow_mut() = Rc::new(fresh);
        *self.asked.borrow_mut() = now;
        true
    }

    /// A policy is about to be loaded: its scopes are to be named again.
    pub(crate) fn loading(&self) {
        self.scoped.borrow_mut().clear();
    }

    /// Whether the indexes read so far are those the policy just loaded names, in its order, with
    /// at most the default one and the cargo family's after them. When not, they are all
    /// forgotten: a file would be read over an index nothing names any more, so what came from
    /// them, the policy's resolvers included, is to be made again.
    pub(crate) fn holds_only(&self, cargo: Option<&str>) -> bool {
        let scoped = self.scoped.borrow();
        let rust = !scoped.is_empty();
        let kept = {
            let asked = self.asked.borrow();
            let mut names = asked.iter().map(|(one, _)| one.as_str());
            scoped.iter().all(|one| names.next() == Some(one))
                && names.all(|one| (rust && one == DEFAULT_MANIFEST) || Some(one) == cargo)
        };
        if !kept {
            *self.held.borrow_mut() = Rc::new(rust_language(self.file_system));
            self.asked.borrow_mut().clear();
        }
        kept
    }

    /// The folder of each crate the indexes hold, repo-relative.
    fn crate_dirs(&self) -> Vec<String> {
        self.asked
            .borrow()
            .iter()
            .filter_map(|(_, index)| index.as_ref().ok())
            .flat_map(|index| index.crates.iter().map(|one| one.dir.clone()))
            .collect()
    }

    /// Whether a folder is a crate's, or holds one.
    pub(crate) fn holds_a_crate(&self, folder: &str) -> bool {
        self.crate_dirs().iter().any(|dir| is_or_holds(folder, dir))
    }

    /// Whether a path is in the `target` a build fills: one beside a `Cargo.toml`, which a crate
    /// that happens to be named `target` is not.
    pub(crate) fn is_build_output(&self, path: &str) -> bool {
        if !self.is_asked() {
            return false;
        }
        let crates = self.crate_dirs();
        // Under the innermost crate there is, if any: what is above it was written by hand.
        let own = crates
            .iter()
            .filter(|dir| !dir.is_empty() && is_or_holds(dir, path))
            .map(String::len)
            .max()
            .unwrap_or(0);
        path.match_indices("target")
            .filter(|(at, _)| *at >= own)
            .any(|(at, name)| {
                let before = path.get(..at).unwrap_or("");
                let after = path.get(at + name.len()..).unwrap_or("");
                (before.is_empty() || before.ends_with('/'))
                    && (after.is_empty() || after.starts_with('/'))
                    && self
                        .file_system
                        .exists(&format!("{before}{DEFAULT_MANIFEST}"))
            })
    }

    fn read_facts(&self, file: &str, text: &str, literals: Literals) -> ReadFacts {
        // A file no other index places is read over the default one.
        let _ = self.index(DEFAULT_MANIFEST);
        let held = self.held();
        let extractor = held.rust_extractor();
        match literals {
            Literals::Left => extractor.read_facts(file, text),
            Literals::Read => extractor.read_facts_with_literals(file, text),
        }
    }
}

impl FactExtractor for RustPack<'_> {
    fn read(&self, file: &str, text: &str) -> Extraction {
        goodbones_rust::extraction_of(&self.read_facts(file, text, Literals::Left))
    }

    fn read_with_literals(&self, file: &str, text: &str) -> Extraction {
        goodbones_rust::extraction_of(&self.read_facts(file, text, Literals::Read))
    }
}

impl Language for RustPack<'_> {
    fn id(&self) -> &str {
        self.shape.id()
    }

    fn extensions(&self) -> &[String] {
        self.shape.extensions()
    }

    fn emitted_endings(&self) -> &[String] {
        self.shape.emitted_endings()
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

    fn vocabulary(&self) -> Vocabulary {
        self.shape.vocabulary()
    }

    fn may_name(&self, of: NameOf, name: &str) -> bool {
        self.shape.may_name(of, name)
    }

    fn make_resolver(
        &self,
        repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        if let Ok(options) = decode_rust_scope_options(scope) {
            let mut scoped = self.scoped.borrow_mut();
            if !scoped.contains(&options.manifest) {
                scoped.push(options.manifest.clone());
            }
            let _ = self.index(&options.manifest);
        }
        self.held().make_resolver(repo_root, scope)
    }
}

/// The byte offsets a file's positions stand for, and the path written at each.
struct Written<'t> {
    text: &'t str,
    lines: LineIndex<'t>,
}

impl<'t> Written<'t> {
    fn new(text: &'t str) -> Self {
        let lines = LineIndex::new(text);
        Self { text, lines }
    }

    /// The byte that a position is at: 1-based, its column in UTF-16 units.
    fn at(&self, position: Position) -> usize {
        let from_0 = |one: u32| usize::try_from(one).unwrap_or(1).max(1) - 1;
        self.lines
            .offset(from_0(position.line), from_0(position.column))
    }

    /// From a position to the end of the path there.
    fn span(&self, position: Position) -> Span {
        let at = self.at(position);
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
    fn sites_of(&self, file: &str, text: &str, with_literals: bool) -> Option<Sites> {
        if !is_rust(file) {
            return None;
        }
        let literals = if with_literals {
            Literals::Read
        } else {
            Literals::Left
        };
        let read = self.read_facts(file, text, literals);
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
                                path: binding.path,
                                glob: binding.glob,
                                declares: binding.declares,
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
            sites: read
                .sites
                .into_iter()
                .map(|one| Placed {
                    span: match one.end {
                        None => written.span(one.position),
                        Some(end) => Span {
                            start: written.at(one.position),
                            end: written.at(end),
                        },
                    },
                    site: one.site,
                })
                .collect(),
            items: read
                .items
                .into_iter()
                .map(|one| Placed {
                    span: written.span(one.position),
                    site: one.site,
                })
                .collect(),
            reads_paths: true,
        })
    }

    fn parses(&self, file: &str, text: &str) -> Option<bool> {
        is_rust_input(file).then(|| parses(file, text))
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::js_regex::JsRegex;
    use goodbones_core::ports::{Language, ResolveScope};

    use goodbones_rust::Literals;

    use super::RustPack;
    use crate::overlay::Overlay;
    use crate::sites::SiteReader as _;

    fn scope(manifest: &str) -> ResolveScope {
        ResolveScope {
            files: JsRegex::new("").unwrap(),
            language: "rust".to_owned(),
            options: Some(serde_json::json!({ "manifest": manifest })),
        }
    }

    /// They may be very many, and a file that no rule reads them in is to cost what it did.
    #[test]
    fn strings_are_placed_only_where_they_are_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let overlay = Overlay::new(&dir.path().to_string_lossy());
        let pack = RustPack::new(&overlay);
        let text = "const A: [&str; 2] = [\"é\", \"b\"];";
        let placed = |with_literals| {
            let sites = pack.sites_of("a.rs", text, with_literals).unwrap().sites;
            let spans = sites.iter().map(|one| (one.span.start, one.span.end));
            spans.collect::<Vec<_>>()
        };
        assert_eq!(placed(false), []);
        assert_eq!(placed(true), [(22, 26), (28, 31)]);
    }

    #[test]
    fn an_index_no_scope_names_any_more_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        for at in ["Cargo.toml", "alt/Cargo.toml"] {
            let file = dir.path().join(at);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "[workspace]\nmembers = []\n").unwrap();
        }
        let root = dir.path().to_string_lossy().into_owned();
        let overlay = Overlay::new(&root);
        let pack = RustPack::new(&overlay);
        let load = |manifests: &[&str]| {
            pack.loading();
            for one in manifests {
                pack.make_resolver(&root, &scope(one)).ok().unwrap();
            }
        };
        let asked = || -> Vec<String> {
            let asked = pack.asked.borrow();
            asked.iter().map(|(one, _)| one.clone()).collect()
        };
        load(&["alt/Cargo.toml"]);
        assert!(pack.holds_only(None));
        // A file no scope's index places asks for the default one.
        let _ = pack.read_facts("a.rs", "", Literals::Left);
        load(&["alt/Cargo.toml"]);
        assert!(pack.holds_only(None));
        assert_eq!(asked(), ["alt/Cargo.toml", "Cargo.toml"]);

        load(&["Cargo.toml"]);
        assert!(!pack.holds_only(None));
        load(&["Cargo.toml"]);
        assert!(pack.holds_only(None));
        assert_eq!(asked(), ["Cargo.toml"]);

        load(&[]);
        assert!(pack.holds_only(Some("Cargo.toml")));
        load(&[]);
        assert!(!pack.holds_only(None));
        assert!(!pack.is_asked());
    }
}
