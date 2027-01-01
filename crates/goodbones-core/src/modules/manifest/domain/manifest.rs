//! A manifest is a tree of nodes keyed by path pattern, where everything the architecture says
//! about a part of the tree is written at that part of the tree. This is its vocabulary, its
//! decoder, and the seam through which a family the core does not own claims its own keys.

use std::any::Any;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::kernel::errors::ConfigInvalid;
use crate::kernel::facts::{
    BindingKind, DeclarationKind, ItemKind, ItemVisibility, MemberSubject, SiteKind,
};
use crate::kernel::manifest_path::{ManifestLocator, ManifestPath, Segment, render_manifest_path};
use crate::kernel::paths;
use crate::kernel::value::{Object, Value, js_number, json_quote};
use crate::modules::manifest::domain::expand::{Substitution, expand_manifest, origin_of};
use crate::modules::manifest::domain::filters::FilterTables;
use crate::modules::manifest::domain::schema::{
    Field, Issue, Refinement, Schema, check, described, optional, required,
};
use crate::ports::ExportFix;
#[cfg(doc)]
use crate::ports::ResolveScope;

/// One glob, or several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Globs {
    One(String),
    Many(Vec<String>),
}

impl Globs {
    /// `globsOf`.
    pub fn list(&self) -> Vec<String> {
        match self {
            Globs::One(one) => vec![one.clone()],
            Globs::Many(many) => many.clone(),
        }
    }
}

/// A prohibition: `match`/`matchNot`, `external` or `builtin` describe the target, `symbols` or
/// `symbolsNot` the names an import pulls from it, `files` the importers and `except` those it does
/// not apply to. One at the root has `match` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Denial {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Globs>,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_not: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols_not: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Globs>,
    pub message: String,
}

/// Outbound: what this part of the tree may reach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportsSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny: Option<Vec<Denial>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrestricted: Option<bool>,
}

/// Inbound: who may reach this part of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedBySpec {
    pub message: String,
    pub allow: Globs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_not: Option<Globs>,
}

/// A node's `name`: a rule, inherited by what is beneath it, or `off`, which ends an inherited one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NamingSpec {
    Off(NamingOff),
    Rule(NamingRule),
}

/// The word `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NamingOff {
    #[serde(rename = "off")]
    Off,
}

/// What shape the variable part of a name must have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NamingRule {
    Convention(String),
    Regex {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        regex: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// Judge a file's name up to its last dot, and not to its first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole: Option<bool>,
    },
    Like {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        like: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

/// An authored probe for a `members` rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembersProbeSpec {
    pub source: String,
    pub name: String,
}

/// Another file that has to list what an entry of `members` is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListingSpec {
    pub file: String,
    pub subject: MemberSubject,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<Globs>,
}

/// Which names a file may declare or call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembersSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Globs>,
    pub subject: MemberSubject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<SiteKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<bool>,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<Vec<DeclarationKind>>,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_not: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed_in: Option<ListingSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<ExtractSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<MembersProbeSpec>,
}

/// How a text becomes the names that an entry judges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<ContentSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop: Option<Vec<ContentSpec>>,
    pub find: FindSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<FindSpec>,
}

/// A regex whose every match gives a name, written `as` its groups say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindSpec {
    #[serde(flatten)]
    pub regex: ContentSpec,
    /// Of `find` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unless: Option<Vec<String>>,
    #[serde(rename = "as")]
    pub as_: String,
}

/// A `surface` rule's naming demand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SurfaceConvention {
    Named(String),
    Regex { regex: String },
}

/// How many selected sites a file may have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Count {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// An authored probe for a `surface` rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceProbeSpec {
    pub source: String,
}

/// What a file may export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<BindingKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declares: Option<Vec<DeclarationKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reexport: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<ItemKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items_not: Option<Vec<ItemKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Vec<ItemVisibility>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<bool>,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_not: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbid: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention: Option<SurfaceConvention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<Count>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<SourceProbeSpec>,
}

/// An authored probe for an `exports` restriction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportProbeSpec {
    pub source: String,
    pub symbol: String,
    /// The file the snippet is read as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Which importers may name a given exported symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRestriction {
    pub name: String,
    pub message: String,
    pub module: Globs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<BindingKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<ExportFix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<ExportProbeSpec>,
}

/// The most lines a file may have, as an entry of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinesSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Globs>,
    pub max: f64,
}

/// The highest ceiling: no pack reads a file of 4 GiB, so none has more lines, and a rule that says so
/// could never report. Every whole number up to it is exact.
const MOST_LINES: f64 = 4_294_967_295.0;

impl LinesSpec {
    /// `max`, of which the codec takes whole numbers alone, up to [`MOST_LINES`].
    pub fn ceiling(&self) -> usize {
        js_number(self.max).parse().unwrap_or(usize::MAX)
    }
}

/// What the text of a file that an entry asks for must hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentSpec {
    pub regex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<String>,
}

/// What a file owes, as an entry of its own: which files, and the paths each owes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiresEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub except: Option<Globs>,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentSpec>,
}

/// One item of `requires`: a sibling of the node's file, or an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequiresSpec {
    Sibling(String),
    Entry(RequiresEntry),
}

/// One node of the tree.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<NamingSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imports: Option<ImportsSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_by: Option<ImportedBySpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<MembersSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Vec<SurfaceSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<LinesSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<Vec<RequiresSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_not: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<IndexMap<String, ManifestNode>>,
}

impl ManifestNode {
    pub fn is_open(&self) -> bool {
        self.layout.as_deref() == Some("open")
    }

    /// Whether the folder is closed to every file: it says so, or it says nothing beneath one that
    /// is.
    pub fn is_strict(&self, beneath_strict: bool) -> bool {
        self.layout
            .as_deref()
            .map_or(beneath_strict, |one| one == "strict")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphCyclesSpec {
    pub name: String,
    pub message: String,
    pub within: Globs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_not: Option<Globs>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphOrphansSpec {
    pub name: String,
    pub message: String,
    pub within: Globs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_not: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_targets: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphReachSpec {
    pub name: String,
    pub message: String,
    pub from: Globs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_not: Option<Globs>,
    pub to: Globs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_not: Option<Globs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Globs>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycles: Option<Vec<GraphCyclesSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphans: Option<Vec<GraphOrphansSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Vec<GraphReachSpec>>,
}

/// A number per family; absent families say nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PerFamily {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imports: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConformanceCeilings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residue: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vacant: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slack: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concentration: Option<f64>,
}

/// Ratchets on the policy itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LimitsSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrestricted: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<PerFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreached: Option<PerFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conformance: Option<ConformanceCeilings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<Globs>,
}

/// One `resolve.scopes` entry as the manifest writes it. `files` stays a string through
/// decoding: the TypeScript engine compiles it only once the scope's language is found
/// (`routesOf`), and a bad one is refused there, so the loader compiles it into the port's
/// [`ResolveScope`] at the same point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveScopeSpec {
    pub files: String,
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<serde_json::Value>,
}

/// How an import specifier becomes a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveConfig {
    pub scopes: Vec<ResolveScopeSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_unresolved: Option<Vec<String>>,
}

/// The manifest the core decodes: every key but those a family the core does not own claims.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub resolve: ResolveConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny: Option<Vec<Denial>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exports: Option<Vec<ExportRestriction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<GraphSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<LimitsSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<FilterTables>,
    pub tree: IndexMap<String, ManifestNode>,
}

pub const CONVENTIONS: &[&str] = &["kebab-case", "camelCase", "PascalCase", "snake_case"];
/// What a node's `name` may be as a word: a convention, or `off`.
const NAMINGS: &[&str] = &["kebab-case", "camelCase", "PascalCase", "snake_case", "off"];

const ABOUT_NAME: &str = "The shape of a name. On a folder: its own segment where the key captures \
it, and every file directly in it; what is beneath inherits it. On a file key: the files it selects, \
and the folder's rule leaves those out. `off` ends the folder's rule and states none; what another key \
says of the same file still holds.";

const ABOUT_LAYOUT: &str = "Which files the folder may hold. `closed`, the default: of the source files, \
only those that a key of `children` names. `strict`: so for every file, whatever its ending, here and in \
the folders beneath until one states a `layout`. A file that is no source is left out where a `.gitignore` names it. `open`: any file, \
except where another key makes the same folder strict.";

const ABOUT_ID: &str = "The rule's name, in place of the one built from its place: what `check` \
prints, a baseline keeps and an expectation names. It is one line with no `/`, and no space around it. \
Entries may share one only where they have the same `message`, to the byte, and are then one rule: one \
finding for each file and subject. \
Giving a rule an `id` renames it, so its entries in a baseline go stale.";

const ABOUT_REQUIRES: &str = "The files that a file owes. A string is about the files of a file key, and \
is a path from the file's own folder, where `{base}` is the file's name without its last ending. An \
entry says itself which files it is about, and may be on a folder. Both take a `{capture}` of the path.";

const ABOUT_FILES: &str = "On a folder: which files below it the entry is about, as globs from the \
folder. Left out, every file beneath it. A `{capture}` may be a part of a name, as in \
`{port}_repository.rs`, and never crosses a `/`. `**/` is any number of folders, none included. `db/**` \
is what is beneath `db/`, and not `db.rs`. The first glob of the list that matches gives the captures. Only source files are judged.";

const ABOUT_EXCEPT: &str = "The files the rule is not about, as globs from the repository's root: a \
whole path, or a folder and what is beneath it. `src/a.ts` leaves out that file and not `src/a.tsx`. A \
`{capture}` of the path stands in it.";

const ABOUT_FILTERS: &str = "Tables for `{capture|name}`: what a captured value stands for, where it is \
not itself. A value that a table does not name passes unchanged. The cases `pascal`, `camel`, `snake`, \
`kebab`, `lower` and `upper` are there without one.";

const ABOUT_MATCH_NAMES: &str = "The names the rule speaks of, as globs over a whole name. A `{capture}` of \
the path stands for its value, and `{capture|pascal}` for it in that case.";

const ABOUT_ALLOW_NAMES: &str = "The names that are fine, as globs over a whole name. A `{capture}` of the \
path stands for its value, and `{capture|pascal}` for it in that case.";

const ABOUT_CONVENTION_REGEX: &str = "The shape of a name. A `{capture}` of the path stands for its value, \
and may go through a filter; write a brace that is the regex's own as `\\{`.";

const ABOUT_PATHS: &str = "What each file owes, from the repository's root. `{dir}` is the file's \
folder, `{base}` its name without its last ending, and any other `{name}` a capture of `files` or of \
the tree.";

const ABOUT_LINES: &str = "Ceilings on how many lines a file has. The last line counts whether or not a \
line end follows it, and an empty file has none.";

const ABOUT_MAX_LINES: &str = "The most lines a file may have, a whole number. With `0` only an empty file \
passes.";

const ABOUT_CONTENT: &str = "What the text of each file of `paths` must hold. A file that is there and does \
not hold it is reported itself, by the file that asks for it. One that an empty file has already is \
refused.";

const ABOUT_CONTENT_REGEX: &str = "Searched for in the whole text, where `^` is its start. The syntax is \
that of Rust's `regex` crate, whose search never takes more than time linear in the text: it has no \
look-around and no back-reference.";

const ABOUT_CONTENT_FLAGS: &str = "`i`: in either case. `m`: `^` and `$` are at each line. `s`: `.` is a \
line end too.";

const ABOUT_PROBE_FROM: &str = "The file `source` is read as, whose scope picks the language. Left \
out, one in the language of `module`, where its path is in a scope. State it where the scopes are \
written by ending, or where `module` is a package.";

pub const DECLARATION_KINDS: &[&str] = &[
    "function",
    "class",
    "variable",
    "type",
    "interface",
    "enum",
    "expression",
    "other",
];
pub const BINDING_KINDS: &[&str] = &["named", "default", "namespace"];

/// Every [`SiteKind`].
const SITE_KINDS: &[&str] = &[
    "function",
    "field",
    "type",
    "constant",
    "method",
    "path",
    "macro",
    "value",
    "block",
    "closure",
    "impl",
    "trait",
    "extern",
    "attribute",
    "inner",
    "outer",
    "predicate",
    "file",
    "inline",
    "code",
    "doc",
    "nameValue",
    "list",
];

/// Every [`MemberSubject`].
const SUBJECTS: &[&str] = &[
    "members",
    "calls",
    "keywords",
    "attributes",
    "cfg",
    "modules",
    "implementations",
    "macroNames",
    "literals",
];

const ABOUT_SUBJECT: &str = "What the rule judges the names of. `members`: what a type declares. `calls`: \
what is called. `keywords`: `unsafe` and `async`, where they are written. `attributes`: each attribute by \
its path, such as `tracing::instrument`, and a doc comment as `doc`. `cfg`: each predicate that a `cfg` \
names, such as `target_os` or `feature`, through `not`, `all` and `any`. `modules`: each \
module that a file declares. `implementations`: each type that a trait is implemented for, `in` the trait. \
`macroNames`: each name in a macro called at the top level of the file, `in` the macro. `literals`: \
each string, whose names `extract` finds. Refused for a language that does not have it: Rust alone has \
the last seven.";

const ABOUT_IN: &str = "What holds the name, by its own name: the declaration of a member, the trait of one \
of the `implementations`, the macro of one of the `macroNames`, \
or the attribute that a string is in. Nothing holds a call.";

const ABOUT_LISTED_IN: &str = "Another file that has to list each name the rule is about: one it does not \
list is a violation, in the file that has the name. In the place of `allow`.";

const ABOUT_LISTING_FILE: &str = "The path of that file from the root of the repository, with the captures \
of the node and of `files`, and no wildcard. One that is not there, or that does not parse, lists nothing.";

const ABOUT_LISTING_SUBJECT: &str =
    "Which names of that file are the list, as the `subject` of an entry.";

/// Every [`ItemKind`].
const ITEM_KINDS: &[&str] = &[
    "function",
    "struct",
    "union",
    "enum",
    "trait",
    "type",
    "constant",
    "static",
    "module",
    "use",
    "impl",
    "macro",
    "macroDefinition",
    "externCrate",
    "externBlock",
    "other",
];

/// Every [`ItemVisibility`].
const VISIBILITIES: &[&str] = &["public", "restricted", "private"];

const ABOUT_KINDS: &str = "Which of its subject's names the rule speaks of. `members` has `function`, \
`field`, `type` and `constant`. `calls` has `function` (`f()`), `method` (`x.f()`), `path` (`a::f()`), \
`macro`, and `value` for a path that is passed and not called, as the `Option::unwrap` of \
`x.map(Option::unwrap)`: only a rule that lists `value` is about one, and a bare `f` is none. `keywords` has `function`, `block`, `closure`, `impl`, `trait`, `extern`, `type`, `attribute` and \
`macro`, and an `unsafe` that is none of these has no kind: a rule against every `unsafe` states no \
`kinds`. `attributes` has `inner` (`#![…]`) and `outer`. `cfg` has `predicate`, and `macro` for a \
`target_…` name that a macro is handed outside a `cfg`: a rule against a predicate states no `kinds`. \
`modules` has `file` (`mod x;`) and `inline` (`mod x { … }`). `literals` has `code`, `doc` (a doc \
comment), `nameValue` (`#[name = \"…\"]`) and `list` (`#[name(\"…\")]`). Refused for a language that does \
not tell them apart.";

const ABOUT_EXTRACT: &str = "How the text of a string becomes the names that `match`, `matchNot` and `allow` \
judge. An entry over `literals` states it, and a `probe` with it. Each regex is of Rust's `regex` crate, \
whose search takes time linear in the text: no look-around, no back-reference. A `{capture}` of the path \
does not stand in one.";

const ABOUT_WHEN: &str = "Which texts are read. Left out, every one.";

const ABOUT_DROP: &str = "What is cut from the text before a name is looked for: each match, one regex \
after the other.";

const ABOUT_FIND: &str = "Where the names are: each match gives one. A name counts once a file.";

const ABOUT_KNOWN: &str = "What the same text declares by itself: a name found that is one of these is \
passed over.";

const ABOUT_AS: &str = "The name a match gives: `{group}` is what a named group `(?<group>…)` took, or \
nothing where it took no part, and it may go through a filter, as `{group|lower}`.";

const ABOUT_UNLESS: &str =
    "Groups of the regex. A match in which every one of them took part gives no name.";

const ABOUT_ENTRY: &str = "The files that nothing has to import. An orphans rule states this, \
`buildTargets`, or both.";

const ABOUT_BUILD_TARGETS: &str = "`true`: a file that a build starts at is an entry, whatever it is \
called. Under a Rust scope that is the root of each target of a package: its library, binaries, tests, \
examples, benches and build script, as `Cargo.toml` has them. No other pack knows its targets.";

const ABOUT_TESTS: &str = "`true`: also what is under `#[cfg(test)]` in the file. Left out, that is passed \
over.";

const ABOUT_ITEMS: &str = "The kinds of top-level item the rule speaks of, private ones too. With \
`items`, `itemsNot` or `visibility` an entry is about every top-level item of a file and not about its \
exports, so it takes no `kinds`, `declares` or `reexport`. `macro` is a call of one, and \
`macroDefinition` a `macro_rules!`. A `use` is an item for each name it binds.";

const ABOUT_ITEMS_NOT: &str = "The rule speaks of every kind of top-level item but these. In the place of \
`items`.";

const ABOUT_VISIBILITY: &str = "The items it speaks of: `public` is a plain `pub`, `restricted` a \
`pub(…)`. One that has no visibility, such as an `impl`, is not among them whatever is listed.";

const ABOUT_DENIED_MATCH: &str = "The targets, by path. An entry states one of `match`, `external` and \
`builtin`.";

const ABOUT_DENIED_EXTERNAL: &str = "The packages, each by its whole name, as npm or its `Cargo.toml` has \
it: `lodash` is not `lodash.get`. An import of a file in a package, such as `lodash/fp`, is one of the \
package. A package in this repository is a path: write its `match`.";

const ABOUT_DENIED_BUILTIN: &str = "The modules of the runtime, each by its whole name: `node:fs`, which is \
not `node:fs/promises`, or a crate the compiler ships, such as `std`.";

const ABOUT_DENIED_SYMBOLS: &str = "The names that may not be imported from the target; without it, the \
import itself may not be. A pattern is a glob over the `::` segments of the path below the target, in \
which `**` is none or more and `\\*` is a glob import. It refuses what it matches and what is below that: \
`time::SystemTime` refuses `time::SystemTime::now`. For TypeScript it is over the imported name, and an \
import that does not say which names it uses, as `import * as` does not, is refused.";

const ABOUT_DENIED_SYMBOLS_NOT: &str = "The only names that may be imported from the target. Lets go what \
a pattern matches whole: `Client` does not let `Client::new` go, and `Client::**` does. The target's own \
namespace is never let go.";

/// `Globs`: one glob or a list of them.
pub fn globs() -> Schema {
    Schema::Union(vec![
        Schema::String,
        Schema::Array(Box::new(Schema::String)),
    ])
}

fn strings() -> Schema {
    Schema::Array(Box::new(Schema::String))
}

fn array(item: Schema) -> Schema {
    Schema::Array(Box::new(item))
}

/// One line, with no space around it and no `/` in it.
const ID: &str = r"^[^/\s]([^/\n\r]*[^/\s])?$";

/// An entry's `id`. A generated name always holds a `/`, so the two never meet.
pub fn id_field() -> Field {
    optional(
        "id",
        described(
            ABOUT_ID,
            Schema::Refine(Box::new(Schema::String), Refinement::Pattern(ID)),
        ),
    )
}

/// A list of these words that holds at least one: a rule about none would never report.
fn some_of(words: &'static [&'static str]) -> Schema {
    Schema::Refine(
        Box::new(array(Schema::Literals(words))),
        Refinement::MinLength(1),
    )
}

/// A list that holds at least one string.
fn some_strings() -> Schema {
    Schema::Refine(Box::new(strings()), Refinement::MinLength(1))
}

/// The keys of an entry of `imports.deny` that one of the root's `deny` does not take.
const OF_A_NODE_ALONE: [&str; 5] = ["files", "external", "builtin", "symbols", "symbolsNot"];

/// What the schema alone does not say of an entry of `imports.deny`.
fn denial_issues(value: &Value) -> Vec<(ManifestPath, String)> {
    let has = |key: &str| value.as_object().is_some_and(|one| one.contains_key(key));
    let mut issues = Vec::new();
    let targets = ["match", "external", "builtin"];
    if targets.iter().filter(|key| has(key)).count() != 1 {
        issues.push((
            Vec::new(),
            "an entry states one of `match`, `external` and `builtin`, and no two of them. Write an entry for each, under one `id`".to_owned(),
        ));
    }
    if has("matchNot") && !has("match") {
        issues.push((
            vec![Segment::from("matchNot")],
            "`matchNot` is about the paths of a `match`, and there is none".to_owned(),
        ));
    }
    if has("symbols") && has("symbolsNot") {
        issues.push((
            vec![Segment::from("symbolsNot")],
            "an entry states `symbols` or `symbolsNot`, and not both".to_owned(),
        ));
    }
    issues
}

/// An entry of a node's `imports.deny`.
fn node_denial() -> Schema {
    let entry = Schema::Struct(vec![
        id_field(),
        optional("files", described(ABOUT_FILES, globs())),
        optional("match", described(ABOUT_DENIED_MATCH, globs())),
        optional("matchNot", globs()),
        optional("external", described(ABOUT_DENIED_EXTERNAL, some_strings())),
        optional("builtin", described(ABOUT_DENIED_BUILTIN, some_strings())),
        optional("symbols", described(ABOUT_DENIED_SYMBOLS, some_strings())),
        optional(
            "symbolsNot",
            described(ABOUT_DENIED_SYMBOLS_NOT, some_strings()),
        ),
        optional("except", described(ABOUT_EXCEPT, globs())),
        required("message", Schema::String),
    ]);
    Schema::Refine(Box::new(entry), Refinement::Filter(denial_issues))
}

/// An entry of the root's `deny`, which holds for every file, of whatever language.
fn denial() -> Schema {
    Schema::Struct(vec![
        id_field(),
        required("match", globs()),
        optional("matchNot", globs()),
        optional("except", described(ABOUT_EXCEPT, globs())),
        required("message", Schema::String),
    ])
}

fn listing() -> Schema {
    Schema::Struct(vec![
        required("file", described(ABOUT_LISTING_FILE, Schema::String)),
        required(
            "subject",
            described(ABOUT_LISTING_SUBJECT, Schema::Literals(SUBJECTS)),
        ),
        optional("in", described(ABOUT_IN, globs())),
    ])
}

/// A flag of [`TextRegex`](crate::kernel::text_regex::TextRegex), or some of them.
const FLAGS: &str = "^[ims]+$";

fn content() -> Schema {
    Schema::Struct(vec![
        required("regex", described(ABOUT_CONTENT_REGEX, Schema::String)),
        optional(
            "flags",
            described(
                ABOUT_CONTENT_FLAGS,
                Schema::Refine(Box::new(Schema::String), Refinement::Pattern(FLAGS)),
            ),
        ),
    ])
}

/// The fields of a regex as [`content`] has them, before those of `then`.
fn regex_and(then: Vec<Field>) -> Schema {
    let Schema::Struct(mut fields) = content() else {
        return Schema::Struct(then);
    };
    fields.extend(then);
    Schema::Struct(fields)
}

fn extract() -> Schema {
    let as_field = || required("as", described(ABOUT_AS, Schema::String));
    let unless = Schema::Refine(Box::new(strings()), Refinement::MinLength(1));
    let unless = optional("unless", described(ABOUT_UNLESS, unless));
    let drop = Schema::Refine(Box::new(array(content())), Refinement::MinLength(1));
    Schema::Struct(vec![
        optional("when", described(ABOUT_WHEN, content())),
        optional("drop", described(ABOUT_DROP, drop)),
        required(
            "find",
            described(ABOUT_FIND, regex_and(vec![unless, as_field()])),
        ),
        optional("known", described(ABOUT_KNOWN, regex_and(vec![as_field()]))),
    ])
}

fn lines() -> Schema {
    let whole = Schema::Refine(Box::new(Schema::Finite), Refinement::Whole);
    let count = Schema::Refine(Box::new(whole), Refinement::GreaterThanOrEqualTo(0.0));
    let count = Schema::Refine(Box::new(count), Refinement::LessThanOrEqualTo(MOST_LINES));
    Schema::Struct(vec![
        id_field(),
        required("message", Schema::String),
        optional("files", described(ABOUT_FILES, globs())),
        optional("except", described(ABOUT_EXCEPT, globs())),
        required("max", described(ABOUT_MAX_LINES, count)),
    ])
}

fn requires() -> Schema {
    Schema::Union(vec![
        Schema::String,
        Schema::Struct(vec![
            id_field(),
            required("message", Schema::String),
            optional("files", described(ABOUT_FILES, globs())),
            optional("except", described(ABOUT_EXCEPT, globs())),
            required("paths", described(ABOUT_PATHS, strings())),
            optional("content", described(ABOUT_CONTENT, content())),
        ]),
    ])
}

/// The name the tree node's definition is published under.
pub const MANIFEST_NODE: &str = "ManifestNode";

fn layout() -> Schema {
    let layouts = Schema::Literals(&["open", "closed", "strict"]);
    described(ABOUT_LAYOUT, layouts)
}

/// One node of the tree, as the core decodes it: a family's `node_fields` are beside these.
pub fn node_schema() -> Schema {
    let naming = Schema::Union(vec![
        Schema::Literals(NAMINGS),
        Schema::Struct(vec![
            id_field(),
            required("regex", Schema::String),
            optional("message", Schema::String),
            optional(
                "whole",
                described(
                    "Judge a file's name up to its last dot. Left out, up to its first.",
                    Schema::Boolean,
                ),
            ),
        ]),
        Schema::Struct(vec![
            id_field(),
            required("like", Schema::String),
            optional("message", Schema::String),
        ]),
    ]);
    let imports = Schema::Struct(vec![
        optional("message", Schema::String),
        optional("allow", globs()),
        optional("external", strings()),
        optional("deny", array(node_denial())),
        optional("reset", Schema::Boolean),
        optional("unrestricted", Schema::Boolean),
    ]);
    let imported_by = Schema::Struct(vec![
        required("message", Schema::String),
        required("allow", globs()),
        optional("matchNot", globs()),
    ]);
    let members = Schema::Struct(vec![
        id_field(),
        required("message", Schema::String),
        optional("files", described(ABOUT_FILES, globs())),
        optional("except", described(ABOUT_EXCEPT, globs())),
        required(
            "subject",
            described(ABOUT_SUBJECT, Schema::Literals(SUBJECTS)),
        ),
        optional("kinds", described(ABOUT_KINDS, some_of(SITE_KINDS))),
        optional("tests", described(ABOUT_TESTS, Schema::Boolean)),
        optional("in", described(ABOUT_IN, globs())),
        optional("declares", array(Schema::Literals(DECLARATION_KINDS))),
        optional("match", described(ABOUT_MATCH_NAMES, globs())),
        optional("matchNot", globs()),
        optional("allow", described(ABOUT_ALLOW_NAMES, globs())),
        optional("listedIn", described(ABOUT_LISTED_IN, listing())),
        optional("extract", described(ABOUT_EXTRACT, extract())),
        optional(
            "probe",
            Schema::Struct(vec![
                required("source", Schema::String),
                required("name", Schema::String),
            ]),
        ),
    ]);
    let surface = Schema::Struct(vec![
        id_field(),
        required("message", Schema::String),
        optional("files", described(ABOUT_FILES, globs())),
        optional("kinds", array(Schema::Literals(BINDING_KINDS))),
        optional("declares", array(Schema::Literals(DECLARATION_KINDS))),
        optional("reexport", Schema::Boolean),
        optional("items", described(ABOUT_ITEMS, some_of(ITEM_KINDS))),
        optional("itemsNot", described(ABOUT_ITEMS_NOT, some_of(ITEM_KINDS))),
        optional(
            "visibility",
            described(ABOUT_VISIBILITY, some_of(VISIBILITIES)),
        ),
        optional("tests", described(ABOUT_TESTS, Schema::Boolean)),
        optional("match", described(ABOUT_MATCH_NAMES, globs())),
        optional("matchNot", globs()),
        optional("forbid", Schema::Boolean),
        optional("allow", described(ABOUT_ALLOW_NAMES, globs())),
        optional(
            "convention",
            Schema::Union(vec![
                Schema::Literals(CONVENTIONS),
                Schema::Struct(vec![required(
                    "regex",
                    described(ABOUT_CONVENTION_REGEX, Schema::String),
                )]),
            ]),
        ),
        optional(
            "count",
            Schema::Struct(vec![
                optional("min", Schema::Finite),
                optional("max", Schema::Finite),
            ]),
        ),
        optional("except", described(ABOUT_EXCEPT, globs())),
        optional(
            "probe",
            Schema::Struct(vec![required("source", Schema::String)]),
        ),
    ]);
    Schema::Struct(vec![
        optional("message", Schema::String),
        optional("partial", Schema::Boolean),
        optional("layout", layout()),
        optional("name", described(ABOUT_NAME, naming)),
        optional("imports", imports),
        optional("importedBy", imported_by),
        optional("members", array(members)),
        optional("surface", array(surface)),
        optional("lines", described(ABOUT_LINES, array(lines()))),
        optional("requires", described(ABOUT_REQUIRES, array(requires()))),
        optional("requiresNot", strings()),
        optional(
            "children",
            Schema::Record(Box::new(Schema::Lazy(MANIFEST_NODE, node_schema))),
        ),
    ])
}

/// A tree of nodes, as an `endState` is once rebased (`decodeManifestTree`): decoded like the
/// manifest's own, every issue listed as `<path>: <message>`, one a line.
pub fn decode_manifest_tree(raw: &Value) -> Result<IndexMap<String, ManifestNode>, String> {
    let mut issues: Vec<Issue> = Vec::new();
    let schema = Schema::Record(Box::new(Schema::Lazy(MANIFEST_NODE, node_schema)));
    check(&schema, raw, &[], &mut issues);
    if !issues.is_empty() {
        return Err(issues
            .iter()
            .map(|one| format!("{}: {}", render_manifest_path(&one.path), one.message))
            .collect::<Vec<_>>()
            .join("\n"));
    }
    serde_json::from_value(raw.to_serde()).map_err(|error| format!("(root): {error}"))
}

fn per_family() -> Schema {
    Schema::Struct(vec![
        optional("imports", Schema::Finite),
        optional("structure", Schema::Finite),
        optional("members", Schema::Finite),
        optional("surface", Schema::Finite),
        optional("graph", Schema::Finite),
    ])
}

/// The manifest's schema, as `Manifest` in `packages/core/src/manifest/manifest.ts` states it.
pub fn manifest_schema() -> Schema {
    let scope = Schema::Struct(vec![
        required("files", Schema::String),
        required("language", Schema::String),
        optional("options", Schema::Unknown),
    ]);
    let resolve = Schema::Struct(vec![
        required("scopes", array(scope)),
        optional("unresolved", Schema::Literals(&["error", "off"])),
        optional("ignoreUnresolved", strings()),
    ]);
    let export_restriction = Schema::Struct(vec![
        required("name", Schema::String),
        required("message", Schema::String),
        required("module", globs()),
        optional("symbols", strings()),
        optional("kinds", array(Schema::Literals(BINDING_KINDS))),
        optional("except", described(ABOUT_EXCEPT, globs())),
        optional("fix", Schema::Literals(&["subpath-namespace-import"])),
        optional(
            "probe",
            Schema::Struct(vec![
                required("source", Schema::String),
                required("symbol", Schema::String),
                optional("from", described(ABOUT_PROBE_FROM, Schema::String)),
            ]),
        ),
    ]);
    let cycles = Schema::Struct(vec![
        required("name", Schema::String),
        required("message", Schema::String),
        required("within", globs()),
        optional("withinNot", globs()),
    ]);
    let orphans = Schema::Struct(vec![
        required("name", Schema::String),
        required("message", Schema::String),
        required("within", globs()),
        optional("withinNot", globs()),
        optional("entry", described(ABOUT_ENTRY, globs())),
        optional(
            "buildTargets",
            described(ABOUT_BUILD_TARGETS, Schema::Boolean),
        ),
    ]);
    let reach = Schema::Struct(vec![
        required("name", Schema::String),
        required("message", Schema::String),
        required("from", globs()),
        optional("fromNot", globs()),
        required("to", globs()),
        optional("toNot", globs()),
        optional("via", globs()),
    ]);
    let graph = Schema::Struct(vec![
        optional("cycles", array(cycles)),
        optional("orphans", array(orphans)),
        optional("reach", array(reach)),
    ]);
    let limits = Schema::Struct(vec![
        optional("unrestricted", Schema::Finite),
        optional("partial", Schema::Finite),
        optional("coverage", per_family()),
        optional("unreached", per_family()),
        optional(
            "conformance",
            Schema::Struct(vec![
                optional("residue", Schema::Finite),
                optional("vacant", Schema::Finite),
                optional("slack", Schema::Finite),
                optional("concentration", Schema::Finite),
            ]),
        ),
        optional("outside", globs()),
    ]);
    Schema::Struct(vec![
        required("resolve", resolve),
        optional("baseline", Schema::String),
        optional("deny", array(denial())),
        optional("exports", array(export_restriction)),
        optional("graph", graph),
        optional("limits", limits),
        optional("aliases", Schema::Record(Box::new(Schema::String))),
        optional(
            "filters",
            described(
                ABOUT_FILTERS,
                Schema::Record(Box::new(Schema::Record(Box::new(Schema::String)))),
            ),
        ),
        required(
            "tree",
            Schema::Record(Box::new(Schema::Lazy(MANIFEST_NODE, node_schema))),
        ),
    ])
}

/// Renders one issue the way the core's decoder does: the position, the path, and the `use` it
/// came through.
pub type Describe<'a> = dyn Fn(&[Segment], &str) -> String + 'a;

/// The decode half of a family the core does not own: the top-level keys it claims, and how it
/// decodes them. The load half is `PolicyExtension` in the policy module.
pub trait ManifestExtension {
    /// Names the family in errors, and keys what it loads.
    fn id(&self) -> &str;
    /// The top-level fields of the manifest this family owns, as the published schema shows them.
    fn manifest_fields(&self) -> Vec<Field>;
    /// The keys of those fields: what the core leaves for the family to decode.
    fn manifest_keys(&self) -> Vec<String> {
        self.manifest_fields()
            .iter()
            .map(|field| field.name.to_owned())
            .collect()
    }
    /// The fields this family adds to a tree node, checked where the core checks its own and
    /// handed to the family's `load` placed (`PlacedNode`). None by default.
    fn node_fields(&self) -> Vec<Field> {
        Vec::new()
    }
    /// Decodes the claimed keys that were present, after `include` and `defs`/`use`. Failure is a
    /// list of lines rendered through `describe`.
    fn decode(&self, slice: &Object, describe: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>>;
}

/// A family the host knows of but could not load: the keys it would claim, and what to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstalledExtension {
    pub manifest_keys: Vec<String>,
    pub install: String,
}

/// A tree node's fields that one family claims, and where the node is written.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimedNode {
    pub path: ManifestPath,
    pub fields: Object,
}

/// What `decode_manifest` hands back.
pub struct DecodedManifest {
    pub manifest: Manifest,
    /// What each family the core does not own decoded, by the extension's id.
    pub extensions: Vec<(String, Box<dyn Any>)>,
    /// The tree nodes that state a field of a family the core does not own, by the extension's
    /// id, for each family that claims one.
    pub nodes: Vec<(String, Vec<ClaimedNode>)>,
    /// Forms that still load but are on their way out.
    pub notices: Vec<String>,
    /// Every `use` the expansion replaced.
    pub substitutions: Vec<Substitution>,
}

const LEGACY_RESOLVER_OPTIONS: [&str; 3] = ["extensions", "conditionNames", "mainFields"];

/// Until the beta ends, `{ files, tsconfig }` reads as a TypeScript scope with
/// `options: { tsconfig }`, and resolver options on `resolve` itself fold into every TypeScript
/// scope. Rewritten on the raw input.
fn normalize_legacy_resolve(input: Value) -> (Value, Vec<String>) {
    let Value::Object(mut root) = input else {
        return (input, Vec::new());
    };
    let Some(Value::Object(resolve)) = root.get("resolve").cloned() else {
        return (Value::Object(root), Vec::new());
    };
    let Some(Value::Array(raw_scopes)) = resolve.get("scopes").cloned() else {
        return (Value::Object(root), Vec::new());
    };
    let mut notices = Vec::new();
    let hoisted: Object = LEGACY_RESOLVER_OPTIONS
        .iter()
        .filter_map(|key| {
            resolve
                .get(key)
                .map(|value| ((*key).to_owned(), value.clone()))
        })
        .collect();
    if !hoisted.is_empty() {
        let keys: Vec<&str> = hoisted.keys().map(String::as_str).collect();
        notices.push(format!(
            "resolve.{} on `resolve` itself is deprecated: these are TypeScript resolver options, and belong in a TypeScript scope's `options`.",
            keys.join(", resolve.")
        ));
    }
    let mut scopes = Vec::new();
    for (index, scope) in raw_scopes.into_iter().enumerate() {
        let Value::Object(scope) = scope else {
            scopes.push(scope);
            continue;
        };
        let tsconfig = scope.get("tsconfig").cloned();
        if tsconfig.is_none() || scope.contains_key("language") {
            let typescript = scope.get("language") == Some(&Value::String("typescript".to_owned()));
            match scope.get("options") {
                Some(Value::Object(options)) if typescript && !hoisted.is_empty() => {
                    let mut merged = hoisted.clone();
                    for (key, value) in options.iter() {
                        merged.insert(key.clone(), value.clone());
                    }
                    let mut rewritten = scope.clone();
                    rewritten.insert("options", Value::Object(merged));
                    scopes.push(Value::Object(rewritten));
                }
                _ => scopes.push(Value::Object(scope)),
            }
            continue;
        }
        notices.push(format!(
            "resolve.scopes[{index}] names a `tsconfig` with no `language`. That shape is deprecated: write {{ files, language: \"typescript\", options: {{ tsconfig }} }}."
        ));
        let mut rest = scope;
        rest.remove("tsconfig");
        rest.insert("language", Value::String("typescript".to_owned()));
        let mut options = hoisted.clone();
        if let Some(tsconfig) = tsconfig {
            options.insert("tsconfig", tsconfig);
        }
        rest.insert("options", Value::Object(options));
        scopes.push(Value::Object(rest));
    }
    let mut rest_of_resolve = resolve;
    for key in LEGACY_RESOLVER_OPTIONS {
        rest_of_resolve.remove(key);
    }
    rest_of_resolve.insert("scopes", Value::Array(scopes));
    root.insert("resolve", Value::Object(rest_of_resolve));
    (Value::Object(root), notices)
}

/// What follows the node's key in the notice a `subject: "type-members"` rule leaves.
const TYPE_MEMBERS_DEPRECATED: &str = " has a members rule with `subject: \"type-members\"`. \
    That name is deprecated: write `subject: \"members\", declares: [\"type\", \"interface\"]`.";

/// Until the beta ends, `subject: "type-members"` reads as `subject: "members"` with
/// `declares: ["type", "interface"]`.
fn normalize_legacy_members(input: Value) -> (Value, Vec<String>) {
    fn node(key: &str, value: &Object, notices: &mut Vec<String>) -> Object {
        let mut out = value.clone();
        if let Some(Value::Array(members)) = value.get("members") {
            let rewritten: Vec<Value> = members
                .iter()
                .map(|spec| match spec {
                    Value::Object(spec)
                        if spec.get("subject")
                            == Some(&Value::String("type-members".to_owned())) =>
                    {
                        notices.push(format!("\"{key}\"{TYPE_MEMBERS_DEPRECATED}"));
                        let mut spec = spec.clone();
                        spec.insert("subject", Value::String("members".to_owned()));
                        // `spec.declares ?? [...]`: a null is replaced as an absent key is.
                        if matches!(spec.get("declares"), None | Some(Value::Null)) {
                            spec.insert(
                                "declares",
                                Value::Array(vec![
                                    Value::String("type".to_owned()),
                                    Value::String("interface".to_owned()),
                                ]),
                            );
                        }
                        Value::Object(spec)
                    }
                    other @ (Value::Null
                    | Value::Bool(_)
                    | Value::Number(_)
                    | Value::String(_)
                    | Value::Array(_)
                    | Value::Object(_)) => other.clone(),
                })
                .collect();
            out.insert("members", Value::Array(rewritten));
        }
        if let Some(Value::Object(children)) = value.get("children") {
            let rewritten: Object = children
                .iter()
                .map(|(child_key, child)| {
                    let child = match child {
                        Value::Object(child) => Value::Object(node(child_key, child, notices)),
                        other @ (Value::Null
                        | Value::Bool(_)
                        | Value::Number(_)
                        | Value::String(_)
                        | Value::Array(_)) => other.clone(),
                    };
                    (child_key.clone(), child)
                })
                .collect();
            out.insert("children", Value::Object(rewritten));
        }
        out
    }
    let Value::Object(mut root) = input else {
        return (input, Vec::new());
    };
    let Some(Value::Object(tree)) = root.get("tree").cloned() else {
        return (Value::Object(root), Vec::new());
    };
    let mut notices = Vec::new();
    let rewritten: Object = tree
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::Object(value) => Value::Object(node(key, value, &mut notices)),
                other @ (Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_)) => other.clone(),
            };
            (key.clone(), value)
        })
        .collect();
    root.insert("tree", Value::Object(rewritten));
    (Value::Object(root), notices)
}

/// One line per issue: where in the file, which path, what was wrong, and the `use` that pulled
/// the value in.
pub fn describe_issue(
    config_path: &str,
    locate: Option<&ManifestLocator>,
    substitutions: &[Substitution],
    path: &[Segment],
    detail: &str,
) -> String {
    let file = paths::basename(config_path);
    let position_of = |at: &[Segment]| -> Option<String> {
        let found = locate?(at)?;
        Some(format!(
            "{}:{}:{}",
            found.file.unwrap_or_else(|| file.clone()),
            found.line,
            found.column
        ))
    };
    let origin = origin_of(substitutions, path);
    let at = position_of(&origin.path);
    let via: Vec<String> = origin
        .via
        .iter()
        .map(|one| {
            let position = position_of(&one.at);
            format!(
                "via `use: {}`{}",
                json_quote(&one.name),
                position.map_or_default(|shown| format!(" at {shown}"))
            )
        })
        .collect();
    format!(
        "  {}{}: {detail}{}",
        at.map_or_default(|shown| format!("{shown}  ")),
        render_manifest_path(&origin.path),
        if via.is_empty() {
            String::new()
        } else {
            format!(" ({})", via.join(", "))
        }
    )
}

/// Options for [`decode_manifest`].
#[derive(Default)]
pub struct DecodeOptions<'a> {
    pub locate: Option<&'a ManifestLocator>,
    pub extensions: &'a [&'a dyn ManifestExtension],
    pub uninstalled: &'a [UninstalledExtension],
}

fn refused(config_path: &str, detail: String) -> ConfigInvalid {
    ConfigInvalid {
        config_path: config_path.to_owned(),
        detail,
    }
}

/// Takes the named fields off every node of a tree, and answers the nodes that had any.
fn take_node_fields(
    nodes: &Object,
    at: &[Segment],
    names: &[&'static str],
    claimed: &mut Vec<ClaimedNode>,
) -> Object {
    nodes
        .iter()
        .map(|(key, node)| {
            let Value::Object(node) = node else {
                return (key.clone(), node.clone());
            };
            let mut path = at.to_vec();
            path.push(Segment::from(key.as_str()));
            let mut rest = node.clone();
            let mut fields = Object::new();
            for name in names {
                if let Some(value) = rest.remove(name) {
                    fields.insert(*name, value);
                }
            }
            if !fields.is_empty() {
                claimed.push(ClaimedNode {
                    path: path.clone(),
                    fields,
                });
            }
            if let Some(Value::Object(children)) = node.get("children") {
                path.push(Segment::from("children"));
                let children = take_node_fields(children, &path, names, claimed);
                rest.insert("children", Value::Object(children));
            }
            (key.clone(), Value::Object(rest))
        })
        .collect()
}

/// The fields each family adds to a tree node, refused when the core or another family already
/// has one by that name.
fn claimed_node_fields(
    config_path: &str,
    extensions: &[&dyn ManifestExtension],
) -> Result<Vec<(String, Vec<Field>)>, ConfigInvalid> {
    let mut taken: Vec<(&'static str, String)> = node_schema()
        .fields()
        .iter()
        .map(|field| (field.name, "core".to_owned()))
        .collect();
    let mut out = Vec::new();
    for extension in extensions {
        let fields = extension.node_fields();
        for field in &fields {
            if let Some((_, already)) = taken.iter().find(|(name, _)| *name == field.name) {
                return Err(refused(
                    config_path,
                    format!(
                        "two loaded families both claim the tree node key `{}` (\"{already}\" and \"{}\"). Load one of them.",
                        field.name,
                        extension.id()
                    ),
                ));
            }
            taken.push((field.name, extension.id().to_owned()));
        }
        if !fields.is_empty() {
            out.push((extension.id().to_owned(), fields));
        }
    }
    Ok(out)
}

/// The manifest without the keys a loaded family claims: what the core decodes.
fn unclaimed(value: &Value, is_claimed: &dyn Fn(&str) -> bool) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(key, _)| !is_claimed(key))
                .map(|(key, item)| (key.clone(), item.clone()))
                .collect(),
        ),
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)) => other.clone(),
    }
}

/// The top-level keys each loaded family claims, by family; two that claim one are refused.
fn claimed_keys(
    config_path: &str,
    extensions: &[&dyn ManifestExtension],
) -> Result<Vec<(String, String)>, ConfigInvalid> {
    let mut claimed: Vec<(String, String)> = Vec::new();
    for extension in extensions {
        for key in extension.manifest_keys() {
            if let Some((_, already)) = claimed.iter().find(|(one, _)| *one == key) {
                return Err(refused(
                    config_path,
                    format!(
                        "two loaded families both claim the manifest key `{key}` (\"{already}\" and \"{}\"). Load one of them.",
                        extension.id()
                    ),
                ));
            }
            claimed.push((key, extension.id().to_owned()));
        }
    }
    Ok(claimed)
}

/// Why an entry of the root's `deny` has no such key, where one of a node has it.
fn root_deny_refused(path: &[Segment]) -> Option<&'static str> {
    let [Segment::Key(deny), Segment::Index(_), Segment::Key(key)] = path else {
        return None;
    };
    (deny == "deny" && OF_A_NODE_ALONE.contains(&key.as_str())).then_some(
        "is no key of the root's `deny`, which holds for every file: files of two languages name packages, builtins and symbols differently. Write the entry in the `imports.deny` of a node of `tree`, as a folder's",
    )
}

/// A manifest that does not decode, by all that is wrong with it.
fn undecoded(config_path: &str, lines: &[String]) -> ConfigInvalid {
    refused(
        config_path,
        format!("the manifest does not decode:\n{}", lines.join("\n")),
    )
}

/// Expands, splits off the families the core does not own, and decodes what is left.
pub fn decode_manifest(
    config_path: &str,
    input: &Value,
    options: &DecodeOptions<'_>,
) -> Result<DecodedManifest, ConfigInvalid> {
    let expanded = expand_manifest(input).map_err(|issue| {
        refused(
            config_path,
            format!(
                "the manifest does not expand:\n{}",
                describe_issue(config_path, options.locate, &[], &issue.path, &issue.detail)
            ),
        )
    })?;
    let substitutions = expanded.substitutions;
    let value = expanded.value;
    let describe = |path: &[Segment], detail: &str| -> String {
        describe_issue(config_path, options.locate, &substitutions, path, detail)
    };

    let claimed = claimed_keys(config_path, options.extensions)?;
    let is_claimed = |key: &str| claimed.iter().any(|(one, _)| one == key);

    if let Value::Object(object) = &value {
        let uninstalled: Vec<String> = options
            .uninstalled
            .iter()
            .flat_map(|family| {
                family
                    .manifest_keys
                    .iter()
                    .filter(|key| object.contains_key(key) && !is_claimed(key))
                    .map(|key| {
                        describe(
                            &[Segment::from(key.as_str())],
                            &format!(
                                "belongs to a family that is not installed. Install `{}` beside this host to use it.",
                                family.install
                            ),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        if !uninstalled.is_empty() {
            return Err(undecoded(config_path, &uninstalled));
        }
    }

    let core = unclaimed(&value, &is_claimed);
    let (core, mut notices) = normalize_legacy_resolve(core);
    let (core, member_notices) = normalize_legacy_members(core);
    notices.extend(member_notices);

    let mut core = core;
    let mut nodes: Vec<(String, Vec<ClaimedNode>)> = Vec::new();
    let node_fields = claimed_node_fields(config_path, options.extensions)?;
    for (id, fields) in &node_fields {
        let names: Vec<&'static str> = fields.iter().map(|field| field.name).collect();
        let mut claimed = Vec::new();
        if let Value::Object(object) = &mut core
            && let Some(Value::Object(tree)) = object.get("tree")
        {
            let rest = take_node_fields(tree, &[Segment::from("tree")], &names, &mut claimed);
            object.insert("tree", Value::Object(rest));
        }
        nodes.push((id.clone(), claimed));
    }

    let mut issues: Vec<Issue> = Vec::new();
    check(&manifest_schema(), &core, &[], &mut issues);
    for ((_, fields), (_, claimed)) in node_fields.iter().zip(&nodes) {
        for node in claimed {
            for field in fields {
                if let Some(value) = node.fields.get(field.name) {
                    let mut path = node.path.clone();
                    path.push(Segment::from(field.name));
                    check(&field.schema, value, &path, &mut issues);
                }
            }
        }
    }
    if !issues.is_empty() {
        let said = |one: &Issue| {
            root_deny_refused(&one.path)
                .unwrap_or(&one.message)
                .to_owned()
        };
        let lines = issues.iter().map(|one| describe(&one.path, &said(one)));
        let lines: Vec<String> = lines.collect();
        return Err(undecoded(config_path, &lines));
    }
    let manifest: Manifest = serde_json::from_value(core.to_serde()).map_err(|error| {
        refused(
            config_path,
            format!("the manifest does not decode:\n  (root): {error}"),
        )
    })?;

    let mut decoded_extensions = Vec::new();
    for extension in options.extensions {
        let slice: Object = match &value {
            Value::Object(object) => extension
                .manifest_keys()
                .into_iter()
                .filter_map(|key| object.get(&key).map(|item| (key.clone(), item.clone())))
                .collect(),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => Object::new(),
        };
        let spec = extension
            .decode(&slice, &describe)
            .map_err(|lines| undecoded(config_path, &lines))?;
        decoded_extensions.push((extension.id().to_owned(), spec));
    }

    Ok(DecodedManifest {
        manifest,
        extensions: decoded_extensions,
        nodes,
        notices,
        substitutions,
    })
}
