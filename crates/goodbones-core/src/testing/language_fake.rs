//! A language pack in memory: the TypeScript pack's description of itself, with a fake extractor
//! for its probes and a fake resolver for every scope.

use crate::kernel::errors::ScopeInvalid;
use crate::kernel::facts::{BindingKind, DeclarationKind};
use crate::kernel::js_regex::JsRegex;
use crate::ports::{
    ExportFix, FactExtractor, Language, ModuleResolver, ResolveScope, ResolvedTarget, StatedTarget,
};
use crate::testing::fact_extractor_fake::FactExtractorFake;
use crate::testing::module_resolver_fake::{ModuleResolverFake, target_of_path};

#[derive(Debug, Clone)]
pub struct LanguageFake {
    id: String,
    extensions: Vec<String>,
    ignored: Vec<JsRegex>,
    markers: Vec<String>,
    roots: Vec<String>,
    fixes: Vec<ExportFix>,
    bindings: Vec<BindingKind>,
    declarations: Vec<DeclarationKind>,
    extractor: FactExtractorFake,
    resolver: ModuleResolverFake,
}

impl LanguageFake {
    /// `typescript`, over `.ts` files, producing every kind, its probes read by `extractor` and
    /// every scope resolved by `resolver`.
    pub fn typescript(extractor: FactExtractorFake, resolver: ModuleResolverFake) -> Self {
        Self {
            id: "typescript".to_owned(),
            extensions: vec![".ts".to_owned()],
            ignored: Vec::new(),
            markers: vec!["package.json".to_owned()],
            roots: vec!["src".to_owned()],
            fixes: vec![ExportFix::SubpathNamespaceImport],
            bindings: BindingKind::ALL.to_vec(),
            declarations: DeclarationKind::ALL.to_vec(),
            extractor,
            resolver,
        }
    }
}

impl Language for LanguageFake {
    fn id(&self) -> &str {
        &self.id
    }
    fn extensions(&self) -> &[String] {
        &self.extensions
    }
    fn ignored_files(&self) -> &[JsRegex] {
        &self.ignored
    }
    fn package_markers(&self) -> &[String] {
        &self.markers
    }
    fn source_roots(&self) -> &[String] {
        &self.roots
    }
    fn extractor(&self) -> &dyn FactExtractor {
        &self.extractor
    }
    fn fixes(&self) -> &[ExportFix] {
        &self.fixes
    }
    fn binding_kinds(&self) -> &[BindingKind] {
        &self.bindings
    }
    fn declaration_kinds(&self) -> &[DeclarationKind] {
        &self.declarations
    }
    fn make_resolver(
        &self,
        _repo_root: &str,
        _scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid> {
        Ok(Box::new(self.resolver.clone()))
    }
    fn stated_target(&self, stated: StatedTarget<'_>) -> Result<ResolvedTarget, String> {
        match stated {
            StatedTarget::File(path) => Ok(target_of_path(path)),
            StatedTarget::External { package, path } => Ok(target_of_path(&format!(
                "node_modules/{package}/{}",
                path.unwrap_or("index.js")
            ))),
            StatedTarget::Builtin(name) if name.starts_with("node:") => Ok(target_of_path(name)),
            StatedTarget::Builtin(name) => Err(format!("`{name}` is no builtin")),
        }
    }
}
