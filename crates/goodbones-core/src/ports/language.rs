//! Everything the policy needs from one programming language, behind one port.

use serde::{Deserialize, Serialize};

use crate::kernel::errors::ScopeInvalid;
use crate::kernel::facts::{
    BindingKind, DeclarationKind, ItemKind, ItemVisibility, MemberSubject, SiteKind,
};
use crate::kernel::js_regex::JsRegex;
use crate::ports::fact_extractor::FactExtractor;
use crate::ports::module_resolver::ModuleResolver;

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

/// What a pack's facts can say beyond the kinds of ADR 3 (ADR 7). A rule that names more is refused,
/// since it could never report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vocabulary {
    /// Each subject, and the kinds the pack tells apart in it.
    pub subjects: &'static [(MemberSubject, &'static [SiteKind])],
    /// Each keyword the pack looks for, with the kinds one may have.
    pub keywords: &'static [(&'static str, &'static [SiteKind])],
    /// The names of `cfg` that the pack takes for one wherever a macro is handed them.
    pub handed_to_macros: &'static [&'static str],
    /// What each kind of declaration can hold, as a `members` rule names both. Empty where the pack
    /// does not tell kinds apart.
    pub holders: &'static [(DeclarationKind, &'static [SiteKind])],
    /// Each kind of top-level item, and the visibilities one may have: none for one that has no
    /// visibility at all.
    pub items: &'static [(ItemKind, &'static [ItemVisibility])],
    /// Whether its resolver knows the files a build starts at ([`ModuleResolver::is_build_target`]).
    pub build_targets: bool,
    /// Whether an import names a path below its target, `time::SystemTime::now`, and each use of one
    /// is read, or one name at the most.
    pub paths: bool,
}

impl Default for Vocabulary {
    fn default() -> Self {
        Self {
            subjects: &[(MemberSubject::Members, &[]), (MemberSubject::Calls, &[])],
            keywords: &[],
            handed_to_macros: &[],
            holders: &[],
            items: &[],
            build_targets: false,
            paths: false,
        }
    }
}

/// What a name is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOf {
    Member,
    Call,
    /// A call, for a rule that is also about functions which are passed and not called.
    CallOrValue,
    Export,
    /// The declaration that holds a member.
    Holder,
}

/// A language pack. The core and the manifest ask nothing else of one.
pub trait Language {
    /// The name a `resolve.scopes` entry selects the pack by.
    fn id(&self) -> &str;
    /// The extensions of a source file the walker visits, with the dot.
    fn extensions(&self) -> &[String];
    /// The endings of a source file a tool may write beside another (`.js`, `.d.ts`), with the
    /// dot. The walk leaves one out where a `.gitignore` names it (ADR 5); a source file of any
    /// other ending is walked whatever git says of it.
    fn emitted_endings(&self) -> &[String];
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
    /// What else its extractor can say.
    fn vocabulary(&self) -> Vocabulary {
        Vocabulary::default()
    }
    /// Whether its extractor may read such a name. A rule about none that it may could never report.
    fn may_name(&self, _of: NameOf, _name: &str) -> bool {
        true
    }
    /// A resolver for the files one scope covers, or the scope refused.
    fn make_resolver(
        &self,
        repo_root: &str,
        scope: &ResolveScope,
    ) -> Result<Box<dyn ModuleResolver>, ScopeInvalid>;
}
