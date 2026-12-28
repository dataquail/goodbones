//! `atlas.json` (`Atlas` in `packages/browser/src/model/atlas.ts`): every walked file with the
//! node that governs it, every folder, every edge the resolver could follow with the verdict the
//! policy gave it and the allowance that admitted it, every violation, and the manifest itself.
//! A file in the tree and a line of the manifest point at each other through it.

use goodbones_core::kernel::facts::MemberSubject;
use goodbones_core::kernel::violation::ViolationKind;
use goodbones_core::modules::manifest::domain::rules::AllowanceKind;
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::unread::UnreadFolder;
use indexmap::IndexMap;
use serde::Serialize;

use crate::kernel::position::Position;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasAllowance {
    pub kind: AllowanceKind,
    /// As authored, after `use` expansion.
    pub entry: String,
    /// After alias expansion; the same as `entry` for an external.
    pub expanded: String,
    /// The `defs` fragment it arrived through, when the node wrote `use`.
    pub fragment: Option<String>,
    /// Whether any observed edge passes through it.
    pub used: bool,
}

/// An entry of `imports.deny`, each key it does not state left out but `match`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasDenial {
    #[serde(rename = "match")]
    pub match_: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub builtin: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub symbols_not: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasImports {
    pub message: Option<String>,
    pub reset: bool,
    pub unrestricted: bool,
    pub allowances: Vec<AtlasAllowance>,
    pub deny: Vec<AtlasDenial>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasImportedBy {
    pub message: String,
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasMembers {
    pub subject: MemberSubject,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasSurface {
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Open,
    Enumerated,
    /// Enumerated, and for every file: not only for source.
    Strict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasRequiresEntry {
    pub message: String,
    /// Below the node; none for every file of it.
    pub files: Vec<String>,
    pub except: Vec<String>,
    pub paths: Vec<String>,
    /// The regular expression that the text of each path must match, as it is written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// A ceiling on the lines of a node's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasLines {
    pub message: String,
    pub files: Vec<String>,
    pub except: Vec<String>,
    pub max: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasNode {
    /// The name its rules carry (`core/src/core`): the join between a node and every compiled
    /// rule lowered from it.
    pub id: String,
    /// The key as authored (`core/`), and the path of keys down to it.
    pub key: String,
    pub path: String,
    pub parent: Option<String>,
    pub depth: usize,
    pub folder: bool,
    pub message: Option<String>,
    pub layout: Layout,
    pub partial: bool,
    pub position: Option<Position>,
    pub imports: Option<AtlasImports>,
    pub imported_by: Option<AtlasImportedBy>,
    pub members: Vec<AtlasMembers>,
    pub surface: Vec<AtlasSurface>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<AtlasLines>,
    pub requires: Vec<String>,
    /// The entries of `requires`, which say themselves which files they are about.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requires_entries: Vec<AtlasRequiresEntry>,
    pub children: Vec<String>,
    /// The compiled rules lowered from this node, by name.
    pub rules: Vec<String>,
    /// Walked files this node is the deepest governor of.
    pub files: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeStatus {
    Allowed,
    Refused,
    Ungoverned,
}

/// The allowance an external came in through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdmittedExternal {
    pub node: String,
    pub entry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasExternal {
    pub package: String,
    pub specifiers: Vec<String>,
    pub status: EdgeStatus,
    pub admitted_by: Option<AdmittedExternal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasRequirement {
    pub sibling: String,
    pub present: bool,
    /// Whether its text matches what the rule asks for; left out where that is nothing, or where it
    /// is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holds: Option<bool>,
    pub rule: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasFile {
    pub path: String,
    pub name: String,
    pub folder: String,
    /// Under a walked root and of a language the policy loads. A file reached from the walk but
    /// outside it is here for its edge to land on, and governed by nothing.
    pub walked: bool,
    /// The deepest governing node, and every governing node root first.
    pub node: Option<String>,
    pub chain: Vec<String>,
    /// The import rules selecting the file.
    pub import_rules: Vec<String>,
    pub requires: Vec<AtlasRequirement>,
    pub externals: Vec<AtlasExternal>,
    pub builtins: Vec<String>,
    pub violations: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasFolder {
    pub path: String,
    pub name: String,
    pub parent: Option<String>,
    pub depth: usize,
    /// The deepest node governing files in this folder.
    pub node: Option<String>,
    /// Nodes whose own path is exactly this folder.
    pub declares: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdmittedEdge {
    pub node: String,
    pub entry: String,
    pub fragment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub rule: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasEdge {
    pub from: String,
    pub to: String,
    pub specifiers: Vec<String>,
    pub status: EdgeStatus,
    pub admitted_by: Option<AdmittedEdge>,
    pub refused_by: Vec<Refusal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasViolation {
    pub fingerprint: String,
    pub kind: ViolationKind,
    pub rule: String,
    /// The nodes whose entries report it. More than one may share a rule's `id`, and a rule that
    /// is not of the tree has none.
    pub nodes: Vec<String>,
    pub file: String,
    /// The file that has it in the tree, where `file` has no row there: the one that requires it.
    #[serde(rename = "shownOn", skip_serializing_if = "Option::is_none")]
    pub shown_on: Option<String>,
    pub subject: Option<String>,
    pub message: String,
    pub baselined: bool,
}

/// A rule the manifest writes beside its tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasRule {
    pub family: &'static str,
    pub name: String,
    pub message: String,
    pub position: Option<Position>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestText {
    /// Repo-relative.
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AtlasManifest {
    pub path: String,
    pub files: Vec<ManifestText>,
    pub aliases: IndexMap<String, String>,
    pub nodes: Vec<AtlasNode>,
    pub rules: Vec<AtlasRule>,
}

/// Version 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Atlas {
    pub version: u8,
    pub name: String,
    pub generated_at: String,
    pub roots: Vec<String>,
    pub manifest: AtlasManifest,
    pub files: Vec<AtlasFile>,
    pub folders: Vec<AtlasFolder>,
    pub edges: Vec<AtlasEdge>,
    pub violations: Vec<AtlasViolation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// The files goodbones could not parse: no edge or fact of one is here.
    pub unparsed: Vec<String>,
    /// The files a node states a rule over and no pack reads.
    pub unread: Vec<UnreadFolder>,
    pub cycles: usize,
}
