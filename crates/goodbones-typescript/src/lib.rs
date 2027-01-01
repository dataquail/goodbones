#![forbid(unsafe_code)]
//! The TypeScript language pack, over oxc: the facts `packages/typescript/src/extractor.ts`
//! reads, parsed with `oxc_parser` at the version paired with the oracle's `oxc-parser`, and the
//! targets `resolver.ts` resolves, through `unrs_resolver`, the crate its `unrs-resolver` binds.
//! ADR 3 (`docs/adr/0003-a-rust-engine.md`): this pack was built to answer exactly as the TypeScript
//! one did, including where that looks wrong. What has been fixed since says so where it is: a
//! Svelte component's script blocks are Svelte's to define (`svelte.rs`), and JavaScript and
//! declaration files are source (ADR 5).

mod extract;
mod resolve;
mod svelte;

use goodbones_core::kernel::errors::ScopeInvalid;
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::ports::{
    ExportFix, FactExtractor, Language, ModuleResolver, NameOf, ResolveScope,
};

use oxc_syntax::identifier::is_identifier_name;

pub use extract::{
    EdgeForm, ReadBinding, ReadEdge, ReadExportSite, ReadFacts, ReadMemberSite,
    TypescriptFactExtractor, facts_of_text, parses, read_text, source_facts_of,
};
pub use resolve::{
    Planted, TYPESCRIPT, TypescriptModuleResolver, TypescriptScopeOptions,
    decode_typescript_scope_options, make_module_resolver, npm_package_of,
};
pub use svelte::is_svelte_component;

/// TypeScript, as one language pack behind the core's `Language` port. A host constructs it
/// once, at its composition root.
#[derive(Debug, Clone)]
pub struct TypescriptLanguage {
    extensions: Vec<String>,
    emitted_endings: Vec<String>,
    package_markers: Vec<String>,
    source_roots: Vec<String>,
    extractor: TypescriptFactExtractor,
    reads: resolve::Reads,
}

impl TypescriptLanguage {
    /// The files its resolvers have read, absolute, there or not. The resolver reads the disk
    /// itself, past the `FileSystem` port.
    pub fn resolver_files(&self) -> Vec<String> {
        self.reads.files()
    }

    /// The paths its resolvers have looked for without reading them, absolute, there or not:
    /// every name an import might have led to.
    pub fn resolver_sought(&self) -> Vec<String> {
        self.reads.sought()
    }
}

/// The pack, as `typescriptLanguage()` builds it. The `syntax` matcher a campaign's `syntax`
/// term needs is #172's.
pub fn typescript_language() -> TypescriptLanguage {
    typescript_language_over(Planted::default())
}

/// The pack over the disk with files planted over it.
pub fn typescript_language_over(planted: Planted) -> TypescriptLanguage {
    let owned = |list: &[&str]| list.iter().map(|one| (*one).to_owned()).collect();

    TypescriptLanguage {
        extensions: owned(&[
            ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".svelte",
        ]),
        // What a compiler writes, often beside the source it read.
        emitted_endings: owned(&[".js", ".jsx", ".mjs", ".cjs", ".d.ts", ".d.mts", ".d.cts"]),
        package_markers: owned(&["package.json"]),
        source_roots: owned(&["src"]),
        extractor: TypescriptFactExtractor,
        reads: resolve::Reads::over(planted),
    }
}

impl Language for TypescriptLanguage {
    fn id(&self) -> &str {
        TYPESCRIPT
    }

    fn extensions(&self) -> &[String] {
        &self.extensions
    }

    fn emitted_endings(&self) -> &[String] {
        &self.emitted_endings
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
        &[ExportFix::SubpathNamespaceImport]
    }

    // TypeScript produces every kind, so no manifest that loads in the oracle is refused.
    fn binding_kinds(&self) -> &[BindingKind] {
        &BindingKind::ALL
    }

    fn declaration_kinds(&self) -> &[DeclarationKind] {
        &DeclarationKind::ALL
    }

    // `"/users/{id}": User` is a member, and `export { a as "b/c" }` an export.
    fn may_name(&self, of: NameOf, name: &str) -> bool {
        let is_first = |one: char| matches!(one, '_' | '$') || one.is_alphabetic();
        match of {
            NameOf::Member | NameOf::Export => true,
            NameOf::Call => is_identifier_name(name),
            NameOf::Holder => {
                name.starts_with(is_first)
                    && name
                        .chars()
                        .all(|one| is_first(one) || one.is_alphanumeric())
            }
        }
    }

    fn make_resolver(
        &self,
        repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        resolve::make_recorded_resolver(repo_root, std::slice::from_ref(scope), &self.reads)
            .map(|resolver| Box::new(resolver) as Box<dyn ModuleResolver>)
    }
}
