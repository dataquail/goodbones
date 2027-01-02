//! Reads the workspace index through the `FileSystem` port, with no `cargo` subprocess (ADR 3):
//! the root manifest's members, each package's targets and dependencies, every in-repository
//! path dependency in turn, and the `mod` tree of every target, walked as rustc finds files.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use goodbones_core::kernel::paths;
use goodbones_core::ports::FileSystem;
use indexmap::IndexMap;
use syn::Item;

use crate::declared::{Declared, declared_by};
use crate::kernel::{LineTable, Position, inside, is_under, join, parent};
use crate::modules::workspace::domain::cargo_manifest::{
    BuildScript, CargoManifest, DependencySpec, Edition, PackageSection, TargetSpec,
    WorkspaceSection, read_cargo_manifest,
};
use crate::modules::workspace::domain::patches::{Patched, patch_for};
use crate::modules::workspace::domain::workspace_index::{
    Crate, CrateId, Dependency, DependencyTarget, IndexLimit, ModKind, ModNode, ModTree, Place,
    Target, TargetKind, WorkspaceIndex,
};
use crate::scope::{Reach, Scope, scope_of};
use crate::syntax::{
    forbids_unsafe, has_conditional_path, has_path_attribute, is_cfg_test, name_of, path_attribute,
};

/// Why the index could not be read at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IndexUnreadable {
    #[error("{manifest} cannot be read: {detail}")]
    Unreadable { manifest: String, detail: String },
    #[error("{manifest} does not parse: {detail}")]
    Unparsable { manifest: String, detail: String },
}

/// One glob segment against one name: `*`, `?` and `[…]`, as Cargo's `glob` reads them.
fn segment_matches(pattern: &[char], name: &[char]) -> bool {
    match (pattern.split_first(), name.split_first()) {
        (None, None) => true,
        (Some(('*', rest)), _) => {
            segment_matches(rest, name)
                || name
                    .split_first()
                    .is_some_and(|(_, tail)| segment_matches(pattern, tail))
        }
        (Some(('?', rest)), Some((_, tail))) => segment_matches(rest, tail),
        (Some(('[', rest)), Some((one, tail))) => {
            let Some(close) = rest.iter().position(|c| *c == ']') else {
                return false;
            };
            let (set, after) = rest.split_at(close);
            let (negated, set) = match set.split_first() {
                Some(('!', inner)) => (true, inner),
                _ => (false, set),
            };
            let mut hit = false;
            let mut at = 0;
            while let Some(first) = set.get(at) {
                if set.get(at + 1) == Some(&'-')
                    && let Some(last) = set.get(at + 2)
                {
                    hit |= first <= one && one <= last;
                    at += 3;
                } else {
                    hit |= first == one;
                    at += 1;
                }
            }
            hit != negated && segment_matches(after.get(1..).unwrap_or(&[]), tail)
        }
        (Some((literal, rest)), Some((one, tail))) => literal == one && segment_matches(rest, tail),
        _ => false,
    }
}

fn is_glob(segment: &str) -> bool {
    segment.contains(['*', '?', '['])
}

/// The folders a members pattern matches under `dir`.
fn expand(fs: &dyn FileSystem, dir: &str, segments: &[&str], out: &mut Vec<String>) {
    let Some((first, rest)) = segments.split_first() else {
        out.push(dir.to_owned());
        return;
    };
    if *first == "**" {
        expand(fs, dir, rest, out);
        // A file lists nothing, so only folders are descended into.
        for name in fs.list(dir) {
            let child = join(dir, &name);
            if !fs.list(&child).is_empty() {
                expand(fs, &child, segments, out);
            }
        }
    } else if is_glob(first) {
        let pattern: Vec<char> = first.chars().collect();
        for name in fs.list(dir) {
            let chars: Vec<char> = name.chars().collect();
            if segment_matches(&pattern, &chars) {
                expand(fs, &join(dir, &name), rest, out);
            }
        }
    } else {
        expand(fs, &join(dir, first), rest, out);
    }
}

/// The workspace members: every folder a `members` entry matches that holds a `Cargo.toml`, less
/// those the workspace excludes, in the order the entries are written and the folders sorted.
fn members_of(fs: &dyn FileSystem, workspace: &Workspace, limits: &mut Vec<String>) -> Vec<String> {
    let mut members = Vec::new();
    for entry in &workspace.section.members {
        let Some(base) = inside(&join(&workspace.dir, entry)) else {
            limits.push(format!(
                "the workspace member `{entry}` lies outside the repository"
            ));
            continue;
        };
        let segments: Vec<&str> = base.split('/').filter(|one| !one.is_empty()).collect();
        let mut found = Vec::new();
        expand(fs, "", &segments, &mut found);
        found.sort();
        for dir in found {
            if fs.exists(&join(&dir, "Cargo.toml"))
                && !workspace.excludes(&dir)
                && !members.contains(&dir)
            {
                members.push(dir);
            }
        }
    }
    members
}

/// One module as its source writes it: its `mod` items, nested, and what it names.
#[derive(Debug, Default)]
struct ModBody {
    decls: Vec<ModDecl>,
    names: Rc<Scope>,
    /// `#![cfg(test)]` heads the file.
    test: bool,
}

#[derive(Debug)]
struct ModDecl {
    name: String,
    inline: Option<Rc<ModBody>>,
    path_attribute: bool,
    /// The folder `#[path = "…"]` gives an inline module's children.
    folder: Option<String>,
    /// A `cfg_attr` may name its file instead.
    conditional_path: bool,
    test: bool,
    position: Position,
    /// The arguments of a macro declare it, with this visibility. Where it has no file it is no module, since only
    /// the macro knows what it is.
    by_macro: Option<Reach>,
}

impl ModDecl {
    fn by_macro(one: Declared, lines: &LineTable) -> Self {
        let body = |held: Vec<Declared>| ModBody {
            decls: held
                .into_iter()
                .map(|one| Self::by_macro(one, lines))
                .collect(),
            ..ModBody::default()
        };
        Self {
            name: one.name,
            inline: one.inline.map(|held| Rc::new(body(held))),
            path_attribute: one.path_attribute,
            folder: one.folder,
            conditional_path: one.conditional_path,
            test: one.test,
            position: lines.position(one.span.start()),
            by_macro: Some(one.reach),
        }
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
fn body_of(items: &[Item], lines: &LineTable) -> ModBody {
    let decls = items
        .iter()
        .flat_map(|item| match item {
            Item::Mod(module) => vec![ModDecl {
                name: name_of(&module.ident),
                inline: module
                    .content
                    .as_ref()
                    .map(|(_, items)| Rc::new(body_of(items, lines))),
                path_attribute: has_path_attribute(&module.attrs),
                folder: path_attribute(&module.attrs),
                conditional_path: has_conditional_path(&module.attrs),
                test: is_cfg_test(&module.attrs),
                position: lines.position(module.ident.span().start()),
                by_macro: None,
            }],
            Item::Macro(one) => declared_by(one)
                .into_iter()
                .map(|one| ModDecl::by_macro(one, lines))
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    ModBody {
        decls,
        names: Rc::new(scope_of(items.iter(), lines)),
        test: false,
    }
}

struct Reader<'a> {
    disk: &'a Disk<'a>,
    parsed: HashMap<String, Rc<ModBody>>,
    /// Whether each file that parsed forbids unsafe code.
    forbids: HashMap<String, bool>,
    limits: HashMap<String, Vec<IndexLimit>>,
}

impl<'a> Reader<'a> {
    fn over(disk: &'a Disk<'a>) -> Self {
        Self {
            disk,
            parsed: HashMap::new(),
            forbids: HashMap::new(),
            limits: HashMap::new(),
        }
    }

    fn limit(&mut self, file: &str, reason: String, position: Position) {
        let list = self.limits.entry(file.to_owned()).or_default();
        let limit = IndexLimit { reason, position };
        if !list.contains(&limit) {
            list.push(limit);
        }
    }

    /// A file's module, parsed once for every target that reaches it. A file that does not parse
    /// declares nothing, and is noted.
    fn body(&mut self, file: &str) -> Rc<ModBody> {
        if let Some(found) = self.parsed.get(file) {
            return Rc::clone(found);
        }
        let mut body = Rc::default();
        if let Some((text, parsed)) = self.disk.source(file) {
            body = Rc::new(ModBody {
                test: is_cfg_test(&parsed.attrs),
                ..body_of(&parsed.items, &LineTable::new(&text))
            });
            self.forbids
                .insert(file.to_owned(), forbids_unsafe(&parsed.attrs));
        }
        self.parsed.insert(file.to_owned(), Rc::clone(&body));
        body
    }

    fn tree(&mut self, root: &str) -> ModTree {
        let body = self.body(root);
        let mut tree = ModTree {
            nodes: vec![ModNode {
                name: "crate".to_owned(),
                file: root.to_owned(),
                dir: parent(root),
                base: parent(root),
                kind: ModKind::File,
                parent: None,
                children: IndexMap::new(),
                names: Rc::clone(&body.names),
                test: body.test,
            }],
            exported_macros: body.names.exported_macros.clone(),
        };
        self.walk(&mut tree, 0, &body.decls);
        tree
    }

    /// The folder an inline module's out-of-line children are found in, as rustc finds it: the one
    /// `#[path]` gives, relative to the file's own folder or the enclosing inline module's, else
    /// the one named for the module.
    fn inline_dir(&mut self, file: &str, dir: &str, base: &str, decl: &ModDecl) -> String {
        if decl.conditional_path {
            self.limit(
                file,
                format!(
                    "the children of `mod {}` are read under {}; the folder a `cfg_attr` names instead is not followed",
                    decl.name,
                    join(dir, &decl.name)
                ),
                decl.position,
            );
        }
        let Some(folder) = &decl.folder else {
            return join(dir, &decl.name);
        };
        let written = join(base, folder);
        inside(&written).unwrap_or_else(|| {
            self.limit(
                file,
                format!(
                    "`#[path]` puts the children of `mod {}` outside the repository",
                    decl.name
                ),
                decl.position,
            );
            written
        })
    }

    /// The file an out-of-line `mod x;` reads: `x.rs` or `x/mod.rs` beside its parent's, or
    /// none, with the limit that says why.
    fn declared_file(
        &mut self,
        file: &str,
        dir: &str,
        decl: &ModDecl,
        kind: &mut ModKind,
    ) -> Option<String> {
        let flat = join(dir, &format!("{}.rs", decl.name));
        let folder = join(&join(dir, &decl.name), "mod.rs");
        let there = |path: &str| inside(path).is_some() && self.disk.fs.exists(path);
        match (there(&flat), there(&folder)) {
            (true, true) => {
                self.limit(
                    file,
                    format!(
                        "`mod {};` names both {flat} and {folder}, which rustc refuses",
                        decl.name
                    ),
                    decl.position,
                );
                None
            }
            (true, false) => Some(flat),
            (false, true) => Some(folder),
            (false, false) if decl.conditional_path => {
                *kind = ModKind::PathAttribute;
                None
            }
            (false, false) => {
                self.limit(
                    file,
                    format!(
                        "`mod {};` names no file: neither {flat} nor {folder} exists",
                        decl.name
                    ),
                    decl.position,
                );
                None
            }
        }
    }

    fn walk(&mut self, tree: &mut ModTree, at: usize, decls: &[ModDecl]) {
        let Some((file, dir, base, test)) = tree.node(at).map(|node| {
            (
                node.file.clone(),
                node.dir.clone(),
                node.base.clone(),
                node.test,
            )
        }) else {
            return;
        };
        for decl in decls {
            let child_dir = join(&dir, &decl.name);
            let mut node = ModNode {
                name: decl.name.clone(),
                file: file.clone(),
                dir: child_dir.clone(),
                base: child_dir,
                kind: ModKind::Inline,
                parent: Some(at),
                children: IndexMap::new(),
                names: Rc::default(),
                test: test || decl.test,
            };
            let mut nested = Rc::default();
            if let Some(inline) = &decl.inline {
                nested = Rc::clone(inline);
                node.dir = self.inline_dir(&file, &dir, &base, decl);
                node.base.clone_from(&node.dir);
            } else if decl.path_attribute {
                node.kind = ModKind::PathAttribute;
            } else {
                let found = self.declared_file(&file, &dir, decl, &mut node.kind);
                if found.is_none() && node.kind == ModKind::Inline {
                    node.kind = ModKind::Missing;
                }
                if node.kind == ModKind::Missing && decl.by_macro.is_some() {
                    continue;
                }
                if let Some(found) = found {
                    if decl.conditional_path {
                        self.limit(
                            &file,
                            format!(
                                "`mod {};` is read as {found}; the file a `cfg_attr` names instead is not followed",
                                decl.name
                            ),
                            decl.position,
                        );
                    }
                    // Declared again under another `cfg`, or inside itself, which rustc refuses.
                    let is_declared = tree.declares(at, &decl.name, &found);
                    if is_declared || tree.encloses(at, &found) {
                        // It is one module, which whoever sees one of the two can name.
                        if let Some(reach) = decl.by_macro.as_ref().filter(|_| is_declared)
                            && let Some(owner) = tree.nodes.get_mut(at)
                        {
                            Rc::make_mut(&mut owner.names).declare_by_macro(
                                &decl.name,
                                reach.clone(),
                                false,
                            );
                        }
                        continue;
                    }
                    node.kind = ModKind::File;
                    node.base = parent(&found);
                    nested = self.body(&found);
                    node.file = found;
                }
            }
            node.names = Rc::clone(&nested.names);
            node.test |= nested.test;
            tree.exported_macros
                .extend(nested.names.exported_macros.iter().cloned());
            // One name declared twice is the variants a `cfg` picks between. A path reaches the
            // one with a file, so a `#[path]` one beside it is not followed.
            let variants = tree
                .node(at)
                .and_then(|owner| owner.children.get(&decl.name))
                .map_or(&[][..], Vec::as_slice);
            let unfollowed = |kind: ModKind| kind == ModKind::PathAttribute;
            let mixed = node.kind != ModKind::Missing
                && variants
                    .iter()
                    .filter_map(|id| tree.node(*id))
                    .filter(|one| one.kind != ModKind::Missing)
                    .any(|one| unfollowed(one.kind) != unfollowed(node.kind));
            if mixed {
                self.limit(
                    &file,
                    format!(
                        "`mod {}` has several declarations, and the one `#[path]` names is not followed",
                        decl.name
                    ),
                    decl.position,
                );
            }
            let id = tree.nodes.len();
            tree.nodes.push(node);
            if let Some(owner) = tree.nodes.get_mut(at) {
                owner
                    .children
                    .entry(decl.name.clone())
                    .or_default()
                    .push(id);
            }
            self.walk(tree, id, &nested.decls);
            if let Some(reach) = &decl.by_macro {
                declare_by_macro(tree, at, id, reach, decl.test);
            }
        }
    }
}

/// Puts the module `id` that a macro declares among the names of the one it is in. One that is written in braces
/// and has no module with a file below it is taken out again: what it holds is the macro's.
fn declare_by_macro(tree: &mut ModTree, at: usize, id: usize, reach: &Reach, test: bool) {
    let Some(node) = tree.node(id) else {
        return;
    };
    let (name, is_inline) = (node.name.clone(), node.kind == ModKind::Inline);
    let is_empty = is_inline && node.children.is_empty();
    if is_empty {
        tree.nodes.truncate(id);
    }
    let Some(owner) = tree.nodes.get_mut(at) else {
        return;
    };
    if !is_empty {
        // As in code, none under test is in scope that has no file of its own.
        if is_inline && test {
            return;
        }
        Rc::make_mut(&mut owner.names).declare_by_macro(&name, reach.clone(), is_inline);
    } else if let Some(held) = owner.children.get_mut(&name) {
        held.retain(|one| *one != id);
        if held.is_empty() {
            owner.children.shift_remove(&name);
        }
    }
}

/// The `.rs` files directly in a folder, and the `x/main.rs` of each subfolder, as Cargo's
/// target auto-discovery finds them: `(name, root)`. It passes over a name that begins with a dot.
fn discover(fs: &dyn FileSystem, dir: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for name in fs.list(dir) {
        if name.starts_with('.') {
            continue;
        }
        let path = join(dir, &name);
        if let Some(stem) = name.strip_suffix(".rs") {
            if fs.read_text(&path).is_ok() {
                found.push((stem.to_owned(), path));
            }
        } else if fs.exists(&join(&path, "main.rs")) {
            found.push((name, join(&path, "main.rs")));
        }
    }
    found
}

/// The targets of one kind: the explicit entries, then what auto-discovery finds under `folder`
/// for a name or a root not taken.
fn targets_of(
    fs: &dyn FileSystem,
    dir: &str,
    kind: TargetKind,
    explicit: &[TargetSpec],
    folder: &str,
    auto: bool,
) -> Vec<(String, String)> {
    let mut targets: Vec<(String, String)> = Vec::new();
    for spec in explicit {
        let Some(name) = spec.name.clone() else {
            continue;
        };
        let root = if let Some(path) = &spec.path {
            // Normalized, so discovery finds it taken.
            let root = join(dir, path);
            inside(&root).unwrap_or(root)
        } else {
            let flat = join(dir, &format!("{folder}/{name}.rs"));
            let nested = join(dir, &format!("{folder}/{name}/main.rs"));
            if fs.exists(&flat) {
                flat
            } else if fs.exists(&nested) || kind != TargetKind::Bin {
                nested
            } else {
                join(dir, "src/main.rs")
            }
        };
        targets.push((name, root));
    }
    if auto {
        for (name, root) in discover(fs, &join(dir, folder)) {
            if !targets
                .iter()
                .any(|(taken, path)| *taken == name || *path == root)
            {
                targets.push((name, root));
            }
        }
    }
    targets
}

/// The name a package's library goes by, whether or not it has one.
fn lib_name_of(package: &PackageSection) -> String {
    package
        .lib
        .as_ref()
        .and_then(|lib| lib.name.clone())
        .unwrap_or_else(|| package.name.replace('-', "_"))
}

/// Every target, its root normalized. One whose root lies outside the repository is a limit.
fn crate_targets(
    fs: &dyn FileSystem,
    dir: &str,
    package: &PackageSection,
    edition: Edition,
    limits: &mut Vec<String>,
    outside: &mut Vec<String>,
) -> Vec<(TargetKind, String, String)> {
    let mut targets = Vec::new();
    for (kind, name, root) in written_targets(fs, dir, package, edition) {
        if let Some(root) = inside(&root) {
            targets.push((kind, name, root));
        } else {
            limits.push(format!(
                "the {} target `{name}` has its root outside the repository",
                kind.as_str()
            ));
            outside.push(paths::normalize(&root));
        }
    }
    targets
}

fn written_targets(
    fs: &dyn FileSystem,
    dir: &str,
    package: &PackageSection,
    edition: Edition,
) -> Vec<(TargetKind, String, String)> {
    let mut targets = Vec::new();
    let lib_name = lib_name_of(package);
    let lib_root = package
        .lib
        .as_ref()
        .and_then(|lib| lib.path.clone())
        .map_or_else(|| join(dir, "src/lib.rs"), |path| join(dir, &path));
    if package.lib.is_some() || (package.autolib && fs.exists(&lib_root)) {
        targets.push((TargetKind::Lib, lib_name, lib_root));
    }
    let mut bins = targets_of(
        fs,
        dir,
        TargetKind::Bin,
        &package.bins,
        "src/bin",
        package.autobins.is_on(edition),
    );
    let main = join(dir, "src/main.rs");
    if package.autobins.is_on(edition)
        && fs.exists(&main)
        && !bins
            .iter()
            .any(|(name, root)| *name == package.name || *root == main)
    {
        bins.push((package.name.clone(), main));
    }
    let groups = [
        (TargetKind::Bin, bins),
        (
            TargetKind::Test,
            targets_of(
                fs,
                dir,
                TargetKind::Test,
                &package.tests,
                "tests",
                package.autotests.is_on(edition),
            ),
        ),
        (
            TargetKind::Example,
            targets_of(
                fs,
                dir,
                TargetKind::Example,
                &package.examples,
                "examples",
                package.autoexamples.is_on(edition),
            ),
        ),
        (
            TargetKind::Bench,
            targets_of(
                fs,
                dir,
                TargetKind::Bench,
                &package.benches,
                "benches",
                package.autobenches.is_on(edition),
            ),
        ),
    ];
    for (kind, mut group) in groups {
        group.sort_by(|left, right| left.0.cmp(&right.0));
        targets.extend(group.into_iter().map(|(name, root)| (kind, name, root)));
    }
    let build = match &package.build {
        BuildScript::Off => None,
        BuildScript::Path(path) => Some(join(dir, path)),
        BuildScript::Auto => Some(join(dir, "build.rs")).filter(|path| fs.exists(path)),
    };
    if let Some(root) = build {
        targets.push((TargetKind::Build, "build-script-build".to_owned(), root));
    }
    targets
}

/// The limits on a manifest, each with the manifest it is on.
fn unread_of(dir: &str, limits: &[String]) -> Vec<(String, String)> {
    limits
        .iter()
        .map(|reason| (join(dir, "Cargo.toml"), reason.clone()))
        .collect()
}

/// What an entry turns on, over the `[workspace.dependencies]` entry it inherits: features add
/// up, and a member may turn the defaults back on but not off.
fn features_of(spec: &DependencySpec, inherited: Option<&DependencySpec>) -> (Vec<String>, bool) {
    let mut features = inherited.map_or_default(|one| one.features.clone());
    features.extend(spec.features.iter().cloned());
    let default_features = match inherited {
        None => spec.default_features.unwrap_or(true),
        Some(inherited) => {
            inherited.default_features.unwrap_or(true) || spec.default_features == Some(true)
        }
    };
    (features, default_features)
}

/// A package read, its dependencies not yet attributed.
struct Pending {
    dir: String,
    package: PackageSection,
    member: bool,
    /// The workspace its `workspace = true` dependencies inherit from.
    workspace: Option<Workspace>,
    limits: Vec<String>,
}

/// One workspace: its root's folder, and what the root declares.
#[derive(Clone)]
struct Workspace {
    dir: String,
    section: Rc<WorkspaceSection>,
}

impl Workspace {
    /// Whether the workspace leaves out the package at `dir`: under an `exclude` entry and no
    /// `members` one, as Cargo decides it.
    fn excludes(&self, dir: &str) -> bool {
        let under = |entries: &[String]| {
            entries
                .iter()
                .filter_map(|one| inside(&join(&self.dir, one)))
                .any(|one| is_under(dir, &one))
        };
        under(&self.section.exclude) && !under(&self.section.members)
    }
}

/// Finds the workspace a package belongs to as Cargo does, each manifest on the way up read once.
struct Workspaces<'a> {
    disk: &'a Disk<'a>,
    read: HashMap<String, Option<Workspace>>,
}

impl Workspaces<'_> {
    /// The workspace whose root is the manifest in `dir`, if it is one.
    fn rooted_at(&mut self, dir: &str) -> Option<Workspace> {
        if let Some(found) = self.read.get(dir) {
            return found.clone();
        }
        let path = join(dir, "Cargo.toml");
        let found = self
            .disk
            .fs
            .exists(&path)
            .then(|| self.disk.manifest(&path).ok())
            .flatten()
            .and_then(|manifest| manifest.workspace)
            .map(|section| Workspace {
                dir: dir.to_owned(),
                section: Rc::new(section),
            });
        self.read.insert(dir.to_owned(), found.clone());
        found
    }

    /// The package's own `[workspace]`, else the root `package.workspace` names, else the
    /// nearest one above that does not exclude it.
    fn of(&mut self, dir: &str, package: &PackageSection) -> Option<Workspace> {
        if let Some(own) = self.rooted_at(dir) {
            return Some(own);
        }
        if let Some(named) = &package.workspace {
            return inside(&join(dir, named)).and_then(|root| self.rooted_at(&root));
        }
        let mut above = dir.to_owned();
        while !above.is_empty() {
            above = parent(&above);
            if let Some(found) = self.rooted_at(&above)
                && !found.excludes(dir)
            {
                return Some(found);
            }
        }
        None
    }
}

impl Pending {
    /// What a dependency comes to once inherited: the folder its `path` is relative to, and the
    /// entry that says where it is. `None` when the workspace does not name it.
    fn effective<'p>(&'p self, spec: &'p DependencySpec) -> Option<(&'p str, &'p DependencySpec)> {
        if !spec.workspace {
            return Some((&self.dir, spec));
        }
        let workspace = self.workspace.as_ref()?;
        let inherited = workspace.section.dependencies.get(&spec.key)?;
        Some((&workspace.dir, inherited))
    }
}

/// The tree as the index is read from it. Every manifest and every source goes through here, so
/// one that is there and does not parse is noted, whatever its reader goes on without.
struct Disk<'a> {
    fs: &'a dyn FileSystem,
    refused: RefCell<BTreeSet<String>>,
}

impl<'a> Disk<'a> {
    fn over(fs: &'a dyn FileSystem) -> Self {
        Self {
            fs,
            refused: RefCell::default(),
        }
    }

    fn noted<T, E>(&self, path: &str, read: Result<T, E>) -> Result<T, E> {
        if read.is_err() && self.fs.exists(path) {
            self.refused.borrow_mut().insert(path.to_owned());
        }
        read
    }

    fn manifest(&self, path: &str) -> Result<CargoManifest, IndexUnreadable> {
        let text = self
            .fs
            .read_text(path)
            .map_err(|error| IndexUnreadable::Unreadable {
                manifest: path.to_owned(),
                detail: error.to_string(),
            });
        let read = text.and_then(|text| {
            read_cargo_manifest(&text).map_err(|detail| IndexUnreadable::Unparsable {
                manifest: path.to_owned(),
                detail,
            })
        });
        self.noted(path, read)
    }

    /// A source, parsed, with its text.
    fn source(&self, path: &str) -> Option<(String, syn::File)> {
        let read = self.fs.read_text(path).map_err(|_| ()).and_then(|text| {
            syn::parse_file(&text)
                .map(|file| (text, file))
                .map_err(|_| ())
        });
        self.noted(path, read).ok()
    }
}

/// Where a dependency's `path` leads: an in-repository folder holding a `Cargo.toml`, or `None`
/// for a foreign one.
fn path_of(fs: &dyn FileSystem, base: &str, spec: &DependencySpec) -> Option<String> {
    let path = spec.path.as_ref()?;
    let dir = inside(&join(base, path))?;
    fs.exists(&join(&dir, "Cargo.toml")).then_some(dir)
}

/// Whether the package in `dir` says `workspace = "<root>"`.
fn names_workspace(disk: &Disk<'_>, dir: &str, root: &str) -> bool {
    disk.manifest(&join(dir, "Cargo.toml"))
        .ok()
        .and_then(|manifest| manifest.package?.workspace)
        .and_then(|named| inside(&join(dir, &named)))
        .is_some_and(|named| named == root)
}

/// The patches whose crate lies in the repository. Cargo reads them from the root of the
/// workspace it builds, so one set applies to every package the index reads.
fn patches_from(
    disk: &Disk<'_>,
    root_dir: &str,
    root: &CargoManifest,
    workspaces: &mut Workspaces<'_>,
) -> Vec<Patched> {
    let above = root
        .package
        .as_ref()
        .filter(|_| root.workspace.is_none())
        .and_then(|package| workspaces.of(root_dir, package))
        .and_then(|found| {
            disk.manifest(&join(&found.dir, "Cargo.toml"))
                .ok()
                .map(|manifest| (found.dir, manifest.patches))
        });
    let (base, patches) = above.unwrap_or_else(|| (root_dir.to_owned(), root.patches.clone()));
    patches
        .iter()
        .filter_map(|patch| {
            let dir = path_of(disk.fs, &base, &patch.spec)?;
            let package = disk.manifest(&join(&dir, "Cargo.toml")).ok()?.package?;
            let version = package
                .version
                .clone()
                .or_else(|| workspaces.of(&dir, &package)?.section.version.clone())
                .unwrap_or_else(|| "0.0.0".to_owned());
            Some(Patched::new(patch, dir, &version))
        })
        .collect()
}

/// The crates the walk found, each with its dependencies placed and its targets' module trees
/// read.
fn crates_of(
    fs: &dyn FileSystem,
    pending: &[Pending],
    place: &dyn Fn(&str, &DependencySpec) -> Option<String>,
    reader: &mut Reader<'_>,
) -> Vec<Crate> {
    let ids: HashMap<String, CrateId> = pending
        .iter()
        .enumerate()
        .map(|(id, one)| (one.dir.clone(), id))
        .collect();
    let mut crates = Vec::new();
    for one in pending {
        let mut dependencies = Vec::new();
        for spec in &one.package.dependencies {
            let Some((base, effective)) = one.effective(spec) else {
                continue;
            };
            let found = place(base, effective).and_then(|dir| ids.get(&dir));
            let target = match found {
                Some(id) => DependencyTarget::InRepository(*id),
                None => DependencyTarget::Foreign(
                    effective
                        .package
                        .clone()
                        .unwrap_or_else(|| spec.key.clone()),
                ),
            };
            let name = found
                .filter(|_| effective.package.is_none())
                .and_then(|id| pending.get(*id))
                .map_or_else(
                    || spec.key.replace('-', "_"),
                    |krate| lib_name_of(&krate.package),
                );
            let (features, default_features) =
                features_of(spec, spec.workspace.then_some(effective));
            dependencies.push(Dependency {
                name,
                key: spec.key.clone(),
                kind: spec.kind,
                target,
                features,
                default_features,
                optional: spec.optional,
            });
        }
        let mut limits = one.limits.clone();
        let mut outside_roots = Vec::new();
        let inherited = one.workspace.as_ref().map(|one| one.section.edition);
        let edition = one.package.edition.or(inherited).unwrap_or_default();
        let written = crate_targets(
            fs,
            &one.dir,
            &one.package,
            edition,
            &mut limits,
            &mut outside_roots,
        );
        let targets: Vec<Target> = written
            .into_iter()
            .map(|(kind, name, root)| Target {
                kind,
                name,
                tree: reader.tree(&root),
                forbids_unsafe: reader.forbids.get(&root).copied(),
                root,
            })
            .collect();
        for reason in &limits {
            for target in &targets {
                reader.limit(
                    &target.root,
                    format!("{}: {reason}", join(&one.dir, "Cargo.toml")),
                    Position::START,
                );
            }
        }
        crates.push(Crate {
            dir: one.dir.clone(),
            package: one.package.name.clone(),
            lib_name: targets
                .iter()
                .find(|target| target.kind == TargetKind::Lib)
                .map(|target| target.name.clone()),
            proc_macro: one.package.proc_macro,
            workspace_member: one.member,
            targets,
            outside_roots,
            dependencies,
            target_predicates: one.package.target_predicates.clone(),
            target_triples: one.package.target_triples.clone(),
            features: one.package.features.clone(),
            lints_workspace: one.package.lints_workspace,
        });
    }
    crates
}

/// The root manifest's own limits, said on the first target of the first crate.
fn put_root_limits(
    limits: &mut HashMap<String, Vec<IndexLimit>>,
    crates: &[Crate],
    manifest: &str,
    root_limits: Vec<String>,
) {
    for reason in root_limits {
        if let Some(first) = crates.first().and_then(|krate| krate.targets.first()) {
            limits
                .entry(first.root.clone())
                .or_default()
                .push(IndexLimit {
                    reason: format!("{manifest}: {reason}"),
                    position: Position::START,
                });
        }
    }
}

/// Where each file a target's module tree reads stands: its crate, target and module.
fn places_of(crates: &[Crate]) -> HashMap<String, Place> {
    let mut places = HashMap::new();
    for (krate, entry) in crates.iter().enumerate() {
        for (target, one) in entry.targets.iter().enumerate() {
            for (id, node) in one.tree.nodes.iter().enumerate() {
                if node.kind != ModKind::File || places.contains_key(&node.file) {
                    continue;
                }
                places.insert(
                    node.file.clone(),
                    Place {
                        krate,
                        target,
                        node: Some(id),
                        module_path: one.tree.path_of(id),
                        test: node.test,
                    },
                );
            }
        }
    }
    places
}

/// Reads the index from the manifest at `manifest` (repo-relative).
pub fn read_workspace_index_use_case(
    fs: &dyn FileSystem,
    manifest: &str,
) -> Result<WorkspaceIndex, IndexUnreadable> {
    let disk = Disk::over(fs);
    let root_dir = parent(manifest);
    let root = disk.manifest(manifest)?;
    let mut root_limits = root.limits.clone();
    // Members first, so that a crate both reach is one.
    let mut members: VecDeque<String> = VecDeque::new();
    let mut others: VecDeque<String> = VecDeque::new();
    if root.package.is_some() {
        members.push_back(root_dir.clone());
    }
    // A member the root lists from outside its folder is found from the root alone.
    let listed = root.workspace.clone().map(|section| Workspace {
        dir: root_dir.clone(),
        section: Rc::new(section),
    });
    if let Some(workspace) = &listed {
        members.extend(members_of(fs, workspace, &mut root_limits));
    }

    let mut workspaces = Workspaces {
        disk: &disk,
        read: HashMap::new(),
    };
    let patches = patches_from(&disk, &root_dir, &root, &mut workspaces);
    let place = |base: &str, spec: &DependencySpec| {
        path_of(fs, base, spec).or_else(|| patch_for(&patches, spec).map(|one| one.dir.clone()))
    };
    let mut unread: Vec<(String, String)> = root_limits
        .iter()
        .map(|reason| (manifest.to_owned(), reason.clone()))
        .collect();
    let mut pending: Vec<Pending> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some((dir, member)) = members
        .pop_front()
        .map(|dir| (dir, true))
        .or_else(|| others.pop_front().map(|dir| (dir, false)))
    {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let (manifest, limits) = if dir == root_dir {
            (root.clone(), std::mem::take(&mut root_limits))
        } else {
            match disk.manifest(&join(&dir, "Cargo.toml")) {
                Ok(read) => {
                    let limits = read.limits.clone();
                    (read, limits)
                }
                Err(error) => {
                    root_limits.push(error.to_string());
                    unread.push((join(&dir, "Cargo.toml"), error.to_string()));
                    continue;
                }
            }
        };
        let Some(package) = manifest.package else {
            if member && dir != root_dir {
                unread.extend(unread_of(&dir, &limits));
            }
            continue;
        };
        let own = if member { listed.clone() } else { None };
        let mut one = Pending {
            workspace: own.or_else(|| workspaces.of(&dir, &package)),
            dir,
            package,
            member,
            limits,
        };
        let mut missing = Vec::new();
        for spec in &one.package.dependencies {
            match one.effective(spec) {
                Some((base, effective)) => {
                    if let Some(found) = place(base, effective) {
                        // A member's path dependency under the root is a member too, and so is one
                        // elsewhere whose `package.workspace` names the root. What `[patch]` puts
                        // in is not: the manifest names no path.
                        let joins = one.member
                            && effective.path.is_some()
                            && listed.as_ref().is_some_and(|workspace| {
                                if is_under(&found, &workspace.dir) {
                                    !workspace.excludes(&found)
                                } else {
                                    names_workspace(&disk, &found, &workspace.dir)
                                }
                            });
                        if joins {
                            members.push_back(found);
                        } else {
                            others.push_back(found);
                        }
                    }
                }
                None => missing.push(format!(
                    "the dependency `{}` inherits from `[workspace.dependencies]`, which does not name it",
                    spec.key
                )),
            }
        }
        if member {
            // The root's own limits are there already.
            if one.dir != root_dir {
                unread.extend(unread_of(&one.dir, &one.limits));
            }
            unread.extend(unread_of(&one.dir, &missing));
        }
        one.limits.extend(missing);
        pending.push(one);
    }

    let mut reader = Reader::over(&disk);
    let crates = crates_of(fs, &pending, &place, &mut reader);
    let mut limits = reader.limits;
    put_root_limits(&mut limits, &crates, manifest, root_limits);

    let places = places_of(&crates);

    Ok(WorkspaceIndex {
        manifest: manifest.to_owned(),
        crates,
        places,
        limits,
        unread,
        unparsed: disk.refused.into_inner().into_iter().collect(),
        unsafe_code: root.workspace.and_then(|one| one.unsafe_code),
    })
}

#[cfg(test)]
mod tests {
    use goodbones_core::testing::FileSystemFake;

    use super::{read_workspace_index_use_case, segment_matches};
    use crate::modules::workspace::domain::workspace_index::{
        CrateRef, DependencyTarget, ModKind, TargetKind,
    };

    fn matches(pattern: &str, name: &str) -> bool {
        segment_matches(
            &pattern.chars().collect::<Vec<_>>(),
            &name.chars().collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_glob_segment_matches_as_cargo_globs() {
        assert!(matches("*", "app"));
        assert!(matches("a*", "app"));
        assert!(!matches("b*", "app"));
        assert!(matches("a?p", "app"));
        assert!(matches("[a-c]pp", "bpp"));
        assert!(!matches("[!a-c]pp", "bpp"));
    }

    fn workspace() -> FileSystemFake {
        FileSystemFake::new(
            Vec::<String>::new(),
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/skip\"]\n[workspace.dependencies]\ngb = { package = \"core-lib\", path = \"crates/core\" }\n",
                ),
                ("crates/core/Cargo.toml", "[package]\nname = \"core-lib\"\n"),
                (
                    "crates/core/src/lib.rs",
                    "pub mod a;\nmod b { mod c; }\n#[path = \"x.rs\"] mod d;\n#[cfg(test)] mod a_test;\nmod gone;\n",
                ),
                ("crates/core/src/a.rs", "pub mod inner;\n"),
                ("crates/core/src/a/inner.rs", ""),
                ("crates/core/src/b/c/mod.rs", ""),
                ("crates/core/src/a_test.rs", ""),
                ("crates/core/src/stray.rs", ""),
                (
                    "crates/app/Cargo.toml",
                    "[package]\nname = \"my-app\"\n[dependencies]\ngb = { workspace = true }\nserde-json = { package = \"serde_json\", version = \"1\" }\nlocal = { path = \"../../vendor/local\" }\n[dev-dependencies]\ntesty = \"1\"\n",
                ),
                ("crates/app/src/lib.rs", ""),
                ("crates/app/src/main.rs", ""),
                ("crates/app/src/bin/tool.rs", ""),
                ("crates/app/tests/it.rs", ""),
                ("crates/app/build.rs", ""),
                ("crates/skip/Cargo.toml", "[package]\nname = \"skip\"\n"),
                ("vendor/local/Cargo.toml", "[package]\nname = \"local\"\n"),
                ("vendor/local/src/lib.rs", ""),
            ],
        )
    }

    #[test]
    fn it_reads_members_targets_dependencies_and_trees() {
        let fs = workspace();
        let index = read_workspace_index_use_case(&fs, "Cargo.toml").unwrap();
        let dirs: Vec<&str> = index.crates.iter().map(|one| one.dir.as_str()).collect();
        assert_eq!(dirs, ["crates/app", "crates/core", "vendor/local"]);
        let app = &index.crates[0];
        assert_eq!(app.lib_name.as_deref(), Some("my_app"));
        let targets: Vec<(TargetKind, &str, &str)> = app
            .targets
            .iter()
            .map(|one| (one.kind, one.name.as_str(), one.root.as_str()))
            .collect();
        assert_eq!(
            targets,
            [
                (TargetKind::Lib, "my_app", "crates/app/src/lib.rs"),
                (TargetKind::Bin, "my-app", "crates/app/src/main.rs"),
                (TargetKind::Bin, "tool", "crates/app/src/bin/tool.rs"),
                (TargetKind::Test, "it", "crates/app/tests/it.rs"),
                (
                    TargetKind::Build,
                    "build-script-build",
                    "crates/app/build.rs"
                ),
            ]
        );
        let deps: Vec<(&str, &DependencyTarget)> = app
            .dependencies
            .iter()
            .map(|one| (one.name.as_str(), &one.target))
            .collect();
        assert_eq!(
            deps,
            [
                ("gb", &DependencyTarget::InRepository(1)),
                (
                    "serde_json",
                    &DependencyTarget::Foreign("serde_json".to_owned())
                ),
                ("local", &DependencyTarget::InRepository(2)),
                ("testy", &DependencyTarget::Foreign("testy".to_owned())),
            ]
        );
        // A member's path dependency under the root is a member, listed or not.
        assert!(index.crates[2].workspace_member);

        let core = &index.crates[1].targets[0].tree;
        let names: Vec<(String, ModKind, &str)> = core
            .nodes
            .iter()
            .enumerate()
            .map(|(id, node)| (core.path_of(id).join("::"), node.kind, node.file.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                (String::new(), ModKind::File, "crates/core/src/lib.rs"),
                ("a".to_owned(), ModKind::File, "crates/core/src/a.rs"),
                (
                    "a::inner".to_owned(),
                    ModKind::File,
                    "crates/core/src/a/inner.rs"
                ),
                ("b".to_owned(), ModKind::Inline, "crates/core/src/lib.rs"),
                (
                    "b::c".to_owned(),
                    ModKind::File,
                    "crates/core/src/b/c/mod.rs"
                ),
                (
                    "d".to_owned(),
                    ModKind::PathAttribute,
                    "crates/core/src/lib.rs"
                ),
                (
                    "a_test".to_owned(),
                    ModKind::File,
                    "crates/core/src/a_test.rs"
                ),
                (
                    "gone".to_owned(),
                    ModKind::Missing,
                    "crates/core/src/lib.rs"
                ),
            ]
        );
        assert!(index.places["crates/core/src/a_test.rs"].test);
        assert_eq!(
            index.limits_of("crates/core/src/lib.rs")[0].reason,
            "`mod gone;` names no file: neither crates/core/src/gone.rs nor crates/core/src/gone/mod.rs exists"
        );
        let stray = index.place_of("crates/core/src/stray.rs").unwrap();
        assert_eq!(stray.node, None);
        assert_eq!(stray.module_path, ["stray"]);
        assert_eq!(index.place_of("crates/app/other.rs"), None);
    }

    #[test]
    fn what_a_policy_over_the_manifests_judges_is_read() {
        let fs = FileSystemFake::new(
            Vec::<String>::new(),
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"a\", \"broken\", \"nameless\"]\n[workspace.lints.rust]\nunsafe_code = { level = \"forbid\", priority = 1 }\n",
                ),
                (
                    "a/Cargo.toml",
                    "[package]\nname = \"a\"\nedition = \"2024\"\nworkspace = \"..\"\n[[bin]]\nname = \"far\"\npath = \"../../far.rs\"\n[lints]\nworkspace = true\n[features]\nfull = [\"dep:x\"]\n[dependencies]\nx = { version = \"1\", optional = true }\nodd = 3\n",
                ),
                ("a/src/lib.rs", "#![forbid(unsafe_code)]\n"),
                ("a/src/main.rs", "fn main() {}\n"),
                ("a/tests/t.rs", "fn ("),
                ("broken/Cargo.toml", "[package"),
                ("nameless/Cargo.toml", "[package]\nname = 3\n"),
            ],
        );
        let index = read_workspace_index_use_case(&fs, "Cargo.toml").unwrap();
        assert_eq!(index.unsafe_code.as_deref(), Some("forbid"));
        let a = &index.crates[0];
        assert!(a.lints_workspace);
        assert_eq!(a.features["full"], ["dep:x"]);
        assert!(a.dependencies[0].optional);
        let forbids: Vec<Option<bool>> = a.targets.iter().map(|one| one.forbids_unsafe).collect();
        assert_eq!(forbids, [Some(true), Some(false), None]);
        assert_eq!(a.outside_roots, ["../far.rs"]);
        // Every file read that does not parse, whichever of its readers met it.
        assert_eq!(index.unparsed, ["a/tests/t.rs", "broken/Cargo.toml"]);
        let unread: Vec<&str> = index.unread.iter().map(|(at, _)| at.as_str()).collect();
        assert_eq!(
            unread,
            ["a/Cargo.toml", "broken/Cargo.toml", "nameless/Cargo.toml"]
        );
    }

    /// As `cargo metadata` lists `workspace_members`, for a workspace below the repository's root.
    #[test]
    fn a_path_dependency_elsewhere_is_a_member_when_it_names_the_workspace() {
        let members = |named: &str| {
            let b = format!("[package]\nname = \"b\"\n{named}");
            let fs = FileSystemFake::new(
                Vec::<String>::new(),
                &[
                    ("ws/Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
                    (
                        "ws/a/Cargo.toml",
                        "[package]\nname = \"a\"\n[dependencies]\nb = { path = \"../../b\" }\n",
                    ),
                    ("b/Cargo.toml", b.as_str()),
                ],
            );
            read_workspace_index_use_case(&fs, "ws/Cargo.toml")
                .unwrap()
                .crates
                .iter()
                .map(|one| one.workspace_member)
                .collect::<Vec<bool>>()
        };
        assert_eq!(members("workspace = \"../ws\"\n"), [true, true]);
        assert_eq!(members("workspace = \"../other\"\n"), [true, false]);
        assert_eq!(members(""), [true, false]);
    }

    #[test]
    fn the_extern_prelude_is_the_targets_own() {
        let fs = workspace();
        let index = read_workspace_index_use_case(&fs, "Cargo.toml").unwrap();
        let lib = Some(TargetKind::Lib);
        assert_eq!(
            index.declared_crate(Some(0), lib, false, "gb"),
            Some(CrateRef::InRepository(1))
        );
        assert_eq!(index.declared_crate(Some(0), lib, false, "testy"), None);
        assert_eq!(
            index.declared_crate(Some(0), lib, true, "testy"),
            Some(CrateRef::Foreign("testy".to_owned()))
        );
        assert_eq!(index.declared_crate(Some(0), lib, false, "my_app"), None);
        assert_eq!(
            index.declared_crate(Some(0), Some(TargetKind::Bin), false, "my_app"),
            Some(CrateRef::InRepository(0))
        );
        assert_eq!(
            index.declared_crate(Some(0), Some(TargetKind::Build), false, "gb"),
            None
        );
        assert_eq!(
            index.declared_crate(None, None, false, "std"),
            Some(CrateRef::Builtin("std".to_owned()))
        );
    }
}
