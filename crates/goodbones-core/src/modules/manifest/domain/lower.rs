//! Lowering: the manifest is the authoring surface, the flat rules are the machine's. Lowering
//! rather than interpreting keeps one evaluator, one probe mechanism and one set of semantics;
//! the tree only decides what gets written. A port of `lowerManifest`
//! (`packages/core/src/manifest/compile.ts`), sentence for sentence: what it refuses as values is
//! in `refusals`, and what it throws is an `Err`.

use indexmap::IndexMap;

use crate::kernel::facts::BindingKind;
use crate::kernel::js_regex::{JsRegex, JsRegexError};
use crate::kernel::js_text::is_js_whitespace;
use crate::kernel::manifest_path::{ManifestPath, Segment};
use crate::kernel::value::Object;
use crate::modules::manifest::domain::expand::{Substitution, fragment_of};
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobCompilation, GlobError, GlobOptions, anchored, glob_to_regex_source, prefixed,
};
use crate::modules::manifest::domain::manifest::{
    ClaimedNode, ExportRestriction, Globs, GraphSpec, ImportsSpec, Manifest, ManifestNode,
    NamingSpec, SurfaceConvention,
};
use crate::modules::manifest::domain::rules::{
    Adoption, Allowance, AllowanceKind, ExportProbe, ExportRule, GraphConfig, GraphCycleRule,
    GraphOrphanRule, GraphProbe, GraphReachRule, ImportProbe, ImportProbeTarget, ImportRule,
    LoweredRules, MemberProbe, MemberRule, PathProbe, PatternList, StructureConfig,
    StructureFolder, StructureNaming, StructureParity, StructureRoot, SurfaceProbe, SurfaceRule,
    SurfaceSite,
};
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

/// Expands the first alias the glob is, or starts with.
pub fn expand_aliases(glob: &str, aliases: &IndexMap<String, String>) -> String {
    for (alias, target) in aliases {
        if glob == alias {
            return target.clone();
        }
        if let Some(rest) = glob.strip_prefix(alias.as_str())
            && rest.starts_with('/')
        {
            return format!("{target}{rest}");
        }
    }
    glob.to_owned()
}

const PROBE_WORDS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

/// A probe is the node's own path with its wildcards filled in.
pub fn probe_path_of(path_glob: &str, leaf: &str) -> String {
    let chars: Vec<char> = path_glob.chars().collect();
    let mut filled = String::new();
    let mut word = 0usize;
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '{' && chars.get(at + 1).is_some_and(char::is_ascii_alphabetic) {
            let mut end = at + 2;
            while chars.get(end).is_some_and(char::is_ascii_alphanumeric) {
                end += 1;
            }
            if chars.get(end) == Some(&'}') {
                filled.push_str(
                    PROBE_WORDS
                        .get(word % PROBE_WORDS.len())
                        .unwrap_or(&"alpha"),
                );
                word += 1;
                at = end + 1;
                continue;
            }
        }
        filled.push(one);
        at += 1;
    }
    let filled = filled.replace("**", "deep").replace('*', "zz");
    if leaf.is_empty() {
        return filled;
    }
    if filled.is_empty() {
        leaf.to_owned()
    } else {
        format!("{filled}/{leaf}")
    }
}

/// The probe name must satisfy the rule's own `match`: a character class stands for its first
/// character, and `*`s go.
fn probe_member_name(globs: Option<&Globs>) -> String {
    let Some(globs) = globs else {
        return "zzProbeMember".to_owned();
    };
    let first = globs.list().into_iter().next().unwrap_or_default();
    let chars: Vec<char> = first.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '[' {
            // `\[\^?([^\]])[^\]]*\]`
            let start = if chars.get(at + 1) == Some(&'^')
                && chars.get(at + 2).is_some_and(|c| *c != ']')
            {
                at + 2
            } else {
                at + 1
            };
            if let Some(&picked) = chars.get(start).filter(|c| **c != ']') {
                let mut end = start + 1;
                while chars.get(end).is_some_and(|c| *c != ']') {
                    end += 1;
                }
                if chars.get(end) == Some(&']') {
                    out.push(picked);
                    at = end + 1;
                    continue;
                }
            }
        }
        out.push(one);
        at += 1;
    }
    format!("{}ZzProbe", out.replace('*', ""))
}

fn probe_symbol_of_kind(kind: BindingKind, symbols: Option<&Vec<String>>) -> Option<String> {
    match kind {
        BindingKind::Namespace => Some("*".to_owned()),
        BindingKind::Default => Some("default".to_owned()),
        BindingKind::Named => symbols.and_then(|list| list.first().cloned()),
    }
}

/// A naming convention: the shape a name must have, a name that does not have it, and how the
/// message describes the shape.
struct Convention {
    source: &'static str,
    violating: &'static str,
    shape: &'static str,
}

fn convention(name: &str) -> Option<Convention> {
    match name {
        "kebab-case" => Some(Convention {
            source: "^[a-z0-9]+(?:-[a-z0-9]+)*$",
            violating: "zzProbeStray",
            shape: "lowercase words joined by hyphens",
        }),
        "camelCase" => Some(Convention {
            source: "^[a-z][a-zA-Z0-9]*$",
            violating: "zz-probe-stray",
            shape: "a lowercase first word, then capitalised ones, with no separators",
        }),
        "PascalCase" => Some(Convention {
            source: "^[A-Z][a-zA-Z0-9]*$",
            violating: "zz-probe-stray",
            shape: "capitalised words with no separators",
        }),
        "snake_case" => Some(Convention {
            source: "^[a-z0-9]+(?:_[a-z0-9]+)*$",
            violating: "zzProbeStray",
            shape: "lowercase words joined by underscores",
        }),
        _ => None,
    }
}

/// The pattern a named convention stands for (`CONVENTIONS[name].source`).
pub fn convention_source(name: &str) -> Option<&'static str> {
    convention(name).map(|one| one.source)
}

/// The three naming forms, as the `name` of a node and the `convention` of a surface rule share
/// them.
#[derive(Clone, Copy)]
enum Naming<'a> {
    Named(&'a str),
    Regex(&'a str),
    Like,
}

impl<'a> From<&'a NamingSpec> for Naming<'a> {
    fn from(spec: &'a NamingSpec) -> Self {
        match spec {
            NamingSpec::Convention(name) => Naming::Named(name),
            NamingSpec::Regex { regex, .. } => Naming::Regex(regex),
            NamingSpec::Like { .. } => Naming::Like,
        }
    }
}

impl<'a> From<&'a SurfaceConvention> for Naming<'a> {
    fn from(spec: &'a SurfaceConvention) -> Self {
        match spec {
            SurfaceConvention::Named(name) => Naming::Named(name),
            SurfaceConvention::Regex { regex } => Naming::Regex(regex),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Judging {
    File,
    Folder,
}

fn naming_message_of(spec: &NamingSpec, subject: Judging) -> String {
    let what = match subject {
        Judging::Folder => "This folder's name",
        Judging::File => "The concept name in front of the stereotype",
    };
    match spec {
        NamingSpec::Convention(name) => format!(
            "{what} is {name} here — {}.",
            convention(name).map_or("", |one| one.shape)
        ),
        NamingSpec::Regex {
            message: Some(message),
            ..
        }
        | NamingSpec::Like {
            message: Some(message),
            ..
        } => message.clone(),
        NamingSpec::Like { .. } => {
            "A file here is named after its folder, so its concept name is the folder's own."
                .to_owned()
        }
        NamingSpec::Regex { regex, .. } => format!("{what} matches /{regex}/ here."),
    }
}

const VIOLATING_CANDIDATES: [&str; 4] = [
    "zzProbeStray",
    "zz-probe-stray",
    "ZZ_PROBE_STRAY",
    "zz probe.stray",
];

fn violating_sample_for(spec: Naming<'_>, rule_name: &str) -> Result<String, Thrown> {
    match spec {
        Naming::Named(name) => convention(name)
            .map(|one| one.violating.to_owned())
            .ok_or_else(|| Thrown(format!("unknown naming convention \"{name}\""))),
        Naming::Like => Ok("zzprobestray".to_owned()),
        Naming::Regex(regex) => {
            let matcher = js_regex(regex)?;
            VIOLATING_CANDIDATES
                .iter()
                .find(|candidate| !matcher.test(candidate))
                .map(|found| (*found).to_owned())
                .ok_or_else(|| {
                    Thrown(format!(
                        "naming rule \"{rule_name}\" states /{regex}/, which admits every name this compiler can think of. A convention nothing can violate is a rule that never reports."
                    ))
                })
        }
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

/// A node's path under its parent's: its key's alternatives joined to the parent's path, a
/// capturing or wildcard key excluding what a literal sibling covers.
fn place_key<'k>(
    key: &str,
    siblings: impl Iterator<Item = &'k String>,
    parent: &Placement,
    aliases: &IndexMap<String, String>,
) -> Result<Placement, Thrown> {
    let literal_siblings: Vec<String> = siblings
        .filter(|sibling| sibling.as_str() != key)
        .flat_map(|sibling| alternatives_of(sibling))
        .filter(|sibling| !sibling.contains(['*', '{']))
        .collect();
    let alternatives: Vec<String> = alternatives_of(key)
        .iter()
        .map(|one| expand_aliases(one, aliases))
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
                    GlobOptions::referring(parent.next_group),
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
    pub node: &'m ManifestNode,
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
    naming: Option<NamingSpec>,
}

struct Denial {
    match_: String,
    match_not: Vec<String>,
    except: Vec<String>,
    message: String,
    probe: String,
}

struct Merged {
    allowances: Vec<Allowance>,
    deny: Vec<Denial>,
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

struct Lowering<'m> {
    aliases: &'m IndexMap<String, String>,
    scopes: &'m [ResolveScope],
    languages: &'m [ProbeLanguage],
    substitutions: &'m [Substitution],
    rules: LoweredRules,
}

impl Lowering<'_> {
    fn as_pattern(&self, glob: &str) -> Result<String, Thrown> {
        Ok(prefixed(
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
            &replace_wildcards(&last, stem),
        )
    }

    /// The manifest's `exports` restrictions, each probed from outside the module it guards.
    fn lower_exports<'r>(
        &mut self,
        exports: impl Iterator<Item = &'r ExportRestriction>,
    ) -> Result<(), Thrown> {
        for rule in exports {
            let kind = rule
                .kinds
                .as_ref()
                .and_then(|list| list.first().copied())
                .unwrap_or(BindingKind::Named);
            let symbol = rule
                .probe
                .as_ref()
                .map(|probe| probe.symbol.clone())
                .or_else(|| probe_symbol_of_kind(kind, rule.symbols.as_ref()))
                .unwrap_or_else(|| "zzProbeSymbol".to_owned());
            let from = self.probe_outside("anywhere", "packages/zzprobe");
            let to = probe_path_of(
                &expand_aliases(
                    &rule.module.list().into_iter().next().unwrap_or_default(),
                    self.aliases,
                ),
                "",
            );
            let from_not = match &rule.except {
                None => None,
                Some(except) => Some(many(self.as_patterns(except)?)),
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
                from_not,
                to: many(self.as_patterns(&rule.module)?),
                to_not: None,
                symbols: rule.symbols.clone(),
                kinds: rule.kinds.clone(),
                fix: rule.fix,
            });
        }
        Ok(())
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
                entry: many(self.as_patterns(&rule.entry)?),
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
        next_group: usize,
        node: &str,
        provenance: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Merged, Thrown> {
        let Some(spec) = spec else {
            return Ok(Merged {
                allowances: frame.allowances.clone(),
                deny: Vec::new(),
                imports_message: frame.imports_message.clone(),
            });
        };
        let compile_allow = |glob: &str| -> Result<String, Thrown> {
            Ok(prefixed(
                &Self::compile(
                    &expand_aliases(glob, self.aliases),
                    captures,
                    GlobOptions::referring(next_group),
                )?
                .source,
            ))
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
        let mut deny = Vec::new();
        for entry in spec.deny.iter().flatten() {
            for glob in entry.match_.list() {
                deny.push(Denial {
                    match_: compile_allow(&glob)?,
                    match_not: globs_of(entry.match_not.as_ref())
                        .iter()
                        .map(|one| compile_allow(one))
                        .collect::<Result<_, _>>()?,
                    except: globs_of(entry.except.as_ref())
                        .iter()
                        .map(|one| compile_allow(one))
                        .collect::<Result<_, _>>()?,
                    message: entry.message.clone(),
                    probe: probe_path_of(&expand_aliases(&glob, self.aliases), ""),
                });
            }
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
            deny,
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

        if node.partial == Some(true) {
            self.rules.adoption.partial.push(name.to_owned());
        }
        let Placement {
            glob: joined_glob,
            source: path_source,
            captures: compiled_captures,
            next_group,
        } = place_key(
            key,
            sibling_nodes.keys(),
            &Placement {
                glob: parent.path_glob.clone(),
                source: parent.path_source.clone(),
                captures: parent.captures.clone(),
                next_group: parent.next_group,
            },
            self.aliases,
        )?;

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
            next_group,
            name,
            &provenance,
        )?;
        let frame = Frame {
            path_source: path_source.clone(),
            path_glob: joined_glob.clone(),
            captures: compiled_captures.clone(),
            next_group,
            allowances: merged.allowances.clone(),
            imports_message: merged.imports_message.clone(),
            naming: node.name.clone().or_else(|| parent.naming.clone()),
        };
        let own_denials = merged.deny;

        let is_folder = is_folder_key(key) || node.children.is_some();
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
            let is_like = matches!(naming, NamingSpec::Like { .. });

            let emit = |rules: &mut LoweredRules,
                        rule_name: String,
                        patterns: Vec<String>,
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
                let convention_source = match same_as {
                    Some(_) => None,
                    None => Some(match &naming {
                        NamingSpec::Convention(one) => {
                            convention(one).map_or_default(|found| found.source.to_owned())
                        }
                        NamingSpec::Regex { regex, .. } => regex.clone(),
                        NamingSpec::Like { .. } => String::new(),
                    }),
                };
                rules.structure.naming.push(StructureNaming {
                    name: rule_name,
                    message: naming_message_of(&naming, judging),
                    probe: PathProbe { path },
                    file: many(patterns),
                    file_not: None,
                    subject,
                    convention: convention_source,
                    same_as,
                });
                Ok(())
            };

            if is_folder && !is_like {
                if let Some(subject) = last_declared.and_then(|one| compiled_captures.get(one)) {
                    let probe = self.probe_in(&joined_glob, "zzprobe");
                    emit(
                        &mut self.rules,
                        format!("{name}/naming-folder"),
                        vec![prefixed(&format!("{path_source}/"))],
                        *subject,
                        probe,
                        None,
                        Judging::Folder,
                    )?;
                }
                let probe = self.probe_in(&joined_glob, "zzprobe");
                emit(
                    &mut self.rules,
                    format!("{name}/naming"),
                    vec![anchored(&format!("{path_source}/([^/.]+)[^/]*"))],
                    next_group,
                    probe,
                    None,
                    Judging::File,
                )?;
            }

            if !is_folder && is_like {
                let naming_compiled = alternatives
                    .iter()
                    .map(|one| {
                        Self::compile(
                            one,
                            &parent.captures,
                            GlobOptions {
                                declaring: true,
                                next_group: parent.next_group,
                                capturing: true,
                            },
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let subject = naming_compiled
                    .first()
                    .and_then(|one| one.wildcards.last().copied());
                let NamingSpec::Like { like, .. } = &naming else {
                    return Ok(());
                };
                let same_as = parent.captures.get(&like.replace(['{', '}'], "")).copied();
                if same_as.is_none() {
                    return Err(Thrown(format!(
                        "naming at \"{key}\" is like {like}, which no ancestor path declares."
                    )));
                }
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
                        subject,
                        probe_path_of(&joined_glob, ""),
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
                                    GlobOptions::referring(next_group),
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
                } else {
                    Self::stray_basename_for(&admitted, &extension, &rule_name)?
                };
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
                message: frame.imports_message.clone(),
                probe: ImportProbe {
                    from: scope_probe.clone(),
                    to: ImportProbeTarget::Local(self.probe_outside("nowhere", &own_folder)),
                },
                from: PatternList::One(scope.clone()),
                from_not: non_empty(step_aside),
                to: None,
                to_not: Some(many(allow)),
                externals: (!externals.is_empty()).then_some(externals),
                allowances: Some(frame.allowances.clone()),
                dependency_kind: None,
            });
        }

        for (index, denial) in own_denials.into_iter().enumerate() {
            self.rules.imports.push(ImportRule {
                name: format!("{name}/deny-{index}"),
                message: denial.message,
                probe: ImportProbe {
                    from: scope_probe.clone(),
                    to: ImportProbeTarget::Local(denial.probe),
                },
                from: PatternList::One(if is_folder {
                    prefixed(&format!("{path_source}/"))
                } else {
                    self_pattern.clone()
                }),
                from_not: non_empty(denial.except),
                to: Some(PatternList::One(denial.match_)),
                to_not: non_empty(denial.match_not),
                externals: None,
                allowances: None,
                dependency_kind: None,
            });
        }

        if let Some(imported_by) = &node.imported_by {
            for allowed in imported_by.allow.list() {
                let referenced = captures_written_in(&allowed);
                if let Some(first_reference) = referenced.first() {
                    return Err(Thrown(format!(
                        "\"{name}\" allows {} in importedBy, but a capture from this node's own path cannot be used there: importedBy patterns are matched against the importing file, and {first_reference} was declared by this file's path. Use a wildcard (the barrel rules are what stop another module reaching in), or move the restriction to that importer's own node as an `imports` allowlist.",
                        referenced.join(", ")
                    )));
                }
            }
            let as_target = |glob: &str| -> Result<String, Thrown> {
                Ok(prefixed(
                    &Self::compile(
                        &expand_aliases(glob, self.aliases),
                        &compiled_captures,
                        GlobOptions::referring(next_group),
                    )?
                    .source,
                ))
            };
            let mut exempt = Vec::new();
            for glob in globs_of(imported_by.match_not.as_ref()) {
                let source = Self::compile(
                    &glob,
                    &compiled_captures,
                    GlobOptions::referring(next_group),
                )?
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
                message: imported_by.message.clone(),
                probe: ImportProbe {
                    from: self.probe_outside("outsider", &own_folder),
                    to: ImportProbeTarget::Local(scope_probe.clone()),
                },
                from: PatternList::One(EVERY_FILE.to_owned()),
                from_not: Some(many(from_not)),
                to: Some(PatternList::One(if is_folder {
                    prefixed(&format!("{path_source}/"))
                } else {
                    self_pattern.clone()
                })),
                to_not: non_empty(exempt),
                externals: None,
                allowances: None,
                dependency_kind: None,
            });
        }

        let as_regex = |globs: &Globs| -> Result<PatternList, Thrown> {
            globs
                .list()
                .iter()
                .map(|one| {
                    glob_to_regex_source(
                        one,
                        &compiled_captures,
                        GlobOptions::referring(next_group),
                    )
                    .map(|compiled| anchored(&compiled.source))
                })
                .collect::<Result<Vec<_>, GlobError>>()
                .map(PatternList::Many)
                .map_err(Thrown::from)
        };

        for (index, spec) in node.members.iter().flatten().enumerate() {
            let probe = match &spec.probe {
                None => MemberProbe {
                    from: scope_probe.clone(),
                    name: probe_member_name(spec.match_.as_ref()),
                    in_: spec
                        .in_
                        .as_ref()
                        .map(|_| "ZzProbeRepositoryShape".to_owned()),
                    declares: spec
                        .declares
                        .as_ref()
                        .and_then(|list| list.first().copied()),
                    source: None,
                },
                Some(authored) => MemberProbe {
                    from: scope_probe.clone(),
                    name: authored.name.clone(),
                    in_: None,
                    declares: None,
                    source: Some(authored.source.clone()),
                },
            };
            let rule = MemberRule {
                name: format!("{name}/members-{index}"),
                message: spec.message.clone(),
                probe,
                from: PatternList::One(scope.clone()),
                from_not: None,
                subject: spec.subject,
                in_: spec.in_.as_ref().map(&as_regex).transpose()?,
                declares: spec.declares.clone(),
                match_: spec.match_.as_ref().map(&as_regex).transpose()?,
                match_not: spec.match_not.as_ref().map(&as_regex).transpose()?,
                allow: spec.allow.as_ref().map(&as_regex).transpose()?,
            };
            self.rules.members.push(rule);
        }

        for (index, spec) in node.surface.iter().flatten().enumerate() {
            let rule_name = format!("{name}/surface-{index}");
            let as_path = |glob: &str| -> Result<String, Thrown> {
                Ok(prefixed(
                    &Self::compile(
                        &expand_aliases(glob, self.aliases),
                        &compiled_captures,
                        GlobOptions::referring(next_group),
                    )?
                    .source,
                ))
            };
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
            let kind = spec
                .kinds
                .as_ref()
                .and_then(|list| list.first().copied())
                .unwrap_or(BindingKind::Named);
            let convention_source = spec.convention.as_ref().map(|one| match one {
                SurfaceConvention::Named(name) => {
                    convention(name).map(|found| found.source.to_owned())
                }
                SurfaceConvention::Regex { regex } => Some(regex.clone()),
            });
            let site_name = match (kind, &spec.convention) {
                (BindingKind::Default, _) => "default".to_owned(),
                (BindingKind::Namespace, _) => "*".to_owned(),
                (BindingKind::Named, Some(convention)) => {
                    violating_sample_for(Naming::from(convention), &rule_name)?
                }
                (BindingKind::Named, None) => probe_member_name(spec.match_.as_ref()),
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
                    from: scope_probe.clone(),
                    sites: None,
                    source: Some(authored.source.clone()),
                }
            } else {
                let sites = match &spec.count {
                    None => vec![one_site],
                    Some(count) if count.min.unwrap_or(0.0) > 0.0 => Vec::new(),
                    Some(count) => {
                        let Some(max) = count.max else {
                            return Err(Thrown(format!(
                                "surface rule \"{rule_name}\" states a count with no minimum and no maximum, which nothing can violate."
                            )));
                        };
                        // `Array.from({ length: max + 1 })`: ToLength truncates.
                        let length = (max + 1.0).max(0.0).floor();
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "`ToLength` truncates, and the length is clamped to [0, 1e6] here"
                        )]
                        let length = length.min(1_000_000.0) as usize;
                        (0..length)
                            .map(|at| SurfaceSite {
                                name: format!("{site_name}{at}"),
                                ..one_site.clone()
                            })
                            .collect()
                    }
                };
                SurfaceProbe {
                    from: scope_probe.clone(),
                    sites: Some(sites),
                    source: None,
                }
            };
            let from_not = match &spec.except {
                None => None,
                Some(except) => Some(many(
                    except
                        .list()
                        .iter()
                        .map(|one| as_path(one))
                        .collect::<Result<_, _>>()?,
                )),
            };
            let rule = SurfaceRule {
                name: rule_name,
                message: spec.message.clone(),
                probe,
                from: PatternList::One(scope.clone()),
                from_not,
                kinds: spec.kinds.clone(),
                declares: spec.declares.clone(),
                reexport: spec.reexport,
                match_: spec.match_.as_ref().map(&as_regex).transpose()?,
                match_not: spec.match_not.as_ref().map(&as_regex).transpose()?,
                forbid: spec.forbid,
                allow: spec.allow.as_ref().map(&as_regex).transpose()?,
                convention: convention_source.flatten(),
                count: spec.count.clone(),
            };
            self.rules.surface.push(rule);
        }

        if let Some(requires) = node.requires.as_ref().filter(|list| !list.is_empty()) {
            let mut exempt = Vec::new();
            for basename in node.requires_not.iter().flatten() {
                let source = Self::compile(
                    basename,
                    &compiled_captures,
                    GlobOptions::referring(next_group),
                )?
                .source;
                exempt.push(format!("/{source}$"));
            }
            self.rules.structure.parity.push(StructureParity {
                name: format!("{name}/requires"),
                message: node
                    .message
                    .clone()
                    .unwrap_or_else(|| "This file needs its sibling.".to_owned()),
                probe: PathProbe {
                    path: probe_path_of(&joined_glob, ""),
                },
                file: PatternList::One(self_pattern),
                file_not: non_empty(exempt),
                requires: requires.clone(),
            });
        }
        Ok(())
    }
}

/// The `{capture}`s written in a glob, in order.
fn captures_written_in(glob: &str) -> Vec<String> {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '{' && chars.get(at + 1).is_some_and(char::is_ascii_alphabetic) {
            let mut end = at + 2;
            while chars.get(end).is_some_and(char::is_ascii_alphanumeric) {
                end += 1;
            }
            if chars.get(end) == Some(&'}') {
                out.push(
                    chars
                        .get(at..=end)
                        .map_or_default(|slice| slice.iter().collect()),
                );
                at = end + 1;
                continue;
            }
        }
        at += 1;
    }
    out
}

/// Lowers a decoded manifest to flat rules. `Err` is a sentence the TypeScript engine throws.
pub fn lower_manifest(
    manifest: &Manifest,
    scopes: &[ResolveScope],
    languages: &[ProbeLanguage],
    substitutions: &[Substitution],
) -> Result<LoweredRules, Thrown> {
    let empty_aliases = IndexMap::new();
    let aliases = manifest.aliases.as_ref().unwrap_or(&empty_aliases);
    let mut lowering = Lowering {
        aliases,
        scopes,
        languages,
        substitutions,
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
    };

    let repo_deny = ImportsSpec {
        unrestricted: Some(true),
        deny: Some(manifest.deny.clone().unwrap_or_default()),
        ..ImportsSpec::default()
    };
    let merged = lowering.merge_imports(
        &empty_frame,
        Some(&repo_deny),
        &CaptureIndex::new(),
        1,
        "repo",
        &|_| None,
    )?;
    for (index, denial) in merged.deny.into_iter().enumerate() {
        let from = lowering.probe_outside("anywhere", "packages/zzprobe");
        lowering.rules.imports.push(ImportRule {
            name: format!("repo/deny-{index}"),
            message: denial.message,
            probe: ImportProbe {
                from,
                to: ImportProbeTarget::Local(denial.probe),
            },
            from: PatternList::One(EVERY_FILE.to_owned()),
            from_not: non_empty(denial.except),
            to: Some(PatternList::One(denial.match_)),
            to_not: non_empty(denial.match_not),
            externals: None,
            allowances: None,
            dependency_kind: None,
        });
    }

    for (key, node) in &manifest.tree {
        if (is_folder_key(key) || node.children.is_some()) && !node.is_open() {
            let expanded = expand_aliases(strip_slash(key), aliases);
            let path =
                glob_to_regex_source(&expanded, &CaptureIndex::new(), GlobOptions::declaring(1))?;
            let probe = lowering.probe_in(&format!("{expanded}/zzprobe"), "stray");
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
    use super::{alternatives_of, place_tree, probe_member_name, probe_path_of, root_name_of};
    use crate::modules::manifest::domain::manifest::{Globs, Manifest};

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

    #[test]
    fn fills_a_probe_path() {
        assert_eq!(
            probe_path_of("src/{a}/{b}/**/x*", "f.ts"),
            "src/alpha/beta/deep/xzz/f.ts"
        );
        assert_eq!(probe_path_of("", "f.ts"), "f.ts");
    }

    #[test]
    fn names_a_member_probe_after_the_match() {
        assert_eq!(probe_member_name(None), "zzProbeMember");
        assert_eq!(
            probe_member_name(Some(&Globs::One("use[A-Z]*".to_owned()))),
            "useAZzProbe"
        );
        assert_eq!(
            probe_member_name(Some(&Globs::One("x[^a-z]*".to_owned()))),
            "xaZzProbe"
        );
    }

    #[test]
    fn splits_alternatives_and_names_roots() {
        assert_eq!(alternatives_of("http/ | cli/"), ["http", "cli"]);
        assert_eq!(root_name_of("~/core/"), "core");
        assert_eq!(root_name_of("packages/*/src/"), "packages-src");
    }
}
