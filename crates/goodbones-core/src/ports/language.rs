//! Everything the policy needs from one programming language, behind one port.

use serde::{Deserialize, Serialize};

use crate::kernel::errors::ScopeInvalid;
use crate::kernel::facts::{BindingKind, DeclarationKind};
use crate::kernel::js_regex::JsRegex;
use crate::ports::fact_extractor::FactExtractor;
use crate::ports::module_resolver::{ModuleResolver, ResolvedTarget, StatedTarget};

/// The autofix strategies an `exports` rule may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExportFix {
    #[serde(rename = "subpath-namespace-import")]
    SubpathNamespaceImport,
}

impl ExportFix {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SubpathNamespaceImport => "subpath-namespace-import",
        }
    }
}

/// One `resolve.scopes` entry: the files it covers, the language that reads them, and that
/// language's own options, which the pack decodes and refuses what it does not understand.
/// `options` is opaque to the core, in the order the manifest wrote its keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveScope {
    /// A JavaScript regular expression matched against a file's path.
    pub files: JsRegex,
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<serde_json::Value>,
}

/// A language pack. The core and the manifest ask nothing else of one.
pub trait Language {
    /// The name a `resolve.scopes` entry selects the pack by.
    fn id(&self) -> &str;
    /// The extensions of a source file the walker visits, with the dot.
    fn extensions(&self) -> &[String];
    /// Files carrying one of those extensions that are not source (`\.d\.ts$`).
    fn ignored_files(&self) -> &[JsRegex];
    /// Whether a file is one of [`Language::ignored_files`].
    fn is_ignored(&self, file: &str) -> bool {
        self.ignored_files()
            .iter()
            .any(|pattern| pattern.test(file))
    }
    /// The files whose presence makes a folder a package of this language.
    fn package_markers(&self) -> &[String];
    /// The folder names a package keeps its source under, in order of preference.
    fn source_roots(&self) -> &[String];
    /// Reads the facts out of one source text.
    fn extractor(&self) -> &dyn FactExtractor;
    /// The fixes an `exports` rule may name that this language carries out.
    fn fixes(&self) -> &[ExportFix];
    /// The binding kinds its extractor can produce (ADR 3). A rule naming another is refused.
    fn binding_kinds(&self) -> &[BindingKind];
    /// The declaration kinds its extractor can produce (ADR 3).
    fn declaration_kinds(&self) -> &[DeclarationKind];
    /// A resolver for the files one scope covers, or the scope refused.
    fn make_resolver(
        &self,
        repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid>;
    /// The target the language's resolver would answer with for an import of `stated`, spelled as
    /// it spells one, or why no import has such a target. It reads no file.
    fn stated_target(&self, stated: StatedTarget<'_>) -> Result<ResolvedTarget, String>;
}
