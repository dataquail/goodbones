//! The as-built manifest (`packages/core/src/manifest/infer.ts`): the inverse of a probe.
//!
//! A probe goes from a rule to a synthetic fact and proves the rule can fire. This goes from the
//! real facts (every walked file and every edge it has) to a manifest in the policy's own
//! vocabulary that describes what the tree does today: one node per folder to a depth, every
//! folder `layout: open`, every node `unrestricted: true` with its `imports.allow` filled from the
//! edges its files actually have. `check` accepts it with zero violations, by construction.
//!
//! Nothing here reads a file or resolves a specifier: the host walks, parses and resolves, and
//! hands the answers in. The manifest is written as a [`Value`], in the key order the TypeScript
//! engine builds its object in, since that is the order `format_manifest_yaml` writes.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use crate::kernel::ordering::{Collation, compare_utf16};
use crate::kernel::value::{Object, Value};
use crate::modules::manifest::domain::glob::{captures_in, literal_glob};

/// Where one edge lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InferredTarget {
    /// A file on disk, repo-relative, walked or not. One outside every walk root is admitted by
    /// its exact path, since no node describes it.
    Local { path: String },
    /// A package, named as `imports.external` names it.
    External { package: String },
    /// The runtime's own (`node:fs`), admitted by its exact name.
    Builtin { path: String },
}

/// A folder holding a package marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferPackage {
    /// Repo-relative; `""` is the repository.
    pub root: String,
    /// Its source folder, when the language keeps one: depth counts from there.
    pub source: Option<String>,
}

/// What the host found.
#[derive(Debug, Clone, Copy)]
pub struct InferInput<'i> {
    /// Every walked file, repo-relative with forward slashes.
    pub files: &'i [String],
    /// Each file's edges, as resolved; a file absent from the map has none.
    pub targets: &'i HashMap<String, Vec<InferredTarget>>,
    /// The walk roots: folders, repo-relative, no trailing slash. Each is a top-level key.
    pub roots: &'i [String],
    pub packages: &'i [InferPackage],
    /// How many folders below a package's source root (or the walk root, outside any package)
    /// become nodes of their own.
    pub depth: usize,
}

impl InferInput<'_> {
    fn targets_of(&self, file: &str) -> &[InferredTarget] {
        self.targets.get(file).map_or(&[], Vec::as_slice)
    }
}

/// Sibling folders that look like members of one layer, and could be one wildcarded node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub parent: String,
    pub members: Vec<String>,
    pub shared_folders: Vec<String>,
    pub shared_stereotypes: Vec<String>,
    /// The capture the wildcarded key would declare: `{module}` under `modules/`.
    pub capture: String,
    /// How many edges run from one member into another.
    pub cross_edges: usize,
    /// The member-relative path every one of those edges lands on, when there is one.
    pub cross_reach: Option<String>,
}

/// A candidate the host accepted, with or without the tightening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generalization {
    pub parent: String,
    pub members: Vec<String>,
    pub capture: String,
    pub cross_reach: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InferOptions<'o> {
    pub generalize: &'o [Generalization],
    /// Fold a node's children into it when every child has the same allow set.
    pub collapse: bool,
    /// Written into every node's message.
    pub date: &'o str,
    /// The manifest's `resolve` block, as the decoded manifest carries it.
    pub resolve: Value,
    /// Carried over from an existing manifest, and used to shorten what is written.
    pub aliases: Option<Object>,
    pub baseline: &'o str,
    /// A no-cycles rule is written only when the tree passes it.
    pub has_cycles: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Inferred {
    pub manifest: Value,
    pub nodes: usize,
    pub files: usize,
}

// ---------------------------------------------------------------------------------------------
// Paths

fn dirname_of(file: &str) -> &str {
    file.rfind('/').and_then(|at| file.get(..at)).unwrap_or("")
}

fn basename_of(file: &str) -> &str {
    file.rfind('/')
        .and_then(|at| file.get(at + 1..))
        .unwrap_or(file)
}

/// `folder` is `p` or an ancestor of it. The empty folder is every path's.
fn is_under(p: &str, folder: &str) -> bool {
    folder.is_empty()
        || p == folder
        || p.strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn after(p: &str, folder: &str) -> String {
    p.get(folder.len() + 1..).unwrap_or("").to_owned()
}

fn depth_below(p: &str, folder: &str) -> usize {
    if p == folder {
        return 0;
    }
    let rest = if folder.is_empty() {
        p.to_owned()
    } else {
        after(p, folder)
    };
    rest.split('/').count()
}

fn sorted<I: IntoIterator<Item = String>>(items: I) -> Vec<String> {
    let mut list: Vec<String> = items.into_iter().collect();
    list.sort_by(|left, right| compare_utf16(left, right));
    list
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

// ---------------------------------------------------------------------------------------------
// Generalization: a member folder is rewritten as its capture, so the tree is built once over the
// rewritten paths and the members merge on their own.

struct Membership<'g> {
    group: &'g Generalization,
    member: &'g str,
}

fn member_folder(parent: &str, member: &str) -> String {
    if parent.is_empty() {
        member.to_owned()
    } else {
        format!("{parent}/{member}")
    }
}

fn member_of<'g>(p: &str, generalize: &'g [Generalization]) -> Option<Membership<'g>> {
    for group in generalize {
        for member in &group.members {
            if is_under(p, &member_folder(&group.parent, member)) {
                return Some(Membership { group, member });
            }
        }
    }
    None
}

fn captured_path_of(group: &Generalization) -> String {
    member_folder(&group.parent, &format!("{{{}}}", group.capture))
}

/// A folder's path, rewritten, as a glob that selects it: a name is itself, whatever characters it
/// has, and a capture is one only where a generalization put it.
fn glob_of(p: &str, generalize: &[Generalization]) -> String {
    let captured: Vec<String> = generalize.iter().map(captured_path_of).collect();
    let mut path = String::new();
    let mut out = String::new();
    for (at, segment) in p.split('/').enumerate() {
        if at > 0 {
            path.push('/');
            out.push('/');
        }
        path.push_str(segment);
        if captured.contains(&path) {
            out.push_str(segment);
        } else {
            out.push_str(&literal_glob(segment));
        }
    }
    out
}

fn rewrite(p: &str, generalize: &[Generalization]) -> String {
    let Some(Membership { group, member }) = member_of(p, generalize) else {
        return p.to_owned();
    };
    let folder = member_folder(&group.parent, member);
    let captured = captured_path_of(group);
    if p == folder {
        captured
    } else {
        format!("{captured}{}", p.get(folder.len()..).unwrap_or(""))
    }
}

// ---------------------------------------------------------------------------------------------
// The folder trie of the walked files, over rewritten paths.

#[derive(Debug)]
struct Folder {
    path: String,
    name: String,
    /// Original paths of the files directly in it.
    files: Vec<String>,
    children: IndexMap<String, Folder>,
}

impl Folder {
    fn new(path: String, name: String) -> Self {
        Self {
            path,
            name,
            files: Vec::new(),
            children: IndexMap::new(),
        }
    }
}

fn folder_at<'f>(root: &'f mut Folder, p: &str) -> &'f mut Folder {
    if p == root.path {
        return root;
    }
    let rest = if root.path.is_empty() {
        p.to_owned()
    } else {
        after(p, &root.path)
    };
    let mut at = root;
    for segment in rest.split('/') {
        let path = member_folder(&at.path, segment);
        at = at
            .children
            .entry(segment.to_owned())
            .or_insert_with(|| Folder::new(path, segment.to_owned()));
    }
    at
}

fn trie_of(input: &InferInput<'_>, generalize: &[Generalization]) -> Vec<Folder> {
    let mut roots: Vec<Folder> = input
        .roots
        .iter()
        .map(|root| Folder::new(root.clone(), basename_of(root).to_owned()))
        .collect();
    for file in input.files {
        let folder = rewrite(dirname_of(file), generalize);
        if let Some(root) = roots.iter_mut().find(|one| is_under(&folder, &one.path)) {
            folder_at(root, &folder).files.push(file.clone());
        }
    }
    roots
}

// ---------------------------------------------------------------------------------------------
// Which folders are nodes.

/// Every folder a depth is counted from: the walk roots, the package roots, the package source
/// roots, all rewritten. Sorted.
fn bases_of(input: &InferInput<'_>, generalize: &[Generalization]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut add = |one: String| {
        if !all.contains(&one) {
            all.push(one);
        }
    };
    for root in input.roots {
        add(root.clone());
    }
    for one in input.packages {
        add(rewrite(&one.root, generalize));
        if let Some(source) = &one.source {
            add(rewrite(source, generalize));
        }
    }
    sorted(all)
}

fn base_of<'b>(folder: &str, bases: &'b [String]) -> &'b str {
    let mut best: Option<&String> = None;
    for base in bases {
        if !is_under(folder, base) {
            continue;
        }
        if best.is_none_or(|best| utf16_length(base) > utf16_length(best)) {
            best = Some(base);
        }
    }
    best.map_or("", String::as_str)
}

/// A folder is a node when it is within `depth` of the base it counts from, or when it lies on the
/// way to one.
fn is_node(folder: &Folder, input: &InferInput<'_>, bases: &[String]) -> bool {
    input.roots.contains(&folder.path)
        || bases.iter().any(|base| is_under(base, &folder.path))
        || depth_below(&folder.path, base_of(&folder.path, bases)) <= input.depth
}

// ---------------------------------------------------------------------------------------------
// The node tree.

#[derive(Debug)]
struct Node<'f> {
    path: String,
    /// The path as a glob.
    glob: String,
    folder: &'f Folder,
    /// Original paths of every file this node governs: its own, and those in the folders beneath
    /// it that are not nodes.
    files: Vec<String>,
    children: IndexMap<String, Node<'f>>,
    /// Whether a folder beneath it holds files without being a node.
    stray: bool,
    allow: Vec<String>,
    external: Vec<String>,
    edges: usize,
}

fn add_unique(set: &mut Vec<String>, one: String) {
    if !set.contains(&one) {
        set.push(one);
    }
}

fn node_of<'f>(
    folder: &'f Folder,
    input: &InferInput<'_>,
    generalize: &[Generalization],
    bases: &[String],
) -> Node<'f> {
    let mut node = Node {
        path: folder.path.clone(),
        glob: glob_of(&folder.path, generalize),
        folder,
        files: folder.files.clone(),
        children: IndexMap::new(),
        stray: false,
        allow: Vec::new(),
        external: Vec::new(),
        edges: 0,
    };
    absorb(&mut node, folder, input, generalize, bases);
    node
}

fn absorb<'f>(
    node: &mut Node<'f>,
    from: &'f Folder,
    input: &InferInput<'_>,
    generalize: &[Generalization],
    bases: &[String],
) {
    for child in from.children.values() {
        if is_node(child, input, bases) {
            node.children
                .insert(child.name.clone(), node_of(child, input, generalize, bases));
        } else {
            node.stray = true;
            node.files.extend(child.files.iter().cloned());
            absorb(node, child, input, generalize, bases);
        }
    }
}

/// The deepest node whose folder holds `p` (a rewritten path).
fn governor_of<'n, 'f>(p: &str, roots: &'n [Node<'f>]) -> Option<&'n Node<'f>> {
    let mut at = roots.iter().find(|one| is_under(p, &one.path))?;
    while let Some(child) = at.children.values().find(|child| is_under(p, &child.path)) {
        at = child;
    }
    Some(at)
}

fn each_node<'n, 'f>(roots: &'n [Node<'f>], visit: &mut dyn FnMut(&'n Node<'f>)) {
    fn walk<'n, 'f>(node: &'n Node<'f>, visit: &mut dyn FnMut(&'n Node<'f>)) {
        visit(node);
        for child in node.children.values() {
            walk(child, visit);
        }
    }
    for root in roots {
        walk(root, visit);
    }
}

fn each_node_mut(roots: &mut [Node<'_>], visit: &mut dyn FnMut(&mut Node<'_>)) {
    fn walk(node: &mut Node<'_>, visit: &mut dyn FnMut(&mut Node<'_>)) {
        visit(node);
        for child in node.children.values_mut() {
            walk(child, visit);
        }
    }
    for root in roots {
        walk(root, visit);
    }
}

// ---------------------------------------------------------------------------------------------
// Allow sets.

/// What a local target is written as: the node that governs it, as a glob. A file directly in a
/// node that has children of its own is `node/*`; anything else is `node/**`. A capture in that
/// path survives only when the importer is in the same member; from anywhere else it is `*`.
fn entry_for(
    importer: &str,
    target: &str,
    roots: &[Node<'_>],
    generalize: &[Generalization],
) -> String {
    let rewritten = rewrite(target, generalize);
    let Some(node) = governor_of(&rewritten, roots) else {
        return literal_glob(target);
    };
    let from = member_of(importer, generalize);
    let to = member_of(target, generalize);
    let same_group = match (&from, &to) {
        (Some(from), Some(to)) => {
            from.group.parent == to.group.parent && from.group.capture == to.group.capture
        }
        _ => false,
    };
    if let (Some(to), Some(from)) = (&to, &from)
        && same_group
        && to.member != from.member
        && let Some(reach) = &to.group.cross_reach
    {
        let folder = member_folder(&to.group.parent, to.member);
        if target == format!("{folder}/{reach}") {
            let parent = if to.group.parent.is_empty() {
                String::new()
            } else {
                format!("{}/", glob_of(&to.group.parent, generalize))
            };
            return format!("{parent}*/{}", literal_glob(reach));
        }
    }
    let direct = dirname_of(&rewritten) == node.path && !node.children.is_empty();
    let glob = format!("{}/{}", node.glob, if direct { "*" } else { "**" });
    let Some(to) = to else {
        return glob;
    };
    let same_member = same_group && from.is_some_and(|from| from.member == to.member);
    if same_member {
        glob
    } else {
        glob.replacen(&format!("{{{}}}", to.group.capture), "*", 1)
    }
}

#[derive(Default)]
struct Additions {
    allow: Vec<String>,
    external: Vec<String>,
    edges: usize,
}

fn fill_allow_sets(roots: &mut [Node<'_>], input: &InferInput<'_>, generalize: &[Generalization]) {
    // Gathered in one pass over the tree as it stands, applied in a second in the same order.
    let mut additions: Vec<Additions> = Vec::new();
    each_node(roots, &mut |node| {
        let mut found = Additions::default();
        for file in &node.files {
            for target in input.targets_of(file) {
                found.edges += 1;
                match target {
                    InferredTarget::Local { path } => {
                        add_unique(&mut found.allow, entry_for(file, path, roots, generalize));
                    }
                    InferredTarget::Builtin { path } => add_unique(&mut found.allow, path.clone()),
                    InferredTarget::External { package } => {
                        add_unique(&mut found.external, package.clone());
                    }
                }
            }
        }
        additions.push(found);
    });
    let mut additions = additions.into_iter();
    each_node_mut(roots, &mut |node| {
        if let Some(found) = additions.next() {
            node.allow = found.allow;
            node.external = found.external;
            node.edges = found.edges;
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Candidates: siblings that share a shape.

/// `auth.module.ts` and `user.module.ts` are one kind of file; `index.ts` is its own.
fn stereotype_of(file: &str) -> String {
    let name = basename_of(file);
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() >= 3 {
        format!("*.{}", parts.get(1..).unwrap_or(&[]).join("."))
    } else {
        name.to_owned()
    }
}

#[derive(Debug, Clone)]
struct Profile {
    folders: Vec<String>,
    stereotypes: Vec<String>,
}

fn intersect(a: &[String], b: &[String]) -> Vec<String> {
    sorted(a.iter().filter(|one| b.contains(one)).cloned())
}

fn alike(a: &Profile, b: &Profile) -> bool {
    if intersect(&a.folders, &b.folders).len() >= 2 {
        return true;
    }
    let mut union: Vec<String> = a.stereotypes.clone();
    for one in &b.stereotypes {
        add_unique(&mut union, one.clone());
    }
    let ratio = intersect(&a.stereotypes, &b.stereotypes).len() as f64 / union.len() as f64;
    !union.is_empty() && ratio >= 0.5
}

fn profile_of(folder: &Folder) -> Profile {
    let mut stereotypes = Vec::new();
    for file in &folder.files {
        add_unique(&mut stereotypes, stereotype_of(file));
    }
    Profile {
        folders: folder.children.keys().cloned().collect(),
        stereotypes,
    }
}

/// `modules` → `module`; `entities` → `entity`; `packages` → `package`. Anything
/// unpronounceable is `name`.
pub fn singular_of(plural: &str) -> String {
    let word: String = plural.chars().filter(char::is_ascii_alphanumeric).collect();
    let drop = |count: usize| word.get(..word.len() - count).unwrap_or("").to_owned();
    let singular = if word.ends_with("ies") {
        format!("{}y", drop(3))
    } else if ["ses", "xes", "zes", "shes", "ches"]
        .iter()
        .any(|end| word.ends_with(end))
    {
        drop(2)
    } else if word.len() >= 2 && word.ends_with('s') && !word.ends_with("ss") {
        drop(1)
    } else {
        word.clone()
    };
    if singular.is_empty() || singular.starts_with(|one: char| one.is_ascii_digit()) {
        "name".to_owned()
    } else {
        singular
    }
}

fn groups_of(members: &[(String, Profile)], collation: &Collation) -> Vec<Vec<String>> {
    fn find<'a>(parent: &HashMap<&'a str, &'a str>, name: &'a str) -> &'a str {
        let mut at = name;
        while let Some(next) = parent.get(at).filter(|next| **next != at) {
            at = next;
        }
        at
    }
    let mut parent: HashMap<&str, &str> = members
        .iter()
        .map(|(name, _)| (name.as_str(), name.as_str()))
        .collect();
    for (i, (a, profile_a)) in members.iter().enumerate() {
        for (b, profile_b) in members.iter().skip(i + 1) {
            if alike(profile_a, profile_b) {
                let root_a = find(&parent, a);
                let root_b = find(&parent, b);
                parent.insert(root_a, root_b);
            }
        }
    }
    let mut groups: IndexMap<&str, Vec<String>> = IndexMap::new();
    for (name, _) in members {
        groups
            .entry(find(&parent, name))
            .or_default()
            .push(name.clone());
    }
    let mut list: Vec<Vec<String>> = groups
        .into_values()
        .filter(|group| group.len() >= 2)
        .map(sorted)
        .collect();
    list.sort_by(|a, b| {
        collation.compare(
            a.first().map_or("", String::as_str),
            b.first().map_or("", String::as_str),
        )
    });
    list
}

/// The sibling groups under every node of the tree as it stands with the generalizations already
/// accepted, never inside one. Ordered by `localeCompare`, in the host's collation.
pub fn candidates_of(
    input: &InferInput<'_>,
    generalize: &[Generalization],
    collation: &Collation,
) -> Vec<Candidate> {
    let trie = trie_of(input, generalize);
    let bases = bases_of(input, generalize);
    let roots: Vec<Node<'_>> = trie
        .iter()
        .map(|folder| node_of(folder, input, generalize, &bases))
        .collect();
    let mut candidates: Vec<Candidate> = Vec::new();

    each_node(&roots, &mut |node| {
        if !captures_in(&node.glob).is_empty() || node.children.len() < 2 {
            return;
        }
        let members: Vec<(String, Profile)> = sorted(node.children.keys().cloned())
            .into_iter()
            .filter_map(|name| {
                let folder = node.folder.children.get(&name)?;
                Some((name, profile_of(folder)))
            })
            .collect();
        let mut taken: HashSet<String> = HashSet::new();
        for group in groups_of(&members, collation) {
            let profiles: Vec<&Profile> = group
                .iter()
                .filter_map(|name| {
                    members
                        .iter()
                        .find(|(one, _)| one == name)
                        .map(|(_, profile)| profile)
                })
                .collect();
            let shared_of = |pick: &dyn Fn(&Profile) -> &Vec<String>| -> Vec<String> {
                let Some((head, rest)) = profiles.split_first() else {
                    return Vec::new();
                };
                let mut acc: Vec<String> = pick(head).clone();
                for profile in rest {
                    acc = intersect(&acc, pick(profile));
                }
                sorted(acc)
            };
            let shared_folders = shared_of(&|profile| &profile.folders);
            let shared_stereotypes = shared_of(&|profile| &profile.stereotypes);
            let mut capture = singular_of(&node.folder.name);
            let mut n = 2;
            // Nor a folder's own name in braces, which is no capture that was accepted before.
            let is_a_folder = |capture: &str| {
                let name = format!("{{{capture}}}");
                let path = member_folder(&node.path, &name);
                node.children.contains_key(&name)
                    && !generalize.iter().any(|one| captured_path_of(one) == path)
            };
            while taken.contains(&capture) || is_a_folder(&capture) {
                capture = format!("{}{n}", singular_of(&node.folder.name));
                n += 1;
            }
            taken.insert(capture.clone());

            let folder_of = |name: &str| member_folder(&node.path, name);
            let is_in = |p: &str| -> Option<&String> {
                group.iter().find(|name| is_under(p, &folder_of(name)))
            };
            let mut cross_edges = 0;
            let mut landings: Vec<String> = Vec::new();
            for file in input.files {
                let Some(from) = is_in(file) else {
                    continue;
                };
                for target in input.targets_of(file) {
                    let InferredTarget::Local { path } = target else {
                        continue;
                    };
                    let Some(to) = is_in(path) else {
                        continue;
                    };
                    if to == from {
                        continue;
                    }
                    cross_edges += 1;
                    add_unique(&mut landings, after(path, &folder_of(to)));
                }
            }
            let landings = sorted(landings);
            candidates.push(Candidate {
                parent: node.path.clone(),
                members: group.clone(),
                shared_folders,
                shared_stereotypes,
                capture,
                cross_edges,
                cross_reach: match landings.as_slice() {
                    [one] => Some(one.clone()),
                    _ => None,
                },
            });
        }
    });

    candidates.sort_by(|a, b| match collation.compare(&a.parent, &b.parent) {
        Ordering::Equal => collation.compare(
            a.members.first().map_or("", String::as_str),
            b.members.first().map_or("", String::as_str),
        ),
        other @ (Ordering::Less | Ordering::Greater) => other,
    });
    candidates
}

// ---------------------------------------------------------------------------------------------
// Collapse: children that all reach the same things are one node.

fn normalized(allow: &[String], under: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in allow {
        let one = if is_under(entry, under) {
            format!("{under}/**")
        } else {
            entry.clone()
        };
        add_unique(&mut out, one);
    }
    sorted(out)
}

fn collapse(node: &mut Node<'_>) {
    for child in node.children.values_mut() {
        collapse(child);
    }
    if node.children.is_empty()
        || node
            .children
            .values()
            .any(|child| !child.children.is_empty())
    {
        return;
    }
    let Some(first) = node.children.values().next() else {
        return;
    };
    let shared = normalized(&first.allow, &node.glob);
    let externals = sorted(first.external.iter().cloned());
    let agree = node.children.values().all(|child| {
        normalized(&child.allow, &node.glob) == shared
            && sorted(child.external.iter().cloned()) == externals
    });
    if !agree {
        return;
    }
    if !normalized(&node.allow, &node.glob)
        .iter()
        .all(|entry| shared.contains(entry))
    {
        return;
    }
    if !node.external.iter().all(|entry| externals.contains(entry)) {
        return;
    }
    node.allow = shared;
    node.external = externals;
    let children = std::mem::take(&mut node.children);
    for child in children.into_values() {
        node.files.extend(child.files);
        node.edges += child.edges;
    }
    node.stray = true;
}

// ---------------------------------------------------------------------------------------------
// Emitting.

fn shorten_with(aliases: Option<&Object>) -> impl Fn(&str) -> String {
    let mut entries: Vec<(String, String)> = aliases.map_or_default(|aliases| {
        aliases
            .iter()
            .filter_map(|(alias, target)| {
                target
                    .as_str()
                    .map(|target| (alias.clone(), target.to_owned()))
            })
            .collect()
    });
    entries.sort_by_key(|(_, target)| std::cmp::Reverse(utf16_length(target)));
    move |p: &str| {
        for (alias, target) in &entries {
            if p == target {
                return alias.clone();
            }
            if let Some(rest) = p.strip_prefix(target.as_str())
                && rest.starts_with('/')
            {
                return format!("{alias}{rest}");
            }
        }
        p.to_owned()
    }
}

const CATCH_ALL: &str = "**/";

fn text(value: impl Into<String>) -> Value {
    Value::String(value.into())
}

fn strings(values: Vec<String>) -> Value {
    Value::Array(values.into_iter().map(Value::String).collect())
}

fn number(value: usize) -> Value {
    Value::Number(value as f64)
}

fn plural(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

struct Emitter<'e> {
    options: &'e InferOptions<'e>,
    shorten: &'e dyn Fn(&str) -> String,
    unrestricted: usize,
    nodes: usize,
    files: usize,
}

impl Emitter<'_> {
    fn describe(&self, node: &Node<'_>) -> String {
        let date = self.options.date;
        if node.files.is_empty() {
            return format!("As built on {date}: no files of its own.");
        }
        let across = self
            .options
            .generalize
            .iter()
            .find(|group| captured_path_of(group) == node.path)
            .map_or_else(String::new, |group| {
                format!(
                    " across {} {} ({})",
                    group.members.len(),
                    basename_of(&group.parent),
                    group.members.join(", ")
                )
            });
        format!(
            "As built on {date}{across}: {}, {}.",
            plural(node.files.len(), "file"),
            plural(node.edges, "edge")
        )
    }

    fn emit(&mut self, node: &Node<'_>) -> Value {
        self.nodes += 1;
        self.files += node.files.len();
        let mut children = Object::new();
        for name in sorted(node.children.keys().cloned()) {
            if let Some(child) = node.children.get(&name) {
                let emitted = self.emit(child);
                children.insert(format!("{}/", basename_of(&child.glob)), emitted);
            }
        }
        if node.stray {
            let mut catch_all = Object::new();
            catch_all.insert("layout", text("open"));
            catch_all.insert("children", Value::Object(Object::new()));
            children.insert(CATCH_ALL, Value::Object(catch_all));
        }

        let mut out = Object::new();
        out.insert("message", text(self.describe(node)));
        out.insert("layout", text("open"));
        if !node.files.is_empty() {
            let mut imports = Object::new();
            imports.insert(
                "message",
                text(format!(
                    "This import is not on the allowlist infer wrote for {}/ on {}. Add it by name if it belongs here.",
                    node.path, self.options.date
                )),
            );
            imports.insert("unrestricted", Value::Bool(true));
            if !node.allow.is_empty() {
                imports.insert(
                    "allow",
                    strings(sorted(node.allow.iter().map(|one| (self.shorten)(one)))),
                );
            }
            if !node.external.is_empty() {
                imports.insert("external", strings(sorted(node.external.iter().cloned())));
            }
            out.insert("imports", Value::Object(imports));
            self.unrestricted += 1;
        }
        out.insert("children", Value::Object(children));
        Value::Object(out)
    }
}

/// The as-built manifest of what `input` describes.
pub fn infer_manifest(input: &InferInput<'_>, options: &InferOptions<'_>) -> Inferred {
    let generalize = options.generalize;
    let trie = trie_of(input, generalize);
    let bases = bases_of(input, generalize);
    let mut roots: Vec<Node<'_>> = trie
        .iter()
        .map(|folder| node_of(folder, input, generalize, &bases))
        .collect();
    fill_allow_sets(&mut roots, input, generalize);
    if options.collapse {
        for root in &mut roots {
            collapse(root);
        }
    }

    let shorten = shorten_with(options.aliases.as_ref());
    let mut emitter = Emitter {
        options,
        shorten: &shorten,
        unrestricted: 0,
        nodes: 0,
        files: 0,
    };
    let mut tree = Object::new();
    for root in &roots {
        let emitted = emitter.emit(root);
        tree.insert(format!("{}/", shorten(&root.glob)), emitted);
    }
    let within: Vec<String> = input
        .roots
        .iter()
        .map(|root| shorten(&format!("{}/**", literal_glob(root))))
        .collect();

    let mut manifest = Object::new();
    manifest.insert("resolve", options.resolve.clone());
    manifest.insert("baseline", text(options.baseline));
    if let Some(aliases) = options.aliases.as_ref().filter(|one| !one.is_empty()) {
        manifest.insert("aliases", Value::Object(aliases.clone()));
    }
    let mut limits = Object::new();
    limits.insert("unrestricted", number(emitter.unrestricted));
    limits.insert("partial", number(0));
    manifest.insert("limits", Value::Object(limits));
    if !options.has_cycles {
        let mut rule = Object::new();
        rule.insert("name", text("no-cycles"));
        rule.insert(
            "message",
            text(
                "These files import each other, directly or through others. The tree had no cycle when this manifest was inferred; keep it that way.",
            ),
        );
        rule.insert(
            "within",
            match within.as_slice() {
                [one] => text(one.clone()),
                _ => strings(within),
            },
        );
        let mut graph = Object::new();
        graph.insert("cycles", Value::Array(vec![Value::Object(rule)]));
        manifest.insert("graph", Value::Object(graph));
    }
    manifest.insert("tree", Value::Object(tree));

    Inferred {
        manifest: Value::Object(manifest),
        nodes: emitter.nodes,
        files: emitter.files,
    }
}

#[cfg(test)]
mod tests {
    use super::singular_of;

    #[test]
    fn it_names_the_capture_the_way_a_human_would() {
        for (plural, singular) in [
            ("modules", "module"),
            ("entities", "entity"),
            ("packages", "package"),
            ("boxes", "box"),
            ("branches", "branch"),
            ("classes", "class"),
            ("glass", "glass"),
            ("data", "data"),
            ("s", "s"),
            ("2fa", "name"),
            ("--", "name"),
            ("use-cases", "usecas"),
        ] {
            assert_eq!(singular_of(plural), singular, "{plural}");
        }
    }
}
