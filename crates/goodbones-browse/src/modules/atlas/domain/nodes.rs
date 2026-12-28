//! The manifest's nodes, and which of them govern a path.

use std::collections::HashSet;

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::modules::manifest::domain::glob::{anchored, prefixed};
use goodbones_core::modules::manifest::domain::lower::{
    TreeNode, expand_aliases, is_captured_below, place_tree,
};
use goodbones_core::modules::manifest::domain::manifest::{
    Globs, ImportsSpec, Manifest, ManifestNode, RequiresSpec,
};
use goodbones_core::modules::manifest::domain::rules::{Allowance, AllowanceKind};
use goodbones_core::modules::policy::domain::imports::CompiledImportRule;
use goodbones_core::modules::policy::domain::slack::SlackReport;
use goodbones_core::modules::policy::load::LoadedPolicy;
use indexmap::IndexMap;

use super::document::{
    AtlasAllowance, AtlasDenial, AtlasImportedBy, AtlasImports, AtlasLines, AtlasMembers,
    AtlasNode, AtlasRequiresEntry, AtlasSurface, Layout,
};
use crate::kernel::position::WrittenManifest;

/// A tree this engine lowered and now cannot place, which is a defect.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Error: {0}")]
pub struct Unplaced(pub String);

/// A node, and the files its rules select: its path is the regex lowering compiles.
#[derive(Debug)]
pub struct PlacedNode {
    pub node: AtlasNode,
    parent: Option<usize>,
    this: JsRegex,
    under: JsRegex,
    wildcards: usize,
    /// The key as a pattern (`crates/modules/{module}`).
    pattern: String,
}

impl PlacedNode {
    fn governs(&self, file: &str) -> bool {
        if self.node.folder {
            self.under.test(file)
        } else {
            self.this.test(file)
        }
    }

    /// Whether it is drawn over a sibling that governs the same file: by the fewer wildcards, but
    /// for a captured key that begins with a literal one, since both hold and it says more.
    fn is_drawn_over(&self, held: &Self) -> bool {
        is_captured_below(&self.pattern, &held.pattern)
            || (self.wildcards < held.wildcards && !is_captured_below(&held.pattern, &self.pattern))
    }

    /// Whether the node's own path is exactly this folder.
    pub fn is_exactly(&self, folder: &str) -> bool {
        self.node.folder && self.this.test(folder)
    }
}

/// The allowances no edge uses, each by where it was written.
type Unused<'s> = HashSet<(&'s str, AllowanceKindKey, &'s str)>;
type AllowanceKindKey = bool;

fn is_external(kind: AllowanceKind) -> AllowanceKindKey {
    kind == AllowanceKind::External
}

fn list(globs: &Globs) -> Vec<String> {
    globs.list()
}

fn allowance_of(
    one: &Allowance,
    aliases: &IndexMap<String, String>,
    unused: &Unused<'_>,
) -> AtlasAllowance {
    let written_at = one.fragment.as_deref().unwrap_or(&one.node);
    AtlasAllowance {
        kind: one.kind,
        entry: one.entry.clone(),
        expanded: match one.kind {
            AllowanceKind::Allow => expand_aliases(&one.entry, aliases),
            AllowanceKind::External => one.entry.clone(),
        },
        fragment: one.fragment.clone(),
        used: !unused.contains(&(written_at, is_external(one.kind), one.entry.as_str())),
    }
}

fn imports_of(
    spec: &ImportsSpec,
    id: &str,
    allowlists: &[CompiledImportRule],
    aliases: &IndexMap<String, String>,
    unused: &Unused<'_>,
) -> AtlasImports {
    let named = format!("{id}/imports");
    let allowlist = allowlists.iter().find(|rule| rule.name == named);
    AtlasImports {
        message: spec.message.clone(),
        reset: spec.reset == Some(true),
        unrestricted: spec.unrestricted == Some(true),
        allowances: allowlist
            .into_iter()
            .flat_map(|rule| &rule.allowances)
            .filter(|one| one.node == id)
            .map(|one| allowance_of(one, aliases, unused))
            .collect(),
        deny: spec
            .deny
            .iter()
            .flatten()
            .map(|one| AtlasDenial {
                match_: one.match_.as_ref().map_or_default(list),
                external: one.external.clone().unwrap_or_default(),
                builtin: one.builtin.clone().unwrap_or_default(),
                symbols: one.symbols.clone().unwrap_or_default(),
                symbols_not: one.symbols_not.clone().unwrap_or_default(),
                files: one.files.as_ref().map_or_default(list),
                message: one.message.clone(),
            })
            .collect(),
    }
}

fn siblings_of(node: &ManifestNode) -> Vec<String> {
    let requires = node.requires.iter().flatten();
    requires
        .filter_map(|one| match one {
            RequiresSpec::Sibling(sibling) => Some(sibling.clone()),
            RequiresSpec::Entry(_) => None,
        })
        .collect()
}

fn entries_of(node: &ManifestNode) -> Vec<AtlasRequiresEntry> {
    let requires = node.requires.iter().flatten();
    requires
        .filter_map(|one| match one {
            RequiresSpec::Sibling(_) => None,
            RequiresSpec::Entry(entry) => Some(AtlasRequiresEntry {
                message: entry.message.clone(),
                files: entry.files.as_ref().map_or_default(list),
                except: entry.except.as_ref().map_or_default(list),
                paths: entry.paths.clone(),
                content: entry.content.as_ref().map(|one| {
                    let flags = one.flags.as_deref().unwrap_or_default();
                    format!("/{}/{flags}", one.regex)
                }),
            }),
        })
        .collect()
}

fn lines_of(node: &ManifestNode) -> Vec<AtlasLines> {
    let stated = node.lines.iter().flatten();
    stated
        .map(|entry| AtlasLines {
            message: entry.message.clone(),
            files: entry.files.as_ref().map_or_default(list),
            except: entry.except.as_ref().map_or_default(list),
            max: entry.ceiling(),
        })
        .collect()
}

/// Every rule lowered from the tree: its place there, and its name.
fn rule_names<'p>(policy: &'p LoadedPolicy<'_>) -> Vec<(&'p str, &'p str)> {
    fn same(name: &str) -> (&str, &str) {
        (name, name)
    }
    let structure = &policy.structure;
    let imports = policy.import_rules.iter();
    let members = policy.member_rules.iter();
    let surface = policy.surface_rules.iter();
    let naming = structure.naming.iter();
    let parity = structure.parity.iter();
    let lines = structure.lines.iter();
    imports
        .map(|rule| (rule.place.as_str(), rule.name.as_str()))
        .chain(members.map(|rule| (rule.place.as_str(), rule.name.as_str())))
        .chain(surface.map(|rule| (rule.place.as_str(), rule.name.as_str())))
        .chain(structure.roots.iter().map(|rule| same(&rule.name)))
        .chain(structure.folders.iter().map(|rule| same(&rule.name)))
        .chain(parity.map(|rule| (rule.place.as_str(), rule.name.as_str())))
        .chain(naming.map(|rule| (rule.place.as_str(), rule.name.as_str())))
        .chain(lines.map(|rule| (rule.place.as_str(), rule.name.as_str())))
        .collect()
}

/// The names of the rules placed at a node, one that entries share once.
fn rules_of(id: &str, names: &[(&str, &str)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (place, name) in names {
        let here = place
            .strip_prefix(id)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| !rest.contains('/'));
        if here && !out.iter().any(|one| one == name) {
            out.push((*name).to_owned());
        }
    }
    out
}

/// Everything the drawing of one node reads beside it.
struct Drawing<'d> {
    manifest: WrittenManifest<'d>,
    aliases: &'d IndexMap<String, String>,
    allowlists: &'d [CompiledImportRule],
    names: Vec<(&'d str, &'d str)>,
    unused: Unused<'d>,
}

impl Drawing<'_> {
    fn node(
        &self,
        one: &TreeNode<'_>,
        path: String,
        parent: Option<String>,
        beneath_strict: bool,
    ) -> AtlasNode {
        let node = one.node;
        AtlasNode {
            id: one.name.clone(),
            key: one.key.to_owned(),
            path,
            parent,
            depth: one.depth,
            folder: one.folder,
            message: node.message.clone(),
            layout: if node.is_open() {
                Layout::Open
            } else if one.folder && node.is_strict(beneath_strict) {
                Layout::Strict
            } else {
                Layout::Enumerated
            },
            partial: node.partial == Some(true),
            position: self.manifest.position(&one.path),
            imports: node.imports.as_ref().map(|spec| {
                imports_of(spec, &one.name, self.allowlists, self.aliases, &self.unused)
            }),
            imported_by: node.imported_by.as_ref().map(|spec| AtlasImportedBy {
                message: spec.message.clone(),
                allow: list(&spec.allow),
            }),
            members: node
                .members
                .iter()
                .flatten()
                .map(|spec| AtlasMembers {
                    subject: spec.subject,
                    message: spec.message.clone(),
                })
                .collect(),
            surface: node
                .surface
                .iter()
                .flatten()
                .map(|spec| AtlasSurface {
                    message: spec.message.clone(),
                })
                .collect(),
            lines: lines_of(node),
            requires: siblings_of(node),
            requires_entries: entries_of(node),
            children: Vec::new(),
            rules: rules_of(&one.name, &self.names),
            files: 0,
        }
    }
}

/// Every node of the tree, in the order it is written, each parent before its children.
pub fn nodes_of(
    policy: &LoadedPolicy<'_>,
    manifest: WrittenManifest<'_>,
    slack: &SlackReport,
) -> Result<Vec<PlacedNode>, Unplaced> {
    let config: &Manifest = &policy.config;
    let no_aliases = IndexMap::new();
    let drawing = Drawing {
        manifest,
        aliases: config.aliases.as_ref().unwrap_or(&no_aliases),
        allowlists: &policy.import_rules,
        names: rule_names(policy),
        unused: slack
            .slack
            .iter()
            .map(|one| (one.node.as_str(), is_external(one.kind), one.entry.as_str()))
            .collect(),
    };
    let regex = |source: &str| JsRegex::new(source).map_err(|error| Unplaced(error.to_string()));
    let mut out: Vec<PlacedNode> = Vec::new();
    for one in place_tree(config).map_err(|thrown| Unplaced(thrown.0))? {
        let above = one.parent.and_then(|index| out.get_mut(index));
        let beneath_strict = above
            .as_ref()
            .is_some_and(|above| above.node.layout == Layout::Strict);
        let (path, parent) = match above {
            None => (one.key.to_owned(), None),
            Some(above) => {
                above.node.children.push(one.name.clone());
                (
                    format!("{}{}", above.node.path, one.key),
                    Some(above.node.id.clone()),
                )
            }
        };
        out.push(PlacedNode {
            node: drawing.node(&one, path, parent, beneath_strict),
            parent: one.parent,
            this: regex(&anchored(&one.source))?,
            under: regex(&prefixed(&format!("{}/", one.source)))?,
            wildcards: one.pattern.matches(['*', '{']).count(),
            pattern: one.pattern.clone(),
        });
    }
    Ok(out)
}

/// The nodes governing a file, root first, as indices: one of the tree's roots, then one child of the
/// last at each depth. Ties go to the key with fewer wildcards, `src/` over `**/`, and to
/// `crates/modules/{module}/` over the `crates/` it begins with.
pub fn chain_of(nodes: &[PlacedNode], file: &str) -> Vec<usize> {
    let mut chain: Vec<usize> = Vec::new();
    loop {
        let parent = chain.last().copied();
        let mut held: Option<(usize, &PlacedNode)> = None;
        for (index, one) in nodes.iter().enumerate() {
            if one.parent == parent
                && one.governs(file)
                && held.is_none_or(|(_, held)| one.is_drawn_over(held))
            {
                held = Some((index, one));
            }
        }
        let Some((index, _)) = held else {
            return chain;
        };
        chain.push(index);
    }
}
