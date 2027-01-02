//! The flat rules a manifest lowers to: the machine's form of the policy, as
//! `packages/core/src/domain/architecture-config.ts` states it. Every pattern is a JavaScript
//! regular-expression source matched against a repo-relative path. The serde shapes print as the
//! TypeScript engine's `lowerManifest` does, so the differential corpus compares them as JSON.

use serde::{Deserialize, Serialize};

use crate::kernel::facts::{
    BindingKind, DeclarationKind, ItemKind, ItemSite, ItemVisibility, MemberSubject, SiteKind,
};
use crate::kernel::manifest_path::ManifestPath;
use crate::modules::manifest::domain::glob::CaptureIndex;
use crate::modules::manifest::domain::manifest::{ContentSpec, Count, ExtractSpec};
use crate::ports::{DependencyKind, ExportFix};

/// One pattern, or several; a list matches when any member does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PatternList {
    One(String),
    Many(Vec<String>),
}

impl PatternList {
    pub fn sources(&self) -> Vec<String> {
        match self {
            PatternList::One(one) => vec![one.clone()],
            PatternList::Many(many) => many.clone(),
        }
    }
}

/// Where an import probe lands: a repo path (`local`), or a package or runtime module by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ImportProbeTarget {
    Local(String),
    External { external: String },
    Builtin { builtin: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportProbe {
    pub from: String,
    pub to: ImportProbeTarget,
    /// What the import pulls, by its whole path, for a rule that judges names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AllowanceKind {
    Allow,
    External,
}

/// One entry of an `imports` allowlist, as the author wrote it and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allowance {
    pub node: String,
    pub kind: AllowanceKind,
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRule {
    pub name: String,
    /// The name built from the rule's place in the tree, where `name` is an entry's `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The tree node that states it over its own files; none for a rule of the root or one that
    /// judges what others import. Not part of the rules as they are written out.
    #[serde(skip)]
    pub node: Option<String>,
    pub message: String,
    pub probe: ImportProbe,
    pub from: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_not: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_not: Option<PatternList>,
    /// The one package the rule is about, in the place of `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<String>,
    /// The one builtin the rule is about, in the place of `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
    /// Refuses the names that one matches, and no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<PatternList>,
    /// For `symbols`: the glob imports that may bring in a name it refuses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbol_globs: Vec<BringingGlobs>,
    /// Refuses every name but those that one matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols_not: Option<PatternList>,
    /// Either of the two as the author wrote it.
    #[serde(skip)]
    pub symbols_written: Vec<String>,
    /// A file of each glob of the entry's `files`, where it states some.
    #[serde(skip)]
    pub importers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub externals: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowances: Option<Vec<Allowance>>,
    /// Restricts the rule to one kind of target. Lowering never writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_kind: Option<DependencyKind>,
}

/// The glob imports that may bring in a name one pattern of `symbols` refuses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BringingGlobs {
    /// The pattern as the author wrote it.
    pub symbol: String,
    pub globs: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportProbe {
    pub from: String,
    pub to: String,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BindingKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRule {
    pub name: String,
    pub message: String,
    pub probe: ExportProbe,
    pub from: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_not: Option<PatternList>,
    pub to: PatternList,
    /// Lowering never writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_not: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<BindingKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<ExportFix>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberProbe {
    pub from: String,
    pub name: String,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<DeclarationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SiteKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Another file that has to list the names of a rule, lowered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// Its path from the root of the repository, a template over captures.
    pub file: String,
    /// The group that holds each capture `file` names.
    #[serde(default, skip_serializing_if = "CaptureIndex::is_empty")]
    pub captures: CaptureIndex,
    pub subject: MemberSubject,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<PatternList>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberRule {
    pub name: String,
    /// The name built from the rule's place in the tree, where `name` is an entry's `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The tree node that states it over its own files; none for a rule of the root or one that
    /// judges what others import. Not part of the rules as they are written out.
    #[serde(skip)]
    pub node: Option<String>,
    /// Its entry states `files`, which may select none. Not part of the rules as they are written out.
    #[serde(skip)]
    pub of_files: bool,
    pub message: String,
    pub probe: MemberProbe,
    pub from: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_not: Option<PatternList>,
    pub subject: MemberSubject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<SiteKind>>,
    /// Test code is judged too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<bool>,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<Vec<DeclarationKind>>,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_: Option<PatternList>,
    /// The globs of `match` as the author wrote them. Not part of the rules as they are written out.
    #[serde(skip)]
    pub match_written: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_not: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<PatternList>,
    /// The file that has to list each name, in the place of `allow`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed_in: Option<Listing>,
    /// The names are found in the text of a site. Each `as` holds its filters whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<ExtractSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceSite {
    pub name: String,
    pub kind: BindingKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<DeclarationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reexport: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceProbe {
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sites: Option<Vec<SurfaceSite>>,
    /// For a rule over items, in the place of `sites`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<ItemSite>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceRule {
    pub name: String,
    /// The name built from the rule's place in the tree, where `name` is an entry's `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The tree node that states it over its own files; none for a rule of the root or one that
    /// judges what others import. Not part of the rules as they are written out.
    #[serde(skip)]
    pub node: Option<String>,
    /// Its entry states `files`, which may select none. Not part of the rules as they are written out.
    #[serde(skip)]
    pub of_files: bool,
    pub message: String,
    pub probe: SurfaceProbe,
    pub from: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_not: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<BindingKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<Vec<DeclarationKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reexport: Option<bool>,
    /// With one of `items`, `items_not` and `visibility`, the rule speaks of every top-level item,
    /// and not of the exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<ItemKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items_not: Option<Vec<ItemKind>>,
    /// The kinds it speaks of that a name `match` takes may be of. Not part of the rules as they are
    /// written out.
    #[serde(skip)]
    pub about: Option<Vec<ItemKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Vec<ItemVisibility>>,
    /// Items in test code are judged too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<bool>,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_not: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbid: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<Count>,
}

/// A small synthetic graph a graph rule must report on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphProbe {
    pub edges: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphCycleRule {
    pub name: String,
    pub message: String,
    pub probe: GraphProbe,
    pub within: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_not: Option<PatternList>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphOrphanRule {
    pub name: String,
    pub message: String,
    pub probe: GraphProbe,
    pub within: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_not: Option<PatternList>,
    pub entry: PatternList,
    /// Whether a file that a build starts at is an entry too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub build_targets: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphReachRule {
    pub name: String,
    pub message: String,
    pub probe: GraphProbe,
    pub from: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_not: Option<PatternList>,
    pub to: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_not: Option<PatternList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<PatternList>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphConfig {
    pub cycles: Vec<GraphCycleRule>,
    pub orphans: Vec<GraphOrphanRule>,
    pub reach: Vec<GraphReachRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathProbe {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureRoot {
    pub name: String,
    pub message: String,
    pub probe: PathProbe,
    pub path: PatternList,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureFolder {
    pub name: String,
    pub message: String,
    pub probe: PathProbe,
    pub folder: PatternList,
    pub files: PatternList,
    /// Set where every file of the folder is judged, and not only source (`layout: strict`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict: Option<StrictLayout>,
}

/// What a strict folder has beside its list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrictLayout {
    /// The folder of its path before any pattern: a walk for its files need not start above.
    pub under: String,
    /// The folders its key names, also those that a literal key beside it takes for itself.
    pub named: PatternList,
    /// For a root of the tree: what is beneath, where it reports a stray folder as a closed root's
    /// taxonomy does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beneath: Option<PatternList>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureParity {
    pub name: String,
    /// The name built from the rule's place in the tree, where `name` is an entry's `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub message: String,
    pub probe: PathProbe,
    pub file: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_not: Option<PatternList>,
    pub requires: Vec<String>,
    /// What each file that is asked for must hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentSpec>,
    /// Where `requires` names a capture: the group that holds each, for each pattern of `file`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<CaptureIndex>,
    /// `requires` starts at the repository's root, and not in the file's folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_root: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureNaming {
    pub name: String,
    /// The name built from the rule's place in the tree, where `name` is an entry's `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub message: String,
    pub probe: PathProbe,
    pub file: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_not: Option<PatternList>,
    pub subject: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<usize>,
    /// The subject is the file's name up to its last dot, and not to its first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
}

/// A ceiling on the lines of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureLines {
    pub name: String,
    /// The name built from the rule's place in the tree, where `name` is an entry's `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The tree node that states it over its own files.
    pub node: String,
    pub message: String,
    pub probe: PathProbe,
    pub file: PatternList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_not: Option<PatternList>,
    pub max: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureConfig {
    pub roots: Vec<StructureRoot>,
    pub folders: Vec<StructureFolder>,
    pub parity: Vec<StructureParity>,
    pub naming: Vec<StructureNaming>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<StructureLines>,
}

/// The nodes that said "not tightened yet", by name: what `limits` puts a ceiling on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adoption {
    pub unrestricted: Vec<String>,
    pub partial: Vec<String>,
}

/// An entry's `id`, with what the entries that share it must agree on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatedId {
    pub id: String,
    /// `None` where the entry states none, and each rule that comes of it has another.
    pub message: Option<String>,
    /// The entry, in the manifest.
    pub path: ManifestPath,
}

/// A rule's name, and its place where that is not the name: an entry's `id` stands in for the name
/// built from where it is.
pub fn named(id: Option<&String>, generated: String) -> (String, Option<String>) {
    match id {
        Some(id) => (id.clone(), Some(generated)),
        None => (generated, None),
    }
}

/// What could not be shown of an entry: that a file of its `glob`th glob is judged, or without a number
/// that any is. A sector of an end state may be excused so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unshown {
    /// The rule, by its place in the tree.
    pub rule: String,
    pub glob: Option<usize>,
    pub sentence: String,
}

/// Everything a manifest lowers to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoweredRules {
    pub imports: Vec<ImportRule>,
    pub exports: Vec<ExportRule>,
    pub members: Vec<MemberRule>,
    pub surface: Vec<SurfaceRule>,
    pub graph: GraphConfig,
    pub adoption: Adoption,
    pub structure: StructureConfig,
    /// Every `id` an entry states. Not part of the rules as they are written out.
    #[serde(skip)]
    pub ids: Vec<StatedId>,
    /// The paths of the nodes that say `unrestricted: true`, which lower to no rule. Not part of
    /// the rules as they are written out.
    #[serde(skip)]
    pub unrestricted_paths: Vec<String>,
    /// What lowering refuses, as sentences, made a `ConfigInvalid` by the loader.
    pub refusals: Vec<String>,
    /// Those of the refusals that are of an entry not shown to report. Its rule is there all the same,
    /// and a sector of an end state that it excuses is passed over.
    #[serde(skip)]
    pub unshown: Vec<Unshown>,
}

impl LoweredRules {
    pub fn refuse_unshown(&mut self, unshown: impl IntoIterator<Item = Unshown>) {
        for one in unshown {
            if !self.refusals.contains(&one.sentence) {
                self.refusals.push(one.sentence.clone());
            }
            self.unshown.push(one);
        }
    }
}
