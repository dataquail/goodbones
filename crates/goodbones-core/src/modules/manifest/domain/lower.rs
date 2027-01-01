//! Lowering: the manifest is the authoring surface, the flat rules are the machine's. Lowering
//! rather than interpreting keeps one evaluator, one probe mechanism and one set of semantics;
//! the tree only decides what gets written. A port of `lowerManifest`
//! (`packages/core/src/manifest/compile.ts`), sentence for sentence: what it refuses as values is
//! in `refusals`, and what it throws is an `Err`.

use indexmap::IndexMap;

use crate::kernel::facts::{BindingKind, MemberSubject};
use crate::kernel::js_regex::{JsRegex, JsRegexError};
use crate::kernel::js_text::is_js_whitespace;
use crate::kernel::manifest_path::{ManifestPath, Segment};
use crate::kernel::value::{Object, json_quote};
use crate::kernel::walked::is_never_walked;
use crate::modules::manifest::domain::denials::{DenyingPlace, lower_denials};
use crate::modules::manifest::domain::entry_files::{EntryNode, agreed, stray_brace, unshown};
use crate::modules::manifest::domain::expand::{Substitution, fragment_of};
use crate::modules::manifest::domain::extract::lower_extract;
use crate::modules::manifest::domain::filters::{Filters, filter_refusals};
pub use crate::modules::manifest::domain::glob::expand_aliases;
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobCompilation, GlobError, GlobOptions, Token, anchored, brace_refused,
    capture_named, captures_in, excepting, fill, glob_to_regex_source, names_a_filter,
    no_filter_here, no_stray_brace, prefixed, referring_source, tokens, whole,
};
use crate::modules::manifest::domain::kind_names::{
    items_named, kinds_of_items, member_named, names_of, one_too_many, proving_items,
};
use crate::modules::manifest::domain::lines::{MeasuredNode, lower_lines};
use crate::modules::manifest::domain::listed::{holder_refused, listing_refused, lower_listing};
use crate::modules::manifest::domain::manifest::{
    ClaimedNode, ExportRestriction, Globs, GraphSpec, ImportsSpec, Manifest, ManifestNode,
    MembersSpec, NamingRule, NamingSpec, RequiresSpec, SurfaceConvention, SurfaceSpec,
};
use crate::modules::manifest::domain::pattern::class_length;
pub use crate::modules::manifest::domain::probe::probe_path_of;
use crate::modules::manifest::domain::probe::{
    class_takes, no_folder, no_identifier, no_module, no_predicate,
};
use crate::modules::manifest::domain::probe::{path_selected, paths_selected};
pub use crate::modules::manifest::domain::probe_names::convention_source;
use crate::modules::manifest::domain::probe_names::{
    Naming, ProbeValues, VIOLATING_CANDIDATES, Wanted, convention, violating_sample_for,
};
use crate::modules::manifest::domain::requires::{RequiringNode, lower_requires};
use crate::modules::manifest::domain::rules::{
    Adoption, Allowance, AllowanceKind, ExportProbe, ExportRule, GraphConfig, GraphCycleRule,
    GraphOrphanRule, GraphProbe, GraphReachRule, ImportProbe, ImportProbeTarget, ImportRule,
    LoweredRules, MemberProbe, MemberRule, PathProbe, PatternList, StatedId, StrictLayout,
    StructureConfig, StructureFolder, StructureNaming, StructureRoot, SurfaceProbe, SurfaceRule,
    SurfaceSite, named,
};
use crate::modules::manifest::domain::symbols::{class_refused, is_about_paths};
use crate::ports::ResolveScope;

/// The marker an open folder's allowlist carries: it admits any name.
pub const ANY_FILE: &str = "^.*$";

/// The `from` side of a rule that applies to every file.
const EVERY_FILE: &str = "";

/// Whether a rule's `from` pattern, by its source, selects every file: a root rule's, or `**`.
pub fn selects_every_file(source: &str) -> bool {
    source == EVERY_FILE || source == ANY_FILE
}

const DEFAULT_IMPORTS_MESSAGE: &str = "This import is not on this folder's allowlist.";

/// What lowering needs to know about a language: its id and what a source file of it is called.
pub struct ProbeLanguage {
    pub id: String,
    pub extensions: Vec<String>,
}

/// A sentence the TypeScript engine's `lowerManifest` throws rather than returns: a refusal,
/// a glob naming an undeclared capture, or a pattern `new RegExp` refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Thrown(pub String);

impl From<GlobError> for Thrown {
    fn from(error: GlobError) -> Self {
        Self(error.0)
    }
}

impl From<JsRegexError> for Thrown {
    fn from(error: JsRegexError) -> Self {
        Self(error.to_string())
    }
}

/// `new RegExp(source)`, or the `SyntaxError` the TypeScript engine would throw.
fn js_regex(source: &str) -> Result<JsRegex, Thrown> {
    JsRegex::new(source).map_err(Thrown::from)
}

fn is_folder_key(key: &str) -> bool {
    key.ends_with('/')
}

fn strip_slash(key: &str) -> &str {
    key.strip_suffix('/').unwrap_or(key)
}

/// `key.split(/\s*\|\s*/)`, each with its trailing slash stripped, empties dropped.
fn alternatives_of(key: &str) -> Vec<String> {
    // `key.split(/\s*\|\s*/)`: only the space around a `|` goes, not the key's own ends.
    let parts: Vec<&str> = key.split('|').collect();
    let last = parts.len().saturating_sub(1);
    parts
        .iter()
        .enumerate()
        .map(|(index, one)| {
            let one = if index > 0 {
                one.trim_start_matches(is_js_whitespace)
            } else {
                one
            };
            let one = if index < last {
                one.trim_end_matches(is_js_whitespace)
            } else {
                one
            };
            strip_slash(one).to_owned()
        })
        .filter(|one| !one.is_empty())
        .collect()
}

/// The refusal of a `count` that no probe was found to exceed.
fn too_few_names(rule_name: &str, max: f64, kind: BindingKind) -> Thrown {
    Thrown(match kind {
        BindingKind::Default => format!(
            "surface rule \"{rule_name}\" allows {max} default exports, and a file has one at most, so it can never report. Say `max: 0` to allow none, or `min: 1` to ask for one."
        ),
        BindingKind::Named | BindingKind::Namespace => format!(
            "surface rule \"{rule_name}\" allows {max} of what `match` selects, and no second name was found for it, so nothing shows that the rule can report. Say `max: 0`, or prove the rule with a `probe`."
        ),
    })
}

/// The name of a namespace that a `surface` entry is proved with: `*`, or one as `export * as name` has.
fn namespace_proving(spec: &SurfaceSpec, at: &ProbeValues<'_>) -> Result<String, GlobError> {
    let any = "*".to_owned();
    if at.is_wanted(names_of(spec), &any)? {
        return Ok(any);
    }
    at.name_for(names_of(spec), &any)
}

/// The kind of export that a `surface` entry is proved with: the first whose name the entry is about. A
/// file has one default export, so a count of more is proved with another kind.
fn kind_proving(
    spec: &SurfaceSpec,
    kinds: &[BindingKind],
    at: &ProbeValues<'_>,
) -> Result<BindingKind, GlobError> {
    let max = spec.count.as_ref().and_then(|one| one.max);
    let is_countable = |one: &&BindingKind| **one != BindingKind::Default || max < Some(1.0);
    for kind in kinds.iter().filter(is_countable) {
        let is_wanted = match kind {
            BindingKind::Default => at.is_wanted(names_of(spec), "default")?,
            BindingKind::Namespace => {
                at.is_wanted(names_of(spec), &namespace_proving(spec, at)?)?
            }
            BindingKind::Named => true,
        };
        if is_wanted {
            return Ok(*kind);
        }
    }
    let first = kinds.iter().find(is_countable).or(kinds.first());
    Ok(first.copied().unwrap_or(BindingKind::Named))
}

/// A name and the kind it is pulled as, of those an `exports` rule reports: the first there is.
fn export_probe_of(
    kinds: Option<&Vec<BindingKind>>,
    symbols: Option<&Vec<String>>,
    filters: Filters<'_>,
) -> Result<Option<(String, BindingKind)>, GlobError> {
    let none = CaptureIndex::new();
    let values = ProbeValues::read("", &none, "", filters);
    let is_reported = |name: &str| -> Result<bool, GlobError> {
        let Some(symbols) = symbols else {
            return Ok(true);
        };
        for one in symbols {
            let is_it = if one == "*" {
                name == "*"
            } else {
                values.is_selected(Some(&Globs::One(one.clone())), name)?
            };
            if is_it {
                return Ok(true);
            }
        }
        Ok(false)
    };
    for kind in kinds.map_or(&[BindingKind::Named][..], Vec::as_slice) {
        let mut names = Vec::new();
        match (kind, symbols) {
            (BindingKind::Namespace, _) => names.push("*".to_owned()),
            (BindingKind::Default, _) => names.push("default".to_owned()),
            (BindingKind::Named, None) => names.push("zzProbeSymbol".to_owned()),
            (BindingKind::Named, Some(symbols)) => {
                for one in symbols.iter().filter(|one| *one != "*") {
                    names.push(one.replace('*', "zzprobe"));
                    names.push(values.name_for(Wanted::all(Some(&Globs::One(one.clone()))), "")?);
                }
            }
        }
        for name in names {
            if is_reported(&name)? {
                return Ok(Some((name, *kind)));
            }
        }
    }
    Ok(None)
}

/// Why a rule of `exports` cannot name such a symbol.
fn export_symbol_refused(symbol: &str, filters: Filters<'_>) -> Option<String> {
    if is_about_paths(symbol) {
        return Some(format!(
            "names \"{symbol}\", and `exports` judges the first name of a path alone, with no `::` and no `\\*`. Write that name, or say the path in the `symbols` of an `imports.deny`."
        ));
    }
    if let Some(why) = class_refused(symbol) {
        return Some(format!("writes \"{symbol}\", {why}"));
    }
    stray_brace(symbol, filters).or_else(|| {
        (!captures_in(symbol).is_empty()).then(|| {
            format!("writes \"{symbol}\", and `exports` is beside the tree, where no path declares a capture.")
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Judging {
    /// A file, by its name up to the first dot.
    File,
    /// A file, by its name up to the last dot.
    Whole,
    Folder,
}

fn naming_message_of(spec: &NamingRule, subject: Judging) -> String {
    let what = match subject {
        Judging::Folder => "This folder's name",
        Judging::File => "The concept name in front of the stereotype",
        Judging::Whole => "This file's name",
    };
    match spec {
        NamingRule::Convention(name) => format!(
            "{what} is {name} here — {}.",
            convention(name).map_or("", |one| one.shape)
        ),
        NamingRule::Regex {
            message: Some(message),
            ..
        }
        | NamingRule::Like {
            message: Some(message),
            ..
        } => message.clone(),
        NamingRule::Like { .. } => {
            "A file here is named after its folder, so its concept name is the folder's own."
                .to_owned()
        }
        NamingRule::Regex { regex, .. } => format!("{what} matches /{regex}/ here."),
    }
}

/// The node's probe path with the subject replaced by a name the convention rejects.
fn naming_probe_of(
    pattern_source: &str,
    subject: usize,
    probe: &str,
    violating: &str,
) -> Result<String, Thrown> {
    // `new RegExp(patternSource, "d")`: the flag is in the error a bad pattern throws.
    let compiled = JsRegex::with_flags(pattern_source, "d")?;
    let Some(span) = compiled.group_range(probe, subject) else {
        return Ok(probe.to_owned());
    };
    Ok(format!(
        "{}{violating}{}",
        probe.get(..span.start).unwrap_or(""),
        probe.get(span.end..).unwrap_or("")
    ))
}

/// Whether a rule judges a file's name up to its last dot.
fn is_whole(naming: &NamingRule) -> bool {
    matches!(
        naming,
        NamingRule::Regex {
            whole: Some(true),
            ..
        }
    )
}

/// The last segment of a path, with the part a rule judges in a group: up to the first dot, or up
/// to the last.
fn judged_basename(whole: bool) -> &'static str {
    if whole {
        r"([^/]+?)(?:\.[^/.]*)?"
    } else {
        "([^/.]+)[^/]*"
    }
}

/// The pattern a rule holds a subject to.
fn convention_source_of(naming: &NamingRule) -> Option<String> {
    match naming {
        NamingRule::Convention(one) => convention(one).map(|found| found.source.to_owned()),
        NamingRule::Regex { regex, .. } => Some(regex.clone()),
        NamingRule::Like { .. } => None,
    }
}

/// Whether an alternative of a file key takes any name: `*`, or a capture alone.
fn takes_any_name(alternative: &str) -> bool {
    matches!(
        tokens(alternative).as_slice(),
        [Token::Star | Token::DoubleStar | Token::Capture(..)]
    )
}

/// Names of many shapes, to find one that a convention refuses and that a key takes, or leaves.
fn names_of_every_shape() -> Vec<String> {
    let mut out: Vec<String> = VIOLATING_CANDIDATES.map(ToOwned::to_owned).to_vec();
    for lead in ["z", "Z", "b", "B", "0", "_", "-", "$", " "] {
        for rest in [
            "", "z", "zProbe", "z-probe", "z_probe", "Z_PROBE", "z probe", "z.z",
        ] {
            out.push(format!("{lead}{rest}"));
        }
    }
    out
}

/// What a rule judges of the file at `path`, where it selects it: the group that holds the name.
fn judged_name(selecting: &JsRegex, subject: usize, path: &str) -> Option<String> {
    selecting
        .exec(path)
        .and_then(|found| found.get(subject).cloned().flatten())
}

/// Whether the judged part of a name varies over the files that an alternative of a key selects.
fn varies(alternative: &str, whole: bool) -> bool {
    let last = alternative.rsplit('/').next().unwrap_or(alternative);
    let wild = |one: &str| one.contains(['*', '{', '[', '?']);
    if !whole {
        return wild(last.split('.').next().unwrap_or(last));
    }
    // A `*` after the last dot written takes dots too: `root.*` selects `root.x.ts`.
    last.rsplit_once('.').map_or(wild(last), |(stem, ending)| {
        wild(stem) || ending.contains(['*', '{'])
    })
}

/// The part of a key whose names vary, as a key: `*.view.ts` of `index.ts|*.view.ts`.
fn varying_part_of(key: &str, whole: bool, aliases: &IndexMap<String, String>) -> Option<String> {
    let all = alternatives_of(key);
    let varying: Vec<String> = all
        .iter()
        .filter(|one| varies(&expand_aliases(one, aliases), whole))
        .cloned()
        .collect();
    match varying.len() {
        0 => None,
        some if some == all.len() => Some(key.to_owned()),
        _ => Some(varying.join("|")),
    }
}

/// The JavaScript `<` on strings: by UTF-16 code unit.
fn js_less(a: &str, b: &str) -> bool {
    a.encode_utf16().lt(b.encode_utf16())
}

fn escape_sibling(literal: &str) -> String {
    let mut out = String::new();
    for one in literal.chars() {
        if ".+^$()|[]\\*?{}".contains(one) {
            out.push('\\');
        }
        out.push(one);
    }
    out
}

/// `name`: the key with every run of non-alphanumerics a dash, one leading and one trailing dash
/// dropped.
fn root_name_of(key: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for one in strip_slash(key).chars() {
        if one.is_ascii_alphanumeric() {
            out.push(one);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    let out = out.strip_prefix('-').unwrap_or(&out);
    out.strip_suffix('-').unwrap_or(out).to_owned()
}

/// Where a tree key puts a node: its path as a glob, as a regex source with its captures, and
/// the next free group.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Placement {
    glob: String,
    source: String,
    captures: CaptureIndex,
    next_group: usize,
}

impl Placement {
    /// Above every root of the tree.
    fn top() -> Self {
        Self {
            glob: String::new(),
            source: String::new(),
            captures: CaptureIndex::new(),
            next_group: 1,
        }
    }
}

/// Whether a key with a capture begins with a literal one, as `crates/modules/{module}` does with
/// `crates`.
pub fn is_captured_below(key: &str, literal: &str) -> bool {
    key.contains('{')
        && key
            .strip_prefix(literal)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A node's path under its parent's: its key's alternatives joined to the parent's path, a
/// capturing or wildcard key excluding what a literal sibling covers. A literal that is a leading
/// part of a key with a capture (`crates/` beside `crates/modules/{module}/`) excludes nothing from
/// it: it would take the whole key away, and the two hold together instead. A key of wildcards alone
/// (`domain/**/` beside `domain/`) is still the literal's.
fn place_key<'k>(
    key: &str,
    siblings: impl Iterator<Item = &'k String>,
    parent: &Placement,
    aliases: &IndexMap<String, String>,
) -> Result<Placement, Thrown> {
    // Asked of the whole key, which the filter's own `|` would part.
    if names_a_filter(key) {
        return Err(Thrown(no_filter_here(key)));
    }
    let alternatives: Vec<String> = alternatives_of(key)
        .iter()
        .map(|one| expand_aliases(one, aliases))
        .collect();
    // Asked after the aliases, whose names may have any character, and of the whole key, which the
    // `|` of a filter would part. Where no alias is in it, it is told as its author wrote it.
    let expanded = alternatives.join(" | ");
    let is_as_written = alternatives == alternatives_of(key);
    no_stray_brace(
        if is_as_written { key } else { &expanded },
        Filters::default(),
    )?;
    let leads_the_key = |literal: &str| {
        alternatives
            .iter()
            .any(|one| is_captured_below(one, literal))
    };
    let literal_siblings: Vec<String> = siblings
        .filter(|sibling| sibling.as_str() != key)
        .flat_map(|sibling| alternatives_of(sibling))
        .filter(|sibling| !sibling.contains(['*', '{']) && !leads_the_key(sibling))
        .collect();
    let first = alternatives.first().cloned().unwrap_or_default();

    if alternatives.len() > 1 && alternatives.iter().any(|one| one.contains('{')) {
        return Err(Thrown(format!(
            "key \"{key}\" both names several patterns and declares a capture. A capture has to come from one place, so give the capturing pattern its own key."
        )));
    }

    let joined_glob = if parent.glob.is_empty() {
        first.clone()
    } else {
        format!("{}/{first}", parent.glob)
    };
    let compiled_first = glob_to_regex_source(
        &first,
        &parent.captures,
        GlobOptions::declaring(parent.next_group),
    )?;
    let (compiled_source, compiled_captures) = if alternatives.len() == 1 {
        (compiled_first.source.clone(), compiled_first.captures)
    } else {
        let sources = alternatives
            .iter()
            .map(|one| {
                glob_to_regex_source(
                    one,
                    &parent.captures,
                    GlobOptions::declaring(parent.next_group),
                )
                .map(|compiled| compiled.source)
            })
            .collect::<Result<Vec<_>, _>>()?;
        (
            format!("(?:{})", sources.join("|")),
            compiled_first.captures,
        )
    };

    let guarded = if !literal_siblings.is_empty() && first.contains(['*', '{']) {
        let escaped: Vec<String> = literal_siblings
            .iter()
            .map(|one| escape_sibling(one))
            .collect();
        format!("(?!(?:{})(?:/|$)){compiled_source}", escaped.join("|"))
    } else {
        compiled_source
    };
    let path_source = if parent.source.is_empty() {
        guarded
    } else {
        format!("{}/{guarded}", parent.source)
    };
    let next_group = parent.next_group + compiled_captures.len() - parent.captures.len();
    Ok(Placement {
        glob: joined_glob,
        source: path_source,
        captures: compiled_captures,
        next_group,
    })
}

/// A node that states a key a family the core does not own claims, placed as the core places it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedNode {
    /// The name its rules go by (`crates-modules-module/domain`).
    pub name: String,
    /// Where the node is written, in the expanded manifest.
    pub path: ManifestPath,
    /// Whether the key names a folder.
    pub folder: bool,
    /// The node's path, aliases expanded and captures as written (`crates/modules/{module}/domain`).
    pub glob: String,
    /// The same path as a regex source, anchored at neither end, with a group per capture.
    pub source: String,
    pub captures: CaptureIndex,
    pub next_group: usize,
    /// The claimed keys the node states.
    pub fields: Object,
}

/// Places each claimed node, in the order the tree is written.
pub fn place_claimed_nodes(
    manifest: &Manifest,
    claimed: &[ClaimedNode],
) -> Result<Vec<PlacedNode>, Thrown> {
    fn walk(
        nodes: &IndexMap<String, ManifestNode>,
        parent: &Placement,
        prefix: Option<&str>,
        at: &ManifestPath,
        aliases: &IndexMap<String, String>,
        claimed: &[ClaimedNode],
        out: &mut Vec<PlacedNode>,
    ) -> Result<(), Thrown> {
        for (key, node) in nodes {
            let mut path = at.clone();
            path.push(Segment::from(key.as_str()));
            if !claimed.iter().any(|one| one.path.starts_with(&path)) {
                continue;
            }
            let place = place_key(key, nodes.keys(), parent, aliases)?;
            let name = match prefix {
                None => root_name_of(key),
                Some(prefix) => child_name_of(prefix, key),
            };
            if let Some(found) = claimed.iter().find(|one| one.path == path) {
                out.push(PlacedNode {
                    name: name.clone(),
                    path: path.clone(),
                    folder: is_folder_key(key) || node.children.is_some(),
                    glob: place.glob.clone(),
                    source: place.source.clone(),
                    captures: place.captures.clone(),
                    next_group: place.next_group,
                    fields: found.fields.clone(),
                });
            }
            if let Some(children) = &node.children {
                path.push(Segment::from("children"));
                walk(children, &place, Some(&name), &path, aliases, claimed, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    let root = Placement::top();
    let empty = IndexMap::new();
    let aliases = manifest.aliases.as_ref().unwrap_or(&empty);
    let at = vec![Segment::from("tree")];
    walk(&manifest.tree, &root, None, &at, aliases, claimed, &mut out)?;
    Ok(out)
}

/// One node of the tree, placed as lowering places it: what a drawing of the manifest joins its
/// files, its rules and its text by.
#[derive(Debug, Clone)]
pub struct TreeNode<'m> {
    /// The name its rules go by (`core/src/core`).
    pub name: String,
    /// The key as written.
    pub key: &'m str,
    /// Where the node is written, in the expanded manifest.
    pub path: ManifestPath,
    /// Its parent's index in the list; `None` for a root of the tree.
    pub parent: Option<usize>,
    pub depth: usize,
    /// Whether it is a folder: its key says so, or it has children.
    pub folder: bool,
    /// The key's first alternative, aliases expanded.
    pub pattern: String,
    /// The node's path as a regex source, anchored at neither end.
    pub source: String,
    pub captures: CaptureIndex,
    pub node: &'m ManifestNode,
}

/// What the captures of a rule's node hold in the path of its probe, by their names.
pub fn captures_at_probe(manifest: &Manifest, node: &str, probe: &str) -> Vec<(String, String)> {
    let placed = place_tree(manifest).unwrap_or_default();
    placed
        .iter()
        .filter(|one| one.name == node)
        .find_map(|one| {
            let below = if one.folder { "/" } else { "$" };
            let source = format!("{}{below}", prefixed(&one.source));
            let found = JsRegex::new(&source).ok()?.exec(probe)?;
            let values = one.captures.iter().filter_map(|(name, group)| {
                Some((name.clone(), found.get(*group).cloned().flatten()?))
            });
            Some(values.collect())
        })
        .unwrap_or_default()
}

/// Places every node, each parent before its children, in the order the tree is written.
pub fn place_tree(manifest: &Manifest) -> Result<Vec<TreeNode<'_>>, Thrown> {
    fn walk<'m>(
        nodes: &'m IndexMap<String, ManifestNode>,
        above: &Placement,
        parent: Option<usize>,
        at: &ManifestPath,
        aliases: &IndexMap<String, String>,
        out: &mut Vec<TreeNode<'m>>,
    ) -> Result<(), Thrown> {
        for (key, node) in nodes {
            let place = place_key(key, nodes.keys(), above, aliases)?;
            let mut path = at.clone();
            path.push(Segment::from(key.as_str()));
            let (name, depth) = match parent.and_then(|index| out.get(index)) {
                None => (root_name_of(key), 0),
                Some(parent) => (child_name_of(&parent.name, key), parent.depth + 1),
            };
            let index = out.len();
            out.push(TreeNode {
                name,
                key,
                path: path.clone(),
                parent,
                depth,
                folder: is_folder_key(key) || node.children.is_some(),
                pattern: alternatives_of(key)
                    .first()
                    .map_or_default(|one| expand_aliases(one, aliases)),
                source: place.source.clone(),
                captures: place.captures.clone(),
                node,
            });
            if let Some(children) = &node.children {
                path.push(Segment::from("children"));
                walk(children, &place, Some(index), &path, aliases, out)?;
            }
        }
        Ok(())
    }
    let empty = IndexMap::new();
    let aliases = manifest.aliases.as_ref().unwrap_or(&empty);
    let mut out = Vec::new();
    let at = vec![Segment::from("tree")];
    walk(
        &manifest.tree,
        &Placement::top(),
        None,
        &at,
        aliases,
        &mut out,
    )?;
    Ok(out)
}

/// Every node: the name its rules go by, the keys that lead to it as written, and whether it is a
/// folder.
pub fn nodes_as_written(manifest: &Manifest) -> Result<Vec<(String, String, bool)>, Thrown> {
    let mut out: Vec<(String, String, bool)> = Vec::new();
    for one in place_tree(manifest)? {
        let above = one.parent.and_then(|index| out.get(index));
        let written = above.map_or_else(
            || one.key.to_owned(),
            |(_, above, _)| format!("{}/{}", strip_slash(above), one.key),
        );
        out.push((one.name, written, one.folder));
    }
    Ok(out)
}

/// Each folder that has a layout, by the keys that lead to it as written, with the pattern of its
/// path.
fn folders_as_written(manifest: &Manifest) -> Result<Vec<(String, JsRegex)>, Thrown> {
    let mut written: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for one in place_tree(manifest)? {
        let above = one.parent.and_then(|index| written.get(index));
        let path = above.map_or_else(
            || one.key.to_owned(),
            |above| format!("{}/{}", strip_slash(above), one.key),
        );
        if one.folder && one.node.partial != Some(true) {
            out.push((path.clone(), js_regex(&anchored(&one.source))?));
        }
        written.push(path);
    }
    Ok(out)
}

/// Why a node cannot have the `layout` it states, or has from the folder above.
fn layout_refusal(
    name: &str,
    node: &ManifestNode,
    is_folder: bool,
    unentered: Unentered,
    beneath_strict: bool,
) -> Option<String> {
    let stated = node.layout.as_deref();
    if !is_folder {
        return stated.filter(|one| *one != "open").map(|one| {
            format!("\"{name}\" is a file and states `layout: {one}`, which is about the files of a folder. State it on the folder.")
        });
    }
    if node.partial == Some(true) && (beneath_strict || node.is_strict(beneath_strict)) {
        return Some(format!(
            "\"{name}\" says `partial: true` in a folder that is `layout: strict`, so each of its files would be reported all the same. Name them in `children`, or say `layout: open` in place of `partial`."
        ));
    }
    if !node.is_strict(beneath_strict) {
        return None;
    }
    if unentered.above {
        return Some(format!(
            "\"{name}\" is `layout: strict` in a folder whose name no walk enters, so nothing would say that it is not judged. Say `layout: strict` on that folder, which is then a finding or, named as a root, judged with all in it; or `layout: closed` here."
        ));
    }
    // A root is walked whatever its name, so by itself such a folder may be judged.
    (beneath_strict && unentered.itself).then(|| {
        format!(
            "\"{name}\" is `layout: strict` beneath a folder that is, whose walk enters no folder of this name and reports it whole. Say `layout: closed` or `layout: open` on it, which allows it, or leave the key out."
        )
    })
}

/// Whether a key leads through a folder that no walk enters for its name, or to one.
#[derive(Clone, Copy)]
struct Unentered {
    above: bool,
    itself: bool,
}

impl Unentered {
    fn of(alternatives: &[String]) -> Self {
        let mut out = Self {
            above: false,
            itself: false,
        };
        for one in alternatives {
            let (above, last) = one.rsplit_once('/').unwrap_or(("", one));
            out.above |= is_never_walked(above);
            out.itself |= is_never_walked(last);
        }
        out
    }
}

/// A child's name: its parent's, and its key's first alternative.
fn child_name_of(parent: &str, key: &str) -> String {
    format!(
        "{parent}/{}",
        alternatives_of(key).first().cloned().unwrap_or_default()
    )
}

#[derive(Clone)]
struct Frame {
    path_source: String,
    path_glob: String,
    captures: CaptureIndex,
    next_group: usize,
    allowances: Vec<Allowance>,
    imports_message: String,
    naming: Option<NamingRule>,
    /// Whether the folder is strict, and so those beneath it that state no `layout`.
    strict: bool,
    /// Whether it is in a folder that no walk enters, and that is not strict, which would be a finding.
    unentered: bool,
    lead: Lead,
}

/// The folders at the start of a node's path that are written out, and whether that is all of it.
#[derive(Clone)]
struct Lead {
    path: String,
    whole: bool,
}

impl Lead {
    fn below(&self, alternatives: &[String]) -> Self {
        let mut out = self.clone();
        let [key] = alternatives else {
            out.whole = false;
            return out;
        };
        let plain = |one: char| one.is_alphanumeric() || matches!(one, '_' | '-' | '.' | ' ' | '@');
        for name in key.split('/').filter(|one| !one.is_empty()) {
            out.whole = out.whole && name.chars().all(plain);
            if !out.whole {
                break;
            }
            if !out.path.is_empty() {
                out.path.push('/');
            }
            out.path.push_str(name);
        }
        out
    }
}

struct Merged {
    allowances: Vec<Allowance>,
    imports_message: String,
}

fn globs_of(globs: Option<&Globs>) -> Vec<String> {
    globs.map_or_default(Globs::list)
}

fn many(list: Vec<String>) -> PatternList {
    PatternList::Many(list)
}

fn non_empty(list: Vec<String>) -> Option<PatternList> {
    (!list.is_empty()).then_some(PatternList::Many(list))
}

/// Patterns that a whole name is held to.
fn names(
    globs: &Globs,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<PatternList, Thrown> {
    let sources = globs
        .list()
        .iter()
        .map(|one| referring_source(one, captures, filters).map(|one| anchored(&one)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(many(sources))
}

struct Lowering<'m> {
    aliases: &'m IndexMap<String, String>,
    filters: Filters<'m>,
    scopes: &'m [ResolveScope],
    languages: &'m [ProbeLanguage],
    substitutions: &'m [Substitution],
    /// As [`EntryNode::is_shown`] has it.
    is_shown: bool,
    /// The path of each folder walked, as a glob.
    folders: Vec<String>,
    rules: LoweredRules,
}

impl<'m> Lowering<'m> {
    /// Each path of an `except`, by the captures of the node that states it.
    fn except(
        &self,
        globs: Option<&Globs>,
        captures: &CaptureIndex,
    ) -> Result<Vec<String>, Thrown> {
        globs_of(globs)
            .iter()
            .map(|one| {
                let glob = expand_aliases(one, self.aliases);
                Ok(excepting(&glob, captures, self.filters)?)
            })
            .collect()
    }

    /// What an entry is proved with. In a sector of an end state that is shown to report it need not be
    /// found: a capture has another value there, of which `matchNot` may leave no name.
    fn unless_shown<T>(
        &self,
        found: Result<T, GlobError>,
        otherwise: impl FnOnce() -> T,
    ) -> Result<T, Thrown> {
        match found {
            Err(_) if self.is_shown => Ok(otherwise()),
            other => Ok(other?),
        }
    }

    fn as_pattern(&self, glob: &str) -> Result<String, Thrown> {
        Ok(whole(
            &glob_to_regex_source(
                &expand_aliases(glob, self.aliases),
                &CaptureIndex::new(),
                GlobOptions::referring(1),
            )?
            .source,
        ))
    }

    fn as_patterns(&self, globs: &Globs) -> Result<Vec<String>, Thrown> {
        globs
            .list()
            .iter()
            .map(|one| self.as_pattern(one))
            .collect()
    }

    fn optional_patterns(&self, globs: Option<&Globs>) -> Result<Option<PatternList>, Thrown> {
        globs.map(|one| self.as_patterns(one).map(many)).transpose()
    }

    /// A file the first of `globs` selects, named for `stem`.
    fn probe_file_in(&self, globs: &Globs, stem: &str) -> String {
        let glob = expand_aliases(
            &globs.list().into_iter().next().unwrap_or_default(),
            self.aliases,
        );
        let (folder, last) = match glob.rfind('/') {
            Some(at) => (
                Some(glob.get(..at).unwrap_or("").to_owned()),
                glob.get(at + 1..).unwrap_or("").to_owned(),
            ),
            None => (None, glob.clone()),
        };
        if !last.contains('.') {
            return self.probe_in(&glob, stem);
        }
        probe_path_of(
            folder.as_deref().unwrap_or(""),
            &probe_path_of(&replace_wildcards(&last, stem), ""),
        )
    }

    /// The probe of a root's taxonomy: a file in a folder that no key takes. A sibling key with a
    /// capture may take the first, as `src/{m}/` does beside `src/`, so there it goes as deep as the
    /// tree does. Where a key takes them all the taxonomy has nothing to report, and it is named.
    fn taxonomy_probe(
        &mut self,
        key: &str,
        root: &str,
        manifest: &Manifest,
    ) -> Result<String, Thrown> {
        let beside_a_capture = manifest
            .tree
            .keys()
            .flat_map(|one| alternatives_of(one))
            .any(|one| is_captured_below(&expand_aliases(&one, self.aliases), root));
        if !beside_a_capture {
            return Ok(self.probe_in(&format!("{root}/zzprobe"), "stray"));
        }
        let folders = folders_as_written(manifest)?;
        let deepest = folders
            .iter()
            .map(|(written, _)| written.matches('/').count())
            .max()
            .unwrap_or(0);
        let mut folder = root.to_owned();
        let mut taker = None;
        for _ in 0..=deepest {
            folder.push_str("/zzprobe");
            let path = probe_path_of(&folder, "");
            taker = folders.iter().find(|(_, pattern)| pattern.test(&path));
            if taker.is_none() {
                break;
            }
        }
        if let Some((taker, _)) = taker {
            self.rules.refusals.push(format!(
                "\"{key}\" is closed, and \"{taker}\" takes every folder beneath it, so \"{}/taxonomy\" can never report. Say `layout: open` on \"{key}\", or narrow \"{taker}\".",
                strip_slash(key)
            ));
        }
        Ok(self.probe_in(&folder, "stray"))
    }

    /// The manifest's `exports` restrictions, each probed from outside the module it guards.
    fn lower_exports<'r>(
        &mut self,
        exports: impl Iterator<Item = &'r ExportRestriction>,
    ) -> Result<(), Thrown> {
        for rule in exports {
            let mut symbols = rule.symbols.iter().flatten();
            if let Some(refusal) = symbols.find_map(|one| export_symbol_refused(one, self.filters))
            {
                self.rules
                    .refusals
                    .push(format!("exports rule \"{}\" {refusal}", rule.name));
                continue;
            }
            let is_of_modules = rule
                .kinds
                .iter()
                .flatten()
                .any(|one| *one == BindingKind::Namespace);
            let is_star =
                |list: &Vec<String>| !list.is_empty() && list.iter().all(|one| one == "*");
            if !is_of_modules && rule.symbols.as_ref().is_some_and(is_star) {
                self.rules.refusals.push(format!(
                    "exports rule \"{}\" names \"*\" alone, which is the whole module of an `import * as`, and its `kinds` have no `namespace`. Add it, or leave `symbols` out for every name.",
                    rule.name
                ));
                continue;
            }
            let first = rule.kinds.as_ref().and_then(|list| list.first().copied());
            let first = first.unwrap_or(BindingKind::Named);
            let probed = export_probe_of(rule.kinds.as_ref(), rule.symbols.as_ref(), self.filters)?;
            let is_of_names = rule
                .kinds
                .as_ref()
                .is_none_or(|list| list.is_empty() || list.contains(&BindingKind::Named));
            if rule.probe.is_none() && probed.is_none() && !is_of_names {
                self.rules.refusals.push(format!(
                    "exports rule \"{}\" could never report: an import of the kind `namespace` has the name `*`, one of the kind `default` has the name `default`, and its `symbols` take neither. Leave `symbols` out, or add `named` to `kinds`.",
                    rule.name
                ));
                continue;
            }
            let (symbol, kind) = match &rule.probe {
                Some(probe) => (probe.symbol.clone(), first),
                // One that reports nothing is refused for its probe.
                None => probed.unwrap_or_else(|| ("zzprobe".to_owned(), first)),
            };
            let to = probe_path_of(
                &expand_aliases(
                    &rule.module.list().into_iter().next().unwrap_or_default(),
                    self.aliases,
                ),
                "",
            );
            let except = self.except(rule.except.as_ref(), &CaptureIndex::new())?;
            let from_not = rule.except.is_some().then_some(except);
            let authored = rule.probe.as_ref().and_then(|probe| probe.from.clone());
            if let Some(from) = authored.as_ref().filter(|one| self.scope_of(one).is_none()) {
                self.rules.refusals.push(format!(
                    "exports rule \"{}\" is probed from \"{from}\", which no resolve scope covers, so no language would read the probe. Name a file in the scope of the language it is written in.",
                    rule.name
                ));
                continue;
            }
            let from = match authored {
                Some(from) => from,
                None => self.importer_in_the_language_of(&to, from_not.as_deref())?,
            };
            self.rules.exports.push(ExportRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                probe: ExportProbe {
                    from,
                    to,
                    symbol,
                    kind: Some(kind),
                    source: rule.probe.as_ref().map(|probe| probe.source.clone()),
                },
                from: PatternList::One(EVERY_FILE.to_owned()),
                from_not: from_not.map(many),
                to: many(self.as_patterns(&rule.module)?),
                to_not: None,
                symbols: rule.symbols.clone(),
                kinds: rule.kinds.clone(),
                fix: rule.fix,
            });
        }
        Ok(())
    }

    /// The first scope that covers a path.
    fn scope_of(&self, path: &str) -> Option<&ResolveScope> {
        self.scopes.iter().find(|one| one.files.test(path))
    }

    /// The language a guarded module is written in: the only one there is, or that of the scope
    /// that covers it. `None` for one that no path tells, such as a package.
    fn language_of_module(&self, module: &str) -> Option<&ProbeLanguage> {
        let first = self.scopes.first()?;
        let id = if self.scopes.iter().all(|one| one.language == first.language) {
            Some(first.language.as_str())
        } else {
            self.scope_of(module).map(|one| one.language.as_str())
        };
        let covers_a_file_in_it = |one: &&ProbeLanguage| {
            one.extensions.first().is_some_and(|extension| {
                self.scope_of(&format!("{module}/zzprobe{extension}"))
                    .is_some_and(|scope| scope.language == one.id)
            })
        };
        match id {
            Some(id) => self.languages.iter().find(|one| one.id == id),
            None => self.languages.iter().find(covers_a_file_in_it),
        }
    }

    /// The importer an `exports` rule is proved from: outside of everything where the module's
    /// language is read there, and otherwise in the first folder of the tree that is of it and
    /// that the rule does not except.
    fn importer_in_the_language_of(
        &self,
        module: &str,
        except: Option<&[String]>,
    ) -> Result<String, Thrown> {
        let outside = self.probe_outside("anywhere", "packages/zzprobe");
        let Some(language) = self.language_of_module(module) else {
            return Ok(outside);
        };
        let extension = language.extensions.first().map_or("", String::as_str);
        let except = except
            .iter()
            .flat_map(|list| list.iter())
            .map(|one| js_regex(one))
            .collect::<Result<Vec<_>, _>>()?;
        let folders = self
            .folders
            .iter()
            .map(|folder| probe_path_of(folder, &format!("zzprobe{extension}")));
        let found = std::iter::once(outside.clone())
            .chain(folders)
            .find(|path| {
                self.scope_of(path)
                    .is_some_and(|scope| scope.language == language.id)
                    && !except.iter().any(|one| one.test(path))
            });
        Ok(found.unwrap_or(outside))
    }

    /// The manifest's `graph` rules: cycles, orphans and reach.
    fn lower_graph(&mut self, graph: &GraphSpec) -> Result<(), Thrown> {
        for rule in graph.cycles.iter().flatten() {
            let a = self.probe_file_in(&rule.within, "zz-alpha");
            let b = self.probe_file_in(&rule.within, "zz-beta");
            self.rules.graph.cycles.push(GraphCycleRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                probe: GraphProbe {
                    edges: vec![(a.clone(), b.clone()), (b, a)],
                    files: None,
                },
                within: many(self.as_patterns(&rule.within)?),
                within_not: self.optional_patterns(rule.within_not.as_ref())?,
            });
        }
        for rule in graph.orphans.iter().flatten() {
            let build_targets = rule.build_targets == Some(true);
            if rule.entry.is_none() && !build_targets {
                self.rules.refusals.push(format!(
                    "the orphans rule {} names no file that nothing has to import, so it would report whatever starts the program. State `entry`, or `buildTargets: true`.",
                    json_quote(&rule.name)
                ));
            }
            let file = self.probe_file_in(&rule.within, "zz-orphan");
            self.rules.graph.orphans.push(GraphOrphanRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                probe: GraphProbe {
                    edges: Vec::new(),
                    files: Some(vec![file]),
                },
                within: many(self.as_patterns(&rule.within)?),
                within_not: self.optional_patterns(rule.within_not.as_ref())?,
                entry: match &rule.entry {
                    Some(entry) => many(self.as_patterns(entry)?),
                    None => many(Vec::new()),
                },
                build_targets,
            });
        }
        for rule in graph.reach.iter().flatten() {
            let origin = self.probe_file_in(&rule.from, "zz-origin");
            let target = self.probe_file_in(&rule.to, "zz-target");
            self.rules.graph.reach.push(GraphReachRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                probe: GraphProbe {
                    edges: vec![(origin, target)],
                    files: None,
                },
                from: many(self.as_patterns(&rule.from)?),
                from_not: self.optional_patterns(rule.from_not.as_ref())?,
                to: many(self.as_patterns(&rule.to)?),
                to_not: self.optional_patterns(rule.to_not.as_ref())?,
                via: self.optional_patterns(rule.via.as_ref())?,
            });
        }
        Ok(())
    }

    fn compile(
        glob: &str,
        captures: &CaptureIndex,
        options: GlobOptions,
    ) -> Result<GlobCompilation, Thrown> {
        Ok(glob_to_regex_source(glob, captures, options)?)
    }

    /// The endings of the files that are judged: those of the packs that the manifest reaches.
    fn read_endings(&self) -> Vec<&'m str> {
        let reached = self.languages.iter().enumerate().filter(|(index, one)| {
            if self.scopes.is_empty() {
                *index == 0
            } else {
                self.scopes.iter().any(|scope| scope.language == one.id)
            }
        });
        reached
            .flat_map(|(_, one)| one.extensions.iter().map(String::as_str))
            .collect()
    }

    fn extension_for(&self, folder: &str) -> String {
        let probe = format!("{folder}/zzprobe");
        let scope = self.scopes.iter().find(|one| one.files.test(&probe));
        scope
            .and_then(|scope| self.languages.iter().find(|one| one.id == scope.language))
            .and_then(|language| language.extensions.first().cloned())
            .unwrap_or_default()
    }

    fn probe_in(&self, folder_glob: &str, stem: &str) -> String {
        let extension = self.extension_for(&probe_path_of(folder_glob, ""));
        probe_path_of(folder_glob, &format!("{stem}{extension}"))
    }

    fn probe_outside(&self, stem: &str, like_folder: &str) -> String {
        format!("packages/zzprobe/{stem}{}", self.extension_for(like_folder))
    }

    fn stray_basename_for(
        admitted: &[String],
        extension: &str,
        rule_name: &str,
    ) -> Result<String, Thrown> {
        let candidates = [
            format!("zzprobe-stray{extension}"),
            "zzprobe-stray".to_owned(),
            "zzprobe.stray.zz".to_owned(),
        ];
        let compiled = admitted
            .iter()
            .map(|pattern| js_regex(pattern))
            .collect::<Result<Vec<_>, _>>()?;
        candidates
            .into_iter()
            .find(|candidate| !compiled.iter().any(|pattern| pattern.test(candidate)))
            .ok_or_else(|| {
                Thrown(format!(
                    "\"{rule_name}\" admits every file name this compiler can think of, so it enumerates nothing. A folder that does not police its file names is `layout: \"open\"`; say so."
                ))
            })
    }

    fn merge_imports(
        &self,
        frame: &Frame,
        spec: Option<&ImportsSpec>,
        captures: &CaptureIndex,
        node: &str,
        provenance: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Merged, Thrown> {
        let Some(spec) = spec else {
            return Ok(Merged {
                allowances: frame.allowances.clone(),
                imports_message: frame.imports_message.clone(),
            });
        };
        let compile_allow = |glob: &str| -> Result<String, Thrown> {
            Ok(whole(&referring_source(
                &expand_aliases(glob, self.aliases),
                captures,
                self.filters,
            )?))
        };
        let mut own = Vec::new();
        for glob in globs_of(spec.allow.as_ref()) {
            own.push(Allowance {
                node: node.to_owned(),
                kind: AllowanceKind::Allow,
                entry: expand_aliases(&glob, self.aliases),
                pattern: Some(compile_allow(&glob)?),
                fragment: provenance("allow"),
            });
        }
        for name in spec.external.iter().flatten() {
            own.push(Allowance {
                node: node.to_owned(),
                kind: AllowanceKind::External,
                entry: name.clone(),
                pattern: None,
                fragment: provenance("external"),
            });
        }
        let dropping = spec.reset == Some(true) || spec.unrestricted == Some(true);
        let allowances = if dropping {
            own
        } else {
            let mut all = frame.allowances.clone();
            all.extend(own);
            all
        };
        Ok(Merged {
            allowances,
            imports_message: spec
                .message
                .clone()
                .unwrap_or_else(|| frame.imports_message.clone()),
        })
    }

    /// The nearest descendants, at any depth, that state their own import policy.
    fn overriding_descendants(
        from: &ManifestNode,
        at_path: &str,
        at_captures: &CaptureIndex,
        at_group: usize,
    ) -> Result<Vec<String>, Thrown> {
        let mut out = Vec::new();
        for (child_key, child) in from.children.iter().flatten() {
            for one in alternatives_of(child_key) {
                let compiled = Self::compile(&one, at_captures, GlobOptions::declaring(at_group))?;
                let source = format!("{at_path}/{}", compiled.source);
                let child_group = at_group + compiled.captures.len() - at_captures.len();
                if child.imports.is_some() {
                    out.push(if is_folder_key(child_key) {
                        prefixed(&format!("{source}/"))
                    } else {
                        anchored(&source)
                    });
                } else if is_folder_key(child_key) {
                    out.extend(Self::overriding_descendants(
                        child,
                        &source,
                        &compiled.captures,
                        child_group,
                    )?);
                }
            }
        }
        Ok(out)
    }

    /// The rule a folder's name is for the files directly in it. A key that states a name of its own
    /// takes its files out of it, and the probe is a file of none of those.
    fn lower_folder_name(
        &mut self,
        name: &str,
        node: &ManifestNode,
        placed: &Placement,
        naming: &NamingRule,
    ) -> Result<(), Thrown> {
        let whole = is_whole(naming);
        let rule_name = format!("{name}/naming");
        let elsewhere = named_by_their_own_key(node, placed, self.aliases)?;
        let pattern = anchored(&format!("{}/{}", placed.source, judged_basename(whole)));
        let shape = js_regex(&convention_source_of(naming).unwrap_or_default())?;
        // `new RegExp(pattern, "d")`: the flag is in the error a bad pattern throws.
        let selecting = JsRegex::with_flags(&pattern, "d")?;
        let excluded = elsewhere
            .iter()
            .map(|one| js_regex(one))
            .collect::<Result<Vec<_>, _>>()?;
        let judged = |path: &String| {
            !excluded.iter().any(|one| one.test(path))
                && judged_name(&selecting, placed.next_group, path)
                    .is_some_and(|judged| !shape.test(&judged))
        };

        let extension = self.extension_for(&probe_path_of(&placed.glob, ""));
        let folders = paths_selected(&placed.glob, None)?;
        let mut stems = vec![violating_sample_for(Naming::from(naming), &rule_name)?];
        stems.extend(names_of_every_shape());
        let strays = stems.iter().flat_map(|stem| {
            [extension.as_str(), ".zz", ""].map(|ending| format!("{stem}{ending}"))
        });
        // What a key names by a literal, a `*` beside it leaves to the folder.
        let files = || {
            node.children
                .iter()
                .flatten()
                .filter(|(key, child)| !is_folder_key(key) && child.children.is_none())
        };
        let own_names = files().flat_map(|(key, _)| alternatives_of(key));
        let leaves: Vec<String> = strays.chain(own_names).collect();
        let probe = folders
            .iter()
            .flat_map(|folder| leaves.iter().map(move |leaf| format!("{folder}/{leaf}")))
            .find(judged);
        let Some(path) = probe else {
            // A key that takes any name leaves the folder's no file that breaks it. It is still
            // what the folders beneath inherit.
            let takes_any = files().any(|(key, child)| {
                has_a_name_of_its_own(child)
                    && alternatives_of(key).iter().any(|one| takes_any_name(one))
            });
            let is_inherited = node
                .children
                .iter()
                .flatten()
                .any(|(key, child)| is_folder_key(key) || child.children.is_some());
            if !takes_any {
                let why = if elsewhere.is_empty() {
                    "this compiler finds no file directly in it whose name breaks it".to_owned()
                } else {
                    format!(
                        "each file this compiler tried is well named, or belongs to a key of \"{name}\" that states a `name` of its own"
                    )
                };
                self.rules.refusals.push(format!(
                    "naming rule \"{rule_name}\" has no probe: {why}. A rule that nothing proves is not known to report. Change the folder's name, or narrow the keys beneath it."
                ));
            } else if node.name.is_some() && !is_inherited {
                self.rules.refusals.push(format!(
                    "\"{name}\" states a `name` that judges nothing: a key beneath it takes every file and states one of its own. Leave one of the two out."
                ));
            }
            return Ok(());
        };
        let (name, place) = named(id_of(naming), rule_name);
        self.rules.structure.naming.push(StructureNaming {
            name,
            place,
            message: naming_message_of(naming, if whole { Judging::Whole } else { Judging::File }),
            probe: PathProbe { path },
            file: many(vec![pattern]),
            file_not: non_empty(elsewhere),
            subject: placed.next_group,
            convention: convention_source_of(naming),
            same_as: None,
            whole,
        });
        Ok(())
    }

    /// The convention a file key states itself, over the files it selects by a name that varies.
    fn lower_file_name(
        &mut self,
        name: &str,
        key: &str,
        siblings: &IndexMap<String, ManifestNode>,
        parent: &Placement,
        naming: &NamingRule,
    ) -> Result<(), Thrown> {
        let whole = is_whole(naming);
        let Some(varying) = varying_part_of(key, whole, self.aliases) else {
            self.rules.refusals.push(fixed_name_sentence(name));
            return Ok(());
        };
        let placed = place_key(&varying, siblings.keys(), parent, self.aliases)?;
        // The key says which files, and what follows it finds the name in each.
        let pattern = anchored(&format!(
            "(?={}$)(?:.*/)?{}",
            placed.source,
            judged_basename(whole)
        ));
        let subject = placed.next_group;
        let rule_name = format!("{name}/naming");
        let convention = convention_source_of(naming).unwrap_or_default();
        let shape = js_regex(&convention)?;
        let selecting = js_regex(&pattern)?;
        let mut probe = None;
        for one in alternatives_of(&varying) {
            let one = expand_aliases(&one, self.aliases);
            let glob = if parent.glob.is_empty() {
                one
            } else {
                format!("{}/{one}", parent.glob)
            };
            for stem in names_of_every_shape() {
                if probe.is_none() {
                    probe = paths_selected(&glob, Some(&stem))?
                        .into_iter()
                        .find(|path| {
                            judged_name(&selecting, subject, path)
                                .is_some_and(|judged| !shape.test(&judged))
                        });
                }
            }
        }
        let Some(path) = probe else {
            self.rules.refusals.push(format!(
                "naming rule \"{rule_name}\" states /{convention}/, and this compiler finds no name that its key selects and that breaks it. A rule that nothing proves is not known to report. Widen the key, or leave its name out."
            ));
            return Ok(());
        };
        let (name, place) = named(id_of(naming), rule_name);
        self.rules.structure.naming.push(StructureNaming {
            name,
            place,
            message: naming_message_of(naming, if whole { Judging::Whole } else { Judging::File }),
            probe: PathProbe { path },
            file: many(vec![pattern]),
            file_not: None,
            subject,
            convention: Some(convention),
            same_as: None,
            whole,
        });
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the tree walk: one node's keys in the TypeScript lowering's order, over one frame"
    )]
    fn walk(
        &mut self,
        key: &str,
        node: &ManifestNode,
        parent: &Frame,
        name: &str,
        sibling_nodes: &IndexMap<String, ManifestNode>,
        node_path: &ManifestPath,
    ) -> Result<(), Thrown> {
        let alternatives: Vec<String> = alternatives_of(key)
            .iter()
            .map(|one| expand_aliases(one, self.aliases))
            .collect();

        let mut unentered = Unentered::of(&alternatives);
        unentered.above |= parent.unentered;

        if node.partial == Some(true) {
            self.rules.adoption.partial.push(name.to_owned());
        }
        self.rules.ids.extend(ids_stated_at(node, node_path));
        let above = Placement {
            glob: parent.path_glob.clone(),
            source: parent.path_source.clone(),
            captures: parent.captures.clone(),
            next_group: parent.next_group,
        };
        let Placement {
            glob: joined_glob,
            source: path_source,
            captures: compiled_captures,
            next_group,
        } = place_key(key, sibling_nodes.keys(), &above, self.aliases)?;

        let substitutions = self.substitutions;
        let provenance = |field: &str| -> Option<String> {
            let mut path = node_path.clone();
            path.push(Segment::from("imports"));
            path.push(Segment::from(field));
            fragment_of(substitutions, &path)
        };
        let merged = self.merge_imports(
            parent,
            node.imports.as_ref(),
            &compiled_captures,
            name,
            &provenance,
        )?;
        let frame = Frame {
            path_source: path_source.clone(),
            path_glob: joined_glob.clone(),
            captures: compiled_captures.clone(),
            next_group,
            allowances: merged.allowances.clone(),
            imports_message: merged.imports_message,
            naming: match &node.name {
                None => parent.naming.clone(),
                Some(NamingSpec::Off(_)) => None,
                Some(NamingSpec::Rule(rule)) => Some(rule.clone()),
            },
            strict: node.is_strict(parent.strict),
            unentered: unentered.above || (unentered.itself && !node.is_strict(parent.strict)),
            lead: parent.lead.below(&alternatives),
        };

        let is_folder = is_folder_key(key) || node.children.is_some();
        if is_folder {
            self.folders.push(joined_glob.clone());
        }
        let refusal = layout_refusal(name, node, is_folder, unentered, parent.strict);
        self.rules.refusals.extend(refusal);
        let self_pattern = anchored(&path_source);
        if node.imports.as_ref().and_then(|one| one.unrestricted) == Some(true) {
            self.rules.adoption.unrestricted.push(name.to_owned());
            self.rules.unrestricted_paths.push(if is_folder {
                prefixed(&format!("{path_source}/"))
            } else {
                self_pattern.clone()
            });
        }

        if let Some(naming) = frame.naming.clone() {
            let declared_here: Vec<&String> = compiled_captures
                .keys()
                .filter(|one| !parent.captures.contains_key(*one))
                .collect();
            let last_declared = declared_here.last().copied();
            let is_like = matches!(naming, NamingRule::Like { .. });

            let emit = |rules: &mut LoweredRules,
                        rule_name: String,
                        patterns: Vec<String>,
                        file_not: Vec<String>,
                        subject: usize,
                        probe: String,
                        same_as: Option<usize>,
                        judging: Judging|
             -> Result<(), Thrown> {
                let path = match same_as {
                    None => naming_probe_of(
                        patterns.first().map_or("", String::as_str),
                        subject,
                        &probe,
                        &violating_sample_for(Naming::from(&naming), &rule_name)?,
                    )?,
                    Some(_) => probe,
                };
                let (name, place) = named(id_of(&naming), rule_name);
                rules.structure.naming.push(StructureNaming {
                    name,
                    place,
                    message: naming_message_of(&naming, judging),
                    probe: PathProbe { path },
                    file: many(patterns),
                    file_not: non_empty(file_not),
                    subject,
                    convention: convention_source_of(&naming),
                    same_as,
                    whole: judging == Judging::Whole,
                });
                Ok(())
            };

            if is_folder && !is_like {
                if let Some(subject) = last_declared.and_then(|one| compiled_captures.get(one)) {
                    let folder = path_selected(&joined_glob, 0, None)?;
                    let probe = self.probe_in(folder.as_ref().unwrap_or(&joined_glob), "zzprobe");
                    emit(
                        &mut self.rules,
                        format!("{name}/naming-folder"),
                        vec![prefixed(&format!("{path_source}/"))],
                        Vec::new(),
                        *subject,
                        probe,
                        None,
                        Judging::Folder,
                    )?;
                }
                let placed = Placement {
                    glob: joined_glob.clone(),
                    source: path_source.clone(),
                    captures: compiled_captures.clone(),
                    next_group,
                };
                self.lower_folder_name(name, node, &placed, &naming)?;
            }

            if !is_folder && !is_like && node.name.is_some() {
                self.lower_file_name(name, key, sibling_nodes, &above, &naming)?;
            }

            if !is_folder && is_like {
                // One the key states itself is about the names that vary: `root.rs` in
                // `root.rs | *.root.rs` has nothing to compare.
                let stated = node.name.is_some();
                if stated && !alternatives.iter().any(|one| one.contains('*')) {
                    self.rules.refusals.push(fixed_name_sentence(name));
                    return Ok(());
                }
                let naming_compiled = alternatives
                    .iter()
                    .filter(|one| !stated || one.contains('*'))
                    .map(|one| {
                        Self::compile(
                            one,
                            &parent.captures,
                            GlobOptions {
                                declaring: true,
                                next_group: parent.next_group,
                                capturing: true,
                                ..GlobOptions::declaring(parent.next_group)
                            },
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let subject = naming_compiled
                    .first()
                    .and_then(|one| one.wildcards.last().copied());
                let NamingRule::Like { like, .. } = &naming else {
                    return Ok(());
                };
                if names_a_filter(like) {
                    return Err(Thrown(no_filter_here(like)));
                }
                let same_as = parent.captures.get(&like.replace(['{', '}'], "")).copied();
                if same_as.is_none() {
                    return Err(Thrown(format!(
                        "naming at \"{key}\" is like {like}, which no ancestor path declares."
                    )));
                }
                let judged = if stated {
                    alternatives.iter().find(|one| one.contains('*'))
                } else {
                    None
                };
                let probe = match judged {
                    Some(one) if !parent.path_glob.is_empty() => {
                        probe_path_of(&format!("{}/{one}", parent.path_glob), "")
                    }
                    Some(one) => probe_path_of(one, ""),
                    None => probe_path_of(&joined_glob, ""),
                };
                if let (Some(subject), Some(same_as)) = (subject, same_as) {
                    let patterns = naming_compiled
                        .iter()
                        .map(|one| {
                            anchored(&if parent.path_source.is_empty() {
                                one.source.clone()
                            } else {
                                format!("{}/{}", parent.path_source, one.source)
                            })
                        })
                        .collect();
                    emit(
                        &mut self.rules,
                        format!("{name}/naming"),
                        patterns,
                        Vec::new(),
                        subject,
                        probe,
                        Some(same_as),
                        Judging::File,
                    )?;
                }
            }
        }

        let overriding_children =
            Self::overriding_descendants(node, &path_source, &compiled_captures, next_group)?;

        let empty = IndexMap::new();
        let child_entries = node.children.as_ref().unwrap_or(&empty);

        if is_folder {
            if node.partial != Some(true) {
                let rule_name = format!("{name}/layout");
                let admitted = if node.is_open() {
                    vec![ANY_FILE.to_owned()]
                } else {
                    let mut admitted = Vec::new();
                    for child_key in child_entries.keys().filter(|one| !is_folder_key(one)) {
                        for one in alternatives_of(child_key) {
                            admitted.push(anchored(
                                &Self::compile(
                                    &one,
                                    &compiled_captures,
                                    options_for_a_key(&one, &compiled_captures, next_group),
                                )?
                                .source,
                            ));
                        }
                    }
                    admitted
                };
                let folder_probe = probe_path_of(&joined_glob, "");
                let extension = self.extension_for(&folder_probe);
                let stray = if node.is_open() {
                    format!("zzprobe-stray{extension}")
                } else if frame.strict {
                    // An ending no pack reads: what a closed folder would let pass.
                    Self::stray_basename_for(&admitted, ".stray.zz", &rule_name)?
                } else {
                    Self::stray_basename_for(&admitted, &extension, &rule_name)?
                };
                let strict = frame.strict.then(|| {
                    let nobody = std::iter::empty();
                    let whole = place_key(key, nobody, &above, self.aliases)?;
                    let is_root = parent.path_source.is_empty();
                    let beneath = is_root.then(|| format!("{}/", prefixed(&whole.source)));
                    Ok::<_, Thrown>(StrictLayout {
                        under: frame.lead.path.clone(),
                        named: PatternList::One(anchored(&whole.source)),
                        beneath: beneath.map(PatternList::One),
                    })
                });
                self.rules.structure.folders.push(StructureFolder {
                    name: rule_name,
                    message: node
                        .message
                        .clone()
                        .unwrap_or_else(|| "This folder does not admit that file.".to_owned()),
                    probe: PathProbe {
                        path: probe_path_of(&joined_glob, &stray),
                    },
                    folder: PatternList::One(self_pattern.clone()),
                    files: many(admitted),
                    strict: strict.transpose()?,
                });
            }
            for (child_key, child) in child_entries {
                let child_name = child_name_of(name, child_key);
                let mut child_path = node_path.clone();
                child_path.push(Segment::from("children"));
                child_path.push(Segment::from(child_key.as_str()));
                self.walk(
                    child_key,
                    child,
                    &frame,
                    &child_name,
                    child_entries,
                    &child_path,
                )?;
            }
        }

        let emits_own_imports = node.imports.is_some();
        let scope = if is_folder {
            prefixed(&format!("{path_source}/"))
        } else {
            self_pattern.clone()
        };
        let scope_probe = if is_folder {
            self.probe_in(&joined_glob, "zzprobe")
        } else {
            probe_path_of(&joined_glob, "")
        };
        let own_folder = if is_folder {
            probe_path_of(&joined_glob, "")
        } else {
            let path = probe_path_of(&joined_glob, "");
            match path.rfind('/') {
                Some(at) => path.get(..at).unwrap_or("").to_owned(),
                None => path,
            }
        };

        let allow: Vec<String> = frame
            .allowances
            .iter()
            .filter_map(|one| one.pattern.clone())
            .collect();
        let externals: Vec<String> = frame
            .allowances
            .iter()
            .filter(|one| one.kind == AllowanceKind::External)
            .map(|one| one.entry.clone())
            .collect();
        let admits_everything = allow.iter().any(|one| one == "^.*" || one == "^");
        let has_allowlist = !frame.allowances.is_empty() && !admits_everything;

        if emits_own_imports
            && node.imports.as_ref().and_then(|one| one.unrestricted) != Some(true)
            && !has_allowlist
        {
            return Err(Thrown(format!(
                "\"{name}\" states an `imports` policy with no allowlist. If that is deliberate — the tier is not tightened yet and only its prohibitions apply — say `unrestricted: true`, so the gap is a sentence someone wrote rather than an omission nobody noticed."
            )));
        }

        let mut narrower_siblings = Vec::new();
        if emits_own_imports && !is_folder {
            for (sibling_key, sibling) in sibling_nodes {
                if sibling_key == key || sibling.imports.is_none() {
                    continue;
                }
                if is_folder_key(sibling_key) || sibling.children.is_some() {
                    continue;
                }
                for alternative in alternatives_of(sibling_key) {
                    let their_glob = expand_aliases(&alternative, self.aliases);
                    let their_source = Self::compile(
                        &their_glob,
                        &parent.captures,
                        GlobOptions::declaring(parent.next_group),
                    )?
                    .source;
                    let theirs = anchored(&if parent.path_source.is_empty() {
                        their_source
                    } else {
                        format!("{}/{their_source}", parent.path_source)
                    });
                    let their_probe = probe_path_of(
                        &if parent.path_glob.is_empty() {
                            their_glob
                        } else {
                            format!("{}/{their_glob}", parent.path_glob)
                        },
                        "",
                    );
                    // Compiled here, as `new RegExp(selfPattern)` is, only for a sibling that
                    // states imports too.
                    if !js_regex(&self_pattern)?.test(&their_probe) {
                        continue;
                    }
                    if js_regex(&theirs)?.test(&scope_probe) {
                        if js_less(key, sibling_key) {
                            self.rules.refusals.push(format!(
                                "\"{name}\" and its sibling \"{sibling_key}\" select the same files, and each states an `imports` policy. A file under both would be held to both allowlists at once; make them one key, or narrow one of them."
                            ));
                        }
                        continue;
                    }
                    narrower_siblings.push(theirs);
                }
            }
        }

        if emits_own_imports && has_allowlist {
            let mut step_aside = overriding_children;
            step_aside.extend(narrower_siblings);
            self.rules.imports.push(ImportRule {
                name: format!("{name}/imports"),
                place: None,
                node: Some(name.to_owned()),
                message: frame.imports_message.clone(),
                probe: ImportProbe {
                    from: scope_probe.clone(),
                    to: ImportProbeTarget::Local(self.probe_outside("nowhere", &own_folder)),
                    symbol: None,
                },
                from: PatternList::One(scope.clone()),
                from_not: non_empty(step_aside),
                to: None,
                to_not: Some(many(allow)),
                external: None,
                builtin: None,
                symbols: None,
                symbol_globs: Vec::new(),
                symbols_not: None,
                symbols_written: Vec::new(),
                importers: Vec::new(),
                externals: (!externals.is_empty()).then_some(externals),
                allowances: Some(frame.allowances.clone()),
                dependency_kind: None,
            });
        }

        let filters = self.filters;
        let endings = self.read_endings();
        let entries = EntryNode {
            is_folder,
            globs: alternatives
                .iter()
                .map(|one| joined(&parent.path_glob, one))
                .collect(),
            source: &path_source,
            captures: &compiled_captures,
            next_group,
            aliases: self.aliases,
            filters,
            endings: &endings,
            probe: &scope_probe,
            is_shown: self.is_shown,
        };

        let denied = node.imports.as_ref().and_then(|one| one.deny.as_deref());
        let denied = lower_denials(
            denied.unwrap_or_default(),
            &DenyingPlace {
                name,
                node: Some(name),
                scope: &PatternList::One(scope.clone()),
                probe: &scope_probe,
                captures: &compiled_captures,
                aliases: self.aliases,
                filters,
                files: Some(&entries),
            },
        )?;
        self.rules.imports.extend(denied.rules);
        self.rules.refusals.extend(denied.refusals);
        self.rules.refuse_unshown(denied.unshown);

        if let Some(imported_by) = &node.imported_by {
            for allowed in imported_by.allow.list() {
                let referenced: Vec<String> = captures_in(&allowed)
                    .iter()
                    .map(|one| format!("{{{one}}}"))
                    .collect();
                if let Some(first_reference) = referenced.first() {
                    return Err(Thrown(format!(
                        "\"{name}\" allows {} in importedBy, but a capture from this node's own path cannot be used there: importedBy patterns are matched against the importing file, and {first_reference} was declared by this file's path. Use a wildcard (the barrel rules are what stop another module reaching in), or move the restriction to that importer's own node as an `imports` allowlist.",
                        referenced.join(", ")
                    )));
                }
            }
            let as_target = |glob: &str| -> Result<String, Thrown> {
                Ok(whole(&referring_source(
                    &expand_aliases(glob, self.aliases),
                    &compiled_captures,
                    self.filters,
                )?))
            };
            let mut exempt = Vec::new();
            for glob in globs_of(imported_by.match_not.as_ref()) {
                // Behind the node's own path, whose groups it refers to.
                let source =
                    Self::compile(&glob, &compiled_captures, GlobOptions::matching(next_group))?
                        .source;
                exempt.push(anchored(&format!("{path_source}/{source}")));
            }
            let from_not = imported_by
                .allow
                .list()
                .iter()
                .map(|one| as_target(one))
                .collect::<Result<Vec<_>, _>>()?;
            self.rules.imports.push(ImportRule {
                name: format!("{name}/imported-by"),
                place: None,
                node: None,
                message: imported_by.message.clone(),
                probe: ImportProbe {
                    from: self.probe_outside("outsider", &own_folder),
                    to: ImportProbeTarget::Local(scope_probe.clone()),
                    symbol: None,
                },
                from: PatternList::One(EVERY_FILE.to_owned()),
                from_not: Some(many(from_not)),
                to: Some(PatternList::One(if is_folder {
                    prefixed(&format!("{path_source}/"))
                } else {
                    self_pattern
                })),
                to_not: non_empty(exempt),
                external: None,
                builtin: None,
                symbols: None,
                symbol_globs: Vec::new(),
                symbols_not: None,
                symbols_written: Vec::new(),
                importers: Vec::new(),
                externals: None,
                allowances: None,
                dependency_kind: None,
            });
        }

        for (index, spec) in node.members.iter().flatten().enumerate() {
            let rule_name = format!("{name}/members-{index}");
            let refused = refused_as_written(spec);
            let extract = match refused.map_or_else(|| lower_extract(spec, filters), Err) {
                Ok(extract) => extract,
                Err(refusal) => {
                    self.rules
                        .refusals
                        .push(format!("members rule \"{rule_name}\" {refusal}"));
                    continue;
                }
            };
            let about = match entries.scoped(&scope, spec.files.as_ref(), spec.except.as_ref())? {
                Ok(about) => about,
                Err(refusal) => {
                    self.rules
                        .refusals
                        .push(format!("members rule \"{rule_name}\" {refusal}"));
                    continue;
                }
            };
            let doubts = unshown("members", &rule_name, about.doubts.clone());
            self.rules.refuse_unshown(doubts);
            let at_probe = ProbeValues::read(
                about.from.sources().first().map_or("", String::as_str),
                about.captures.first().unwrap_or(&compiled_captures),
                &about.probe,
                filters,
            );
            let as_regex = |globs: &Globs| {
                agreed(&about.captures, |captures| names(globs, captures, filters))?
                    .map_err(|refusal| Thrown(format!("members rule \"{rule_name}\" {refusal}")))
            };
            let listed_in = match &spec.listed_in {
                None => None,
                Some(listing) => {
                    let path = expand_aliases(&listing.file, self.aliases);
                    let in_ = listing.in_.as_ref().map(&as_regex).transpose()?;
                    match lower_listing(listing, &path, in_, &about, filters) {
                        Ok(listing) => Some(listing),
                        Err(refusal) => {
                            self.rules
                                .refusals
                                .push(format!("members rule \"{rule_name}\" {refusal}"));
                            continue;
                        }
                    }
                }
            };
            let wanted = Wanted {
                globs: spec.match_.as_ref(),
                left_out: [spec.match_not.as_ref(), spec.allow.as_ref()],
            };
            let kind_and_name = || match &spec.kinds {
                Some(kinds) => member_named(&rule_name, (spec.subject, kinds), wanted, &at_probe)
                    .map(|(kind, name)| (Some(kind), name)),
                None => Ok((None, at_probe.name_for(wanted, "zzProbeMember")?)),
            };
            let probe = match &spec.probe {
                None => {
                    let any = spec.kinds.as_ref().and_then(|kinds| kinds.first().copied());
                    let (kind, name) =
                        self.unless_shown(kind_and_name(), || (any, "zzProbeMember".to_owned()))?;
                    MemberProbe {
                        from: about.probe.clone(),
                        name,
                        in_: match &spec.in_ {
                            Some(holders) => Some(at_probe.holder_for(holders)?),
                            None => None,
                        },
                        declares: spec
                            .declares
                            .as_ref()
                            .and_then(|list| list.first().copied()),
                        kind,
                        source: None,
                    }
                }
                Some(authored) => MemberProbe {
                    from: about.probe.clone(),
                    name: authored.name.clone(),
                    in_: None,
                    declares: None,
                    kind: None,
                    source: Some(authored.source.clone()),
                },
            };
            let (stated, place) = named(spec.id.as_ref(), rule_name.clone());
            let rule = MemberRule {
                name: stated,
                place,
                node: Some(name.to_owned()),
                of_files: spec.files.is_some(),
                message: spec.message.clone(),
                probe,
                from: about.from.clone(),
                from_not: about.from_not.clone(),
                subject: spec.subject,
                kinds: spec.kinds.clone(),
                tests: spec.tests,
                in_: spec.in_.as_ref().map(&as_regex).transpose()?,
                declares: spec.declares.clone(),
                match_: spec.match_.as_ref().map(&as_regex).transpose()?,
                match_written: spec.match_.as_ref().map_or_default(Globs::list),
                match_not: spec.match_not.as_ref().map(&as_regex).transpose()?,
                allow: spec.allow.as_ref().map(&as_regex).transpose()?,
                listed_in,
                extract,
            };
            self.rules.members.push(rule);
        }

        for (index, spec) in node.surface.iter().flatten().enumerate() {
            let rule_name = format!("{name}/surface-{index}");
            let demands = [
                spec.allow.is_some(),
                spec.convention.is_some(),
                spec.count.is_some(),
            ]
            .iter()
            .filter(|one| **one)
            .count();
            if demands > 1 {
                return Err(Thrown(format!(
                    "surface rule \"{rule_name}\" states more than one of allow, convention and count. A rule makes one demand; write one entry per demand."
                )));
            }
            let mut speaks_of = kinds_of_items(&rule_name, spec)?;
            if let Some(refusal) = speaks_of.as_ref().and_then(|_| names_no_item(spec)) {
                self.rules
                    .refusals
                    .push(format!("surface rule \"{rule_name}\" {refusal}"));
                continue;
            }
            let about = match entries.scoped(&scope, spec.files.as_ref(), spec.except.as_ref())? {
                Ok(about) => about,
                Err(refusal) => {
                    self.rules
                        .refusals
                        .push(format!("surface rule \"{rule_name}\" {refusal}"));
                    continue;
                }
            };
            let doubts = unshown("surface", &rule_name, about.doubts.clone());
            self.rules.refuse_unshown(doubts);
            let at_probe = ProbeValues::read(
                about.from.sources().first().map_or("", String::as_str),
                about.captures.first().unwrap_or(&compiled_captures),
                &about.probe,
                filters,
            );
            let as_regex = |globs: &Globs| {
                agreed(&about.captures, |captures| names(globs, captures, filters))?
                    .map_err(|refusal| Thrown(format!("surface rule \"{rule_name}\" {refusal}")))
            };
            let kinds = spec.kinds.as_deref().unwrap_or(&[BindingKind::Named]);
            let kind = kind_proving(spec, kinds, &at_probe)?;
            let convention_source = match &spec.convention {
                None => None,
                Some(SurfaceConvention::Named(name)) => {
                    convention(name).map(|found| found.source.to_owned())
                }
                Some(SurfaceConvention::Regex { regex }) => Some(
                    agreed(&about.captures, |captures| {
                        regex_with_captures(regex, captures, filters)
                    })?
                    .map_err(|refusal| Thrown(format!("surface rule \"{rule_name}\" {refusal}")))?,
                ),
            };
            let site_name = match (kind, &spec.convention) {
                (BindingKind::Default, _) => "default".to_owned(),
                (BindingKind::Namespace, _) => namespace_proving(spec, &at_probe)?,
                (BindingKind::Named, Some(SurfaceConvention::Regex { .. })) => {
                    let filled = at_probe.regex(convention_source.as_deref().unwrap_or_default());
                    let sample = violating_sample_for(Naming::Regex(&filled), &rule_name);
                    self.unless_shown(sample, String::new)?
                }
                (BindingKind::Named, Some(convention)) => {
                    violating_sample_for(Naming::from(convention), &rule_name)?
                }
                (BindingKind::Named, None) => at_probe.name_for(names_of(spec), "zzProbeMember")?,
            };
            let one_site = SurfaceSite {
                name: site_name.clone(),
                kind,
                declares: spec
                    .declares
                    .as_ref()
                    .and_then(|list| list.first().copied()),
                reexport: spec.reexport,
            };
            let probe = if let Some(authored) = &spec.probe {
                SurfaceProbe {
                    from: about.probe.clone(),
                    sites: None,
                    items: None,
                    source: Some(authored.source.clone()),
                }
            } else if let Some(kinds) = &speaks_of {
                let named = items_named(&rule_name, kinds, names_of(spec), &at_probe);
                let named = self.unless_shown(named, || {
                    kinds.iter().map(|one| (*one, String::new())).collect()
                })?;
                let violating = spec.convention.is_some().then_some(site_name.as_str());
                let items = proving_items(&rule_name, spec, &named, violating, &at_probe);
                let items = self.unless_shown(items, Vec::new)?;
                speaks_of = Some(named.into_iter().map(|(kind, _)| kind).collect());
                SurfaceProbe {
                    from: about.probe.clone(),
                    sites: None,
                    items: Some(items),
                    source: None,
                }
            } else {
                let length = match &spec.count {
                    None => Some(1),
                    Some(count) => one_too_many(&rule_name, count)?,
                };
                let several = kind != BindingKind::Namespace && length > Some(1);
                let mut sites = Vec::new();
                for at in 0..length.unwrap_or(0) {
                    let numbered = if spec.count.is_none() || kind == BindingKind::Default {
                        None
                    } else {
                        at_probe.numbered(names_of(spec), &site_name, at)?
                    };
                    if several && numbered.is_none() && !self.is_shown {
                        let max = spec.count.as_ref().and_then(|one| one.max);
                        return Err(too_few_names(&rule_name, max.unwrap_or_default(), kind));
                    }
                    sites.push(SurfaceSite {
                        name: numbered.unwrap_or_else(|| site_name.clone()),
                        ..one_site.clone()
                    });
                }
                SurfaceProbe {
                    from: about.probe.clone(),
                    sites: Some(sites),
                    items: None,
                    source: None,
                }
            };
            let (stated, place) = named(spec.id.as_ref(), rule_name.clone());
            let rule = SurfaceRule {
                name: stated,
                place,
                node: Some(name.to_owned()),
                of_files: spec.files.is_some(),
                message: spec.message.clone(),
                probe,
                from: about.from.clone(),
                from_not: about.from_not.clone(),
                kinds: spec.kinds.clone(),
                declares: spec.declares.clone(),
                reexport: spec.reexport,
                items: spec.items.clone(),
                items_not: spec.items_not.clone(),
                about: speaks_of,
                visibility: spec.visibility.clone(),
                tests: spec.tests,
                match_: spec.match_.as_ref().map(&as_regex).transpose()?,
                match_not: spec.match_not.as_ref().map(&as_regex).transpose()?,
                forbid: spec.forbid,
                allow: spec.allow.as_ref().map(&as_regex).transpose()?,
                convention: convention_source,
                count: spec.count.clone(),
            };
            self.rules.surface.push(rule);
        }

        let measured = MeasuredNode {
            name,
            scope: &scope,
            files: &entries,
        };
        let lowered = lower_lines(node, &measured)?;
        self.rules.structure.lines.extend(lowered.lines);
        self.rules.refusals.extend(lowered.refusals);
        self.rules.refuse_unshown(lowered.unshown);

        let states = |list: Option<usize>| list.is_some_and(|one| one > 0);
        if states(node.requires.as_ref().map(Vec::len))
            || states(node.requires_not.as_ref().map(Vec::len))
        {
            let lowered = lower_requires(
                node,
                &RequiringNode {
                    name,
                    files: entries,
                },
            )?;
            self.rules.structure.parity.extend(lowered.parity);
            self.rules.refusals.extend(lowered.refusals);
            self.rules.refuse_unshown(lowered.unshown);
        }
        Ok(())
    }
}

/// Why an entry of `members` may not stand, whatever files it is about.
fn refused_as_written(spec: &MembersSpec) -> Option<String> {
    stated_of_no_declaration(spec)
        .or_else(|| stated_of_a_call(spec))
        .or_else(|| names_nothing(spec))
        .or_else(|| holder_refused(spec.subject, spec.in_.as_ref(), is_letter))
        .or_else(|| attribute_refused(spec))
        .or_else(|| listing_refused(spec, is_letter))
}

/// Whether a name may have a character. rustc takes a letter of any script in one.
fn is_letter(one: char) -> bool {
    one == '_' || one.is_ascii_alphanumeric() || !one.is_ascii()
}

/// What a keyword, an attribute, a predicate or a module has none of, and an entry about them states.
fn stated_of_no_declaration(spec: &MembersSpec) -> Option<String> {
    let what = match spec.subject {
        MemberSubject::Members | MemberSubject::Calls => return None,
        MemberSubject::Keywords => "keywords",
        MemberSubject::Attributes => "attributes",
        MemberSubject::Cfg => "cfg",
        MemberSubject::Modules => "modules",
        MemberSubject::Implementations | MemberSubject::MacroNames => {
            return spec.declares.is_some().then(|| {
                format!(
                    "states `declares`, which is about the declaration of a member, and its subject is `{}`, so it would report nothing. Leave `declares` out.",
                    spec.subject.as_str()
                )
            });
        }
        MemberSubject::Literals => "literals",
    };
    // A string in an attribute is held by that attribute.
    let has_holder = spec.subject == MemberSubject::Literals;
    let stated = [
        ("in", spec.in_.is_some() && !has_holder),
        ("declares", spec.declares.is_some()),
    ];
    let (field, _) = stated.iter().find(|(_, is_stated)| *is_stated)?;
    Some(format!(
        "states `{field}`, which is about the declaration that holds a name, and its subject is `{what}`: none is held by one, so it would report nothing. Leave `{field}` out."
    ))
}

/// What holds a name, stated of calls: none is held by anything, in any language.
fn stated_of_a_call(spec: &MembersSpec) -> Option<String> {
    if spec.subject != MemberSubject::Calls {
        return None;
    }
    let holders = spec.in_.as_ref().map_or_default(Globs::list);
    let stated = [
        // An empty list asks for nothing.
        ("in", !holders.is_empty()),
        ("declares", spec.declares.is_some()),
    ];
    let (field, _) = stated.iter().find(|(_, is_stated)| *is_stated)?;
    Some(format!(
        "states `{field}`, which is about the declaration of a member, and its subject is `calls`: nothing holds a call, so it would report nothing. Leave `{field}` out."
    ))
}

/// Whether the path of an attribute may have a character. Lenient: a language says what a name is.
fn may_be_in_a_path(one: char) -> bool {
    !['(', ')', '#', '=', '!'].contains(&one) && !one.is_whitespace()
}

/// A pattern of an entry about words, or about names of some `kinds`, that none goes by, with the form
/// to write. Without `kinds` a member may have any name: TypeScript has `"/users/{id}": User`.
fn names_nothing(spec: &MembersSpec) -> Option<String> {
    let refused = match spec.subject {
        MemberSubject::Attributes => |glob: &str, has_probe| refused_as_a_path(glob, has_probe),
        MemberSubject::Cfg => |glob: &str, _| Some(format!(", {}", no_predicate(glob, is_letter)?)),
        MemberSubject::Modules => {
            |glob: &str, _| Some(format!(", {}", no_module(glob, is_letter)?))
        }
        MemberSubject::Implementations => {
            |glob: &str, _| Some(format!(", {}", no_identifier(glob, "type", is_letter)?))
        }
        MemberSubject::MacroNames => |glob: &str, _| {
            Some(format!(
                ", {}",
                no_identifier(glob, "name in a macro", is_letter)?
            ))
        },
        MemberSubject::Members | MemberSubject::Calls if spec.kinds.is_none() => return None,
        MemberSubject::Members | MemberSubject::Calls | MemberSubject::Keywords => {
            |glob: &str, _| no_folder(glob, |_| true).map(|why| format!(", {why}"))
        }
        MemberSubject::Literals => return None,
    };
    let stated = [
        ("match", &spec.match_),
        ("matchNot", &spec.match_not),
        ("allow", &spec.allow),
    ];
    first_refused(stated, |glob| refused(glob, spec.probe.is_some()))
}

/// The same of an entry over items. An export may have any name: `export { a as "b/c" }`.
fn names_no_item(spec: &SurfaceSpec) -> Option<String> {
    let stated = [
        ("match", &spec.match_),
        ("matchNot", &spec.match_not),
        ("allow", &spec.allow),
    ];
    first_refused(stated, |glob| {
        no_folder(glob, |_| true).map(|why| format!(", {why}"))
    })
}

fn first_refused(
    stated: [(&str, &Option<Globs>); 3],
    refused: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    stated.into_iter().find_map(|(field, globs)| {
        let globs = globs.iter().flat_map(Globs::list);
        globs.into_iter().find_map(|glob| {
            let refusal = refused(&glob)?;
            Some(format!("states \"{glob}\" in `{field}`{refusal}"))
        })
    })
}

/// A pattern of `in` over what holds a string that no attribute goes by.
fn attribute_refused(spec: &MembersSpec) -> Option<String> {
    let listing = spec.listed_in.as_ref();
    let stated = [
        (spec.subject, spec.in_.as_ref(), ""),
        (
            listing.map_or(spec.subject, |one| one.subject),
            listing.and_then(|one| one.in_.as_ref()),
            " (in its `listedIn`)",
        ),
    ];
    let of_strings = stated
        .into_iter()
        .filter(|(subject, ..)| *subject == MemberSubject::Literals);
    of_strings
        .flat_map(|(_, globs, place)| {
            let globs = globs.into_iter().flat_map(Globs::list);
            globs.map(move |glob| (glob, place))
        })
        .find_map(|(glob, place)| {
            let refusal = refused_as_a_path(&glob, true)?;
            Some(format!("states \"{glob}\" in `in`{refusal}{place}"))
        })
}

fn refused_as_a_path(glob: &str, has_probe: bool) -> Option<String> {
    if let Some(why) = no_folder(glob, |one| refused_as_a_path(one, true).is_none()) {
        return Some(format!(", {why}"));
    }
    let of_text = |one: &Token| match one {
        Token::Literal(one) => !may_be_in_a_path(*one),
        Token::Class(_)
        | Token::Capture(..)
        | Token::DoubleStar
        | Token::Star
        | Token::Question => false,
    };
    let all = tokens(glob);
    if glob.starts_with("::") || all.iter().any(of_text) {
        let write = attribute_path_meant(glob).map_or_default(|one| format!(" Write `{one}`."));
        return Some(format!(
            ", which no attribute is: one goes by its path alone, without a `::` before it, an `r#`, its `#[…]` or its arguments.{write}"
        ));
    }
    let classes = || {
        all.iter().filter_map(|one| match one {
            Token::Class(class) => Some(class.as_str()),
            Token::Literal(_)
            | Token::Capture(..)
            | Token::DoubleStar
            | Token::Star
            | Token::Question => None,
        })
    };
    if let Some(class) = classes().find(|class| class.starts_with("[!")) {
        let write = glob.replacen("[!", "[^", 1);
        return Some(format!(
            ", where `{class}` takes a `!`, which no attribute has, and leaves nothing out. A class of all but what it lists begins with a `^`: write `{write}`."
        ));
    }
    // One that does not compile is refused as that.
    let is_open = classes().any(|class| !class_takes(class, &may_be_in_a_path).unwrap_or(true));
    (is_open && !has_probe).then(|| {
        ", and no path of an attribute was found that it takes, so nothing shows that the rule can report. Prove it with a `probe`.".to_owned()
    })
}

/// The path in what was written as an attribute is, where that leaves a pattern of one: `tool::type` of
/// `#[tool :: r#type(…)]`.
fn attribute_path_meant(glob: &str) -> Option<String> {
    let mut inside = glob.trim();
    if let Some(attribute) = inside.strip_prefix('#') {
        let attribute = attribute.trim_start_matches('!').trim_start();
        if let Some(held) = attribute.strip_prefix('[') {
            inside = held.strip_suffix(']').unwrap_or(held).trim();
        }
    }
    // `unsafe(no_mangle)` is about the attribute in it.
    if let Some(held) = inside.strip_prefix("unsafe(") {
        inside = held.strip_suffix(')').unwrap_or(held).trim();
    }
    let path = inside.split(['(', '=']).next().unwrap_or(inside);
    let path = path.trim().trim_start_matches("::");
    let segments: Vec<&str> = path
        .split("::")
        .map(|one| one.trim().trim_start_matches("r#"))
        .collect();
    let path = segments.join("::");
    let is_one =
        segments.iter().all(|one| !one.is_empty()) && refused_as_a_path(&path, false).is_none();
    is_one.then_some(path)
}

/// `2`, `2,` or `2,3`: what a regex has between braces.
fn is_a_count(inside: &str) -> bool {
    let (least, most) = inside.split_once(',').unwrap_or((inside, ""));
    let is_number = |one: &str| one.chars().all(|one| one.is_ascii_digit());
    !least.is_empty() && is_number(least) && is_number(most)
}

/// A user's regex, where `{name}` is what the capture holds, and may go through a filter. An escaped
/// brace, one in a class and a `{2,3}` are the regex's own, and so is every `$`.
fn regex_with_captures(
    regex: &str,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<String, Thrown> {
    let mut out = String::new();
    let mut at = 0;
    while let Some(rest) = regex.get(at..).filter(|rest| !rest.is_empty()) {
        let first = rest.chars().next().unwrap_or_default();
        let length = match first {
            '\\' => 1 + rest.chars().nth(1).map_or(0, char::len_utf8),
            '[' => class_length(rest),
            _ => first.len_utf8(),
        };
        let named = rest.strip_prefix('{').and_then(|rest| rest.split_once('}'));
        let written = named.filter(|(inside, _)| capture_named(inside).is_some());
        if let Some(written) = written.map(|(inside, _)| format!("{{{inside}}}")) {
            // Grouped, so that a quantifier after it is about all of it.
            let source = referring_source(&written, captures, filters)
                .map_err(|error| Thrown(format!("convention /{regex}/: {}", error.0)))?;
            out.push_str("(?:");
            out.push_str(&source);
            out.push(')');
            at += written.len();
            continue;
        }
        if matches!(first, '{' | '}') {
            let inside = named.map(|(inside, _)| inside);
            let Some(count) = inside.filter(|one| is_a_count(one)) else {
                // As JavaScript reads one, but where a capture was meant.
                let begins = rest
                    .get(1..)
                    .unwrap_or_default()
                    .trim_start()
                    .chars()
                    .next();
                let is_meant = begins.is_some_and(|one| one.is_alphabetic() || one == '_');
                if first == '}' || !is_meant {
                    out.push(first);
                    at += 1;
                    continue;
                }
                return Err(Thrown(format!(
                    "convention /{regex}/ {} For a brace as it is, write `\\{{`.",
                    brace_refused(regex, filters)
                )));
            };
            let length = count.len() + 2;
            out.push_str(rest.get(..length).unwrap_or_default());
            at += length;
            continue;
        }
        let next = rest.chars().nth(1);
        let reads_as_a_group = next.is_some_and(|one| one.is_ascii_digit() || one == '{');
        if first == '$' && reads_as_a_group {
            out.push_str("(?:$)");
        } else {
            out.push_str(rest.get(..length).unwrap_or_default());
        }
        at += length;
    }
    // As it was written, so that what is refused is what the user knows.
    if out != regex {
        let plain = fill(regex, &|name| capture_named(name).map(|_| "x".to_owned()));
        js_regex(&plain)?;
    }
    Ok(out)
}

/// A glob below a folder's, which is `""` at the root.
fn joined(folder: &str, glob: &str) -> String {
    if folder.is_empty() {
        glob.to_owned()
    } else {
        format!("{folder}/{glob}")
    }
}

/// How a closed folder reads the key of a file: one may declare a capture of its own.
fn options_for_a_key(key: &str, declared: &CaptureIndex, next_group: usize) -> GlobOptions {
    if captures_in(key)
        .iter()
        .all(|one| declared.contains_key(one))
    {
        GlobOptions::referring(next_group)
    } else {
        GlobOptions::declaring(next_group)
    }
}

/// Whether a node states a convention of its own, or none (`off`). A `like` holds beside the
/// folder's.
fn has_a_name_of_its_own(node: &ManifestNode) -> bool {
    match &node.name {
        Some(NamingSpec::Rule(NamingRule::Like { .. })) | None => false,
        Some(
            NamingSpec::Off(_)
            | NamingSpec::Rule(NamingRule::Convention(_) | NamingRule::Regex { .. }),
        ) => true,
    }
}

/// The files that the keys of a folder name themselves, or leave to no rule (`off`): the folder's
/// rule leaves them out. A convention judges only the names that vary, so `index.ts` in
/// `index.ts|*.view.ts` stays the folder's.
fn named_by_their_own_key(
    node: &ManifestNode,
    placed: &Placement,
    aliases: &IndexMap<String, String>,
) -> Result<Vec<String>, Thrown> {
    let mut out = Vec::new();
    for (key, child) in node.children.iter().flatten() {
        if !has_a_name_of_its_own(child) || is_folder_key(key) || child.children.is_some() {
            continue;
        }
        let part = match &child.name {
            Some(NamingSpec::Rule(rule)) => varying_part_of(key, is_whole(rule), aliases),
            Some(NamingSpec::Off(_)) | None => Some(key.clone()),
        };
        let keys = node.children.iter().flat_map(IndexMap::keys);
        if let Some(part) = part {
            out.push(anchored(&place_key(&part, keys, placed, aliases)?.source));
        }
    }
    Ok(out)
}

fn id_of(naming: &NamingRule) -> Option<&String> {
    match naming {
        NamingRule::Convention(_) => None,
        NamingRule::Regex { id, .. } | NamingRule::Like { id, .. } => id.as_ref(),
    }
}

/// The ids in one list of entries, which is at `at`.
fn stated_ids<'s>(
    entries: impl Iterator<Item = (&'s Option<String>, &'s String)>,
    at: &[Segment],
) -> Vec<StatedId> {
    entries
        .enumerate()
        .filter_map(|(index, (id, message))| {
            let mut path = at.to_vec();
            path.push(index.into());
            Some(StatedId {
                id: id.clone()?,
                message: Some(message.clone()),
                path,
            })
        })
        .collect()
}

/// Every `id` a node states itself.
fn ids_stated_at(node: &ManifestNode, node_path: &ManifestPath) -> Vec<StatedId> {
    let at = |keys: &[&str]| -> ManifestPath {
        let mut path = node_path.clone();
        path.extend(keys.iter().map(|one| Segment::from(*one)));
        path
    };
    let mut out = Vec::new();
    if let Some(NamingSpec::Rule(
        NamingRule::Regex { id, message, .. } | NamingRule::Like { id, message, .. },
    )) = &node.name
        && let Some(id) = id
    {
        out.push(StatedId {
            id: id.clone(),
            message: message.clone(),
            path: at(&["name"]),
        });
    }
    let denials = node
        .imports
        .iter()
        .flat_map(|one| one.deny.iter().flatten());
    out.extend(stated_ids(
        denials.map(|one| (&one.id, &one.message)),
        &at(&["imports", "deny"]),
    ));
    let members = node.members.iter().flatten();
    out.extend(stated_ids(
        members.map(|one| (&one.id, &one.message)),
        &at(&["members"]),
    ));
    let surface = node.surface.iter().flatten();
    out.extend(stated_ids(
        surface.map(|one| (&one.id, &one.message)),
        &at(&["surface"]),
    ));
    let lines = node.lines.iter().flatten();
    out.extend(stated_ids(
        lines.map(|one| (&one.id, &one.message)),
        &at(&["lines"]),
    ));
    let (none, unsaid) = (None, String::new());
    let requires = node.requires.iter().flatten();
    out.extend(stated_ids(
        requires.map(|one| match one {
            RequiresSpec::Sibling(_) => (&none, &unsaid),
            RequiresSpec::Entry(entry) => (&entry.id, &entry.message),
        }),
        &at(&["requires"]),
    ));
    out
}

fn fixed_name_sentence(name: &str) -> String {
    format!(
        "\"{name}\" states a `name`, and its key leaves nothing of a file's name to judge. State it on the folder, or on a key with a wildcard in the name; `name: off` here leaves the file out of the folder's."
    )
}

/// Lowers a decoded manifest to flat rules, `is_shown` where its entries are known to report. `Err` is a sentence the TypeScript engine throws.
pub fn lower_manifest(
    manifest: &Manifest,
    scopes: &[ResolveScope],
    languages: &[ProbeLanguage],
    substitutions: &[Substitution],
    is_shown: bool,
) -> Result<LoweredRules, Thrown> {
    let empty_aliases = IndexMap::new();
    let aliases = manifest.aliases.as_ref().unwrap_or(&empty_aliases);
    let mut lowering = Lowering {
        aliases,
        filters: Filters::of(manifest.filters.as_ref()),
        scopes,
        languages,
        substitutions,
        is_shown,
        folders: Vec::new(),
        rules: LoweredRules {
            adoption: Adoption::default(),
            graph: GraphConfig::default(),
            structure: StructureConfig::default(),
            ..LoweredRules::default()
        },
    };
    let empty_frame = Frame {
        path_source: String::new(),
        path_glob: String::new(),
        captures: CaptureIndex::new(),
        next_group: 1,
        allowances: Vec::new(),
        imports_message: DEFAULT_IMPORTS_MESSAGE.to_owned(),
        naming: None,
        strict: false,
        unentered: false,
        lead: Lead {
            path: String::new(),
            whole: true,
        },
    };

    if let Some(tables) = &manifest.filters {
        lowering.rules.refusals.extend(filter_refusals(tables));
    }

    let denials = manifest.deny.iter().flatten();
    lowering.rules.ids.extend(stated_ids(
        denials.map(|one| (&one.id, &one.message)),
        &["deny".into()],
    ));

    let denied = lower_denials(
        manifest.deny.as_deref().unwrap_or_default(),
        &DenyingPlace {
            name: "repo",
            node: None,
            scope: &PatternList::One(EVERY_FILE.to_owned()),
            probe: &lowering.probe_outside("anywhere", "packages/zzprobe"),
            captures: &CaptureIndex::new(),
            aliases,
            filters: lowering.filters,
            files: None,
        },
    )?;
    lowering.rules.imports.extend(denied.rules);
    lowering.rules.refusals.extend(denied.refusals);
    lowering.rules.refuse_unshown(denied.unshown);

    for (key, node) in &manifest.tree {
        let has_taxonomy = !node.is_open() && !node.is_strict(false);
        if (is_folder_key(key) || node.children.is_some()) && has_taxonomy {
            let expanded = expand_aliases(strip_slash(key), aliases);
            let path =
                glob_to_regex_source(&expanded, &CaptureIndex::new(), GlobOptions::declaring(1))?;
            let probe = lowering.taxonomy_probe(key, &expanded, manifest)?;
            lowering.rules.structure.roots.push(StructureRoot {
                name: format!("{}/taxonomy", strip_slash(key)),
                message: node.message.clone().unwrap_or_else(|| {
                    "This folder is not part of the taxonomy. Declare it in the manifest deliberately, or move the file into the folder that owns it.".to_owned()
                }),
                probe: PathProbe { path: probe },
                path: PatternList::One(format!("{}/", prefixed(&path.source))),
            });
        }
        let path = vec![Segment::from("tree"), Segment::from(key.as_str())];
        lowering.walk(
            key,
            node,
            &empty_frame,
            &root_name_of(key),
            &manifest.tree,
            &path,
        )?;
    }

    lowering.lower_exports(manifest.exports.iter().flatten())?;

    lowering.lower_graph(&manifest.graph.clone().unwrap_or_default())?;

    Ok(lowering.rules)
}

/// `last.replace(/\{[a-zA-Z][a-zA-Z0-9]*\}|\*+/g, stem)`.
fn replace_wildcards(last: &str, stem: &str) -> String {
    let chars: Vec<char> = last.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '*' {
            while chars.get(at) == Some(&'*') {
                at += 1;
            }
            out.push_str(stem);
            continue;
        }
        if one == '{' && chars.get(at + 1).is_some_and(char::is_ascii_alphabetic) {
            let mut end = at + 2;
            while chars.get(end).is_some_and(char::is_ascii_alphanumeric) {
                end += 1;
            }
            if chars.get(end) == Some(&'}') {
                out.push_str(stem);
                at = end + 1;
                continue;
            }
        }
        out.push(one);
        at += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{alternatives_of, path_selected, place_tree, probe_path_of, root_name_of};
    use crate::modules::manifest::domain::manifest::Manifest;

    #[test]
    fn places_every_node_as_its_rules_are_named() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "resolve": { "scopes": [] },
            "aliases": { "~": "packages" },
            "tree": { "~/": { "children": {
                "core/": { "children": { "a|b": {} } },
                "{name}/": {}
            } } }
        }))
        .unwrap();
        let placed = place_tree(&manifest).unwrap();
        let of = |index: usize| {
            let one = &placed[index];
            (
                one.name.as_str(),
                one.source.as_str(),
                one.parent,
                one.folder,
            )
        };
        assert_eq!(of(0), ("", "packages", None, true));
        assert_eq!(of(1), ("/core", "packages/core", Some(0), true));
        assert_eq!(of(2), ("/core/a", "packages/core/(?:a|b)", Some(1), false));
        assert_eq!(
            of(3),
            (
                "/{name}",
                "packages/(?!(?:core)(?:/|$))([^/]+)",
                Some(0),
                true
            )
        );
        assert_eq!(placed[2].path.len(), 6);
        assert_eq!(
            (placed[2].depth, placed[0].pattern.as_str()),
            (2, "packages")
        );
    }

    fn placed_source(tree: &serde_json::Value, index: usize) -> String {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "resolve": { "scopes": [] },
            "aliases": { "~": "packages" },
            "tree": tree
        }))
        .unwrap();
        place_tree(&manifest).unwrap()[index].source.clone()
    }

    #[test]
    fn a_literal_that_leads_a_key_does_not_hide_it() {
        let open = || serde_json::json!({});
        let source = |literal: &str, key: &str| {
            let mut tree = serde_json::Map::new();
            tree.insert(literal.to_owned(), open());
            tree.insert(key.to_owned(), open());
            placed_source(&serde_json::Value::Object(tree), 1)
        };
        assert_eq!(
            source("crates/", "crates/modules/{module}/"),
            "crates/modules/([^/]+)"
        );
        assert_eq!(source("packages/", "~/{name}/"), "packages/([^/]+)");
        // A key of wildcards alone stays the literal's.
        assert_eq!(
            source("domain/", "domain/**/"),
            "(?!(?:domain)(?:/|$))domain(?:/.*)?"
        );
        assert_eq!(source("src/", "src/*/"), "(?!(?:src)(?:/|$))src/[^/]*");
        // One value of the capture is still the literal's.
        assert_eq!(
            source("crates/app/", "crates/{name}/src/"),
            "(?!(?:crates/app)(?:/|$))crates/([^/]+)/src"
        );
        // A name that only begins like the key's is no part of it.
        assert_eq!(
            source("crate/", "crates/{name}/"),
            "(?!(?:crate)(?:/|$))crates/([^/]+)"
        );
    }

    #[test]
    fn fills_the_wildcards_of_a_file_name_for_a_probe() {
        let named = |glob: &str| path_selected(glob, 0, Some("BAD")).unwrap().unwrap();
        assert_eq!(named("src/{a}/use-*.ts"), "src/alpha/use-BAD.ts");
        assert_eq!(named("[A-Z]*.{x}.t?"), "ABAD.BAD.tz");
        assert_eq!(named("**/[^a]b.ts"), "deep/Ab.ts");
        assert_eq!(named("src/[B-Z]*/x[(]*.ts"), "src/Bzz/x(BAD.ts");
        assert_eq!(named("src/[{]id}/[*]/*"), "src/{id}/*/BAD");
        let nth = |glob: &str, nth: usize| path_selected(glob, nth, None).unwrap();
        assert_eq!(nth("[Uu][x]", 1), Some("ux".to_owned()));
        assert_eq!(nth("[Uu][x]", 2), None);
        assert_eq!(nth("*.ts", 1), None);
        assert_eq!(nth("[é]*", 0), None);
    }

    #[test]
    fn fills_a_probe_path() {
        assert_eq!(
            probe_path_of("src/{a}/{b}/**/x*", "f.ts"),
            "src/alpha/beta/deep/xzz/f.ts"
        );
        assert_eq!(probe_path_of("", "f.ts"), "f.ts");
    }

    #[test]
    fn splits_alternatives_and_names_roots() {
        assert_eq!(alternatives_of("http/ | cli/"), ["http", "cli"]);
        assert_eq!(root_name_of("~/core/"), "core");
        assert_eq!(root_name_of("packages/*/src/"), "packages-src");
    }
}
