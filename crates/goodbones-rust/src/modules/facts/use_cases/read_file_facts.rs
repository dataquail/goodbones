//! Reads one Rust file's facts over the workspace index (ADR 3, "The fact model"): every leaf of
//! every `use` tree and every path of two or more segments in an expression, a type, a pattern, an
//! attribute or a parseable macro body, and those that start at a crate in any other, each
//! classified by its first segment in the scopes enclosing it and split where the index says its
//! module ends; the export sites, member sites
//! and calls; and, as limits, what the pack cannot see.
//!
//! Whatever `#[cfg(test)]` is written on (an item, a statement, an expression, a field, a match
//! arm) is recorded as a limit, since an inline test module has no path a policy could tell it
//! apart by. Of what is under it only the declared and the called names are read, apart from the
//! others (ADR 7). A file reached through an out-of-line
//! `#[cfg(test)] mod x;` is the exception: the declaration is still an edge, and the file's own
//! items are read, with the package's dev-dependencies in its extern prelude.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::rc::Rc;

use goodbones_core::kernel::facts::{
    Binding, BindingKind, DeclarationKind, ExportSite, MemberSite, MemberSubject, Site, SiteKind,
};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Fields, Generics, Item, LitStr, Meta, Path, Token, Type, Visibility};

use crate::calls::MATCHES;
use crate::cfgs::{self, Named};
use crate::declared::{Declared, declared_by};
use crate::groups::{GroupId, Groups, MAX_USES};
use crate::items::{implementation_of, item_sites, macro_names};
use crate::kernel::{LineTable, Position};
use crate::literals::{strings_among, strings_of};
use crate::modules::facts::domain::prelude::{
    BUILTIN_ATTRIBUTES, BUILTIN_DERIVES, TOOL_PRELUDE, is_prelude_name,
};
use crate::modules::facts::domain::read_facts::{
    Literals, ReadEdge, ReadExportSite, ReadFacts, ReadItemSite, ReadLimit, ReadMemberSite,
    ReadSite,
};
use crate::modules::workspace::domain::names::{NameKind, Viewer, shipped_kind};
use crate::modules::workspace::domain::workspace_index::{
    CrateId, CrateRef, ModKind, ModTree, Place, TargetKind, WorkspaceIndex,
};
use crate::paths::{Found, Paths, STRINGIFY, is_quote};
use crate::scope::{Reach, Scope, UseBinding, renamed, scope_of, use_leaves};
use crate::syntax::{
    Verbatim, applied, expr_attrs, has_path_attribute, is_cfg_test, is_macro_exported, item_attrs,
    name_of,
};
use crate::words::{
    Applies, MatchesBody, Modules, async_among, attributes_among, expansions, unsafe_among,
};

/// A crate-absolute path: the crate it starts at and the segments after the crate root.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Absolute {
    krate: CrateRef,
    path: Vec<String>,
}

/// What a path's first segment makes of it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Class {
    /// Not an edge: `Self`, a generic, an item of this file, a prelude name, or a name a glob
    /// brings in.
    Internal,
    Edge(Absolute),
    /// The first segment is one of the crates by the prelude, and a glob brings in the same name
    /// from these places, where a `use` of this file binds it.
    Doubt {
        crates: Vec<CrateRef>,
        bound_at: Vec<Absolute>,
        reason: String,
    },
    Limit(String),
}

/// A scope that a path is looked up in.
#[derive(Clone)]
struct Open {
    names: Rc<Scope>,
    /// The module path of a module scope (`crate` left out); `None` for a block.
    module: Option<Vec<String>>,
}

impl Deref for Open {
    type Target = Scope;

    fn deref(&self) -> &Scope {
        &self.names
    }
}

/// What stands in the path of a module of a body for the block it is written in, the scope at `at`:
/// no path names such a module from without.
fn block_segment(at: usize) -> String {
    format!("{{{at}}}")
}

fn is_block_segment(segment: &str) -> bool {
    segment.starts_with('{')
}

/// Goes up one module, out of the blocks it is written in too. `false` above the crate root.
fn climb(path: &mut Vec<String>) -> bool {
    let is_below = path.pop().is_some();
    while path.pop_if(|one| is_block_segment(one)).is_some() {}
    is_below
}

/// The inline modules of a file that are in no tree, by their paths.
type Inline = HashMap<Vec<String>, Vec<Rc<Scope>>>;

fn inline_modules<'i>(
    items: impl Iterator<Item = &'i Item>,
    above: &[String],
    lines: &LineTable,
    out: &mut Inline,
) {
    for item in items {
        if let Item::Mod(module) = item
            && let Some((_, inner)) = &module.content
            && !is_cfg_test(&module.attrs)
        {
            let mut path = above.to_vec();
            path.push(name_of(&module.ident));
            inline_modules(inner.iter(), &path, lines, out);
            let names = Rc::new(scope_of(inner.iter(), lines));
            out.entry(path).or_default().push(names);
        }
    }
}

/// The way of one path through the `use`s of its file.
#[derive(Default)]
struct Trail {
    /// The names being followed, each by its scope and whether more stands after it. One that comes
    /// back to itself is bound by something else, as an item that a macro writes.
    open: Vec<(*const Scope, String, bool)>,
    /// What was followed to its end.
    done: Vec<(*const Scope, Absolute)>,
    /// How often a name came back to itself.
    turns: usize,
}

/// When a path's first segment is looked for behind the globs in scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Globs {
    /// Before the extern prelude, as rustc reads a path that is not an import's.
    First,
    /// After it: an import's path that could be either does not compile.
    Last,
    /// Not at all: a glob's own path is not looked for behind its neighbours.
    Off,
}

/// The module of this file that a glob of `module` is over, where its path says so by itself.
fn module_of_glob(module: &[String], scope: &Scope, glob: &UseBinding) -> Option<Vec<String>> {
    if glob.absolute {
        return None;
    }
    let first = glob.path.first()?;
    if first == "crate" {
        return Some(glob.path.get(1..)?.to_vec());
    }
    let mut over = module.to_vec();
    let mut rest = glob.path.as_slice();
    while let Some((step, after)) = rest.split_first() {
        match step.as_str() {
            "self" => {}
            "super" if climb(&mut over) => {}
            "super" => return None,
            _ => break,
        }
        rest = after;
    }
    if rest.len() == glob.path.len() && !scope.types.contains_key(first) {
        return None;
    }
    over.extend(rest.iter().cloned());
    Some(over)
}

/// The bindings one name may stand for at once: the first, and each a `cfg` gates.
fn variants<'b>(bindings: impl Iterator<Item = &'b UseBinding>) -> Vec<&'b UseBinding> {
    let mut open = false;
    bindings
        .filter(|one| one.gated || !std::mem::replace(&mut open, true))
        .collect()
}

/// How a path reads in the file holding it.
enum Split {
    /// Its module is held in this very file.
    Inside,
    /// It goes through this module, which has no file.
    Missing(String),
    At {
        specifier: String,
        /// The inline modules at the end of the specifier, which the file it resolves to holds.
        inline: Vec<String>,
        rest: Vec<String>,
    },
}

/// What stands before the next path visited, of a path that starts at a type: `<u8>::method`.
enum Before {
    Nothing,
    /// A type that is no path. What follows is a name of it, and no path of its own.
    Type,
    /// The path that the type is, which what follows is below.
    Path(Path),
}

/// The path that a type is, where it is nothing more.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
fn path_of_type(of: &Type) -> Option<&Path> {
    match of {
        Type::Path(one) if one.qself.is_none() => Some(&one.path),
        Type::Paren(one) => path_of_type(&one.elem),
        Type::Group(one) => path_of_type(&one.elem),
        _ => None,
    }
}

/// How deep alias expansion may go before a name is taken to be unattributable.
const MAX_EXPANSION: usize = 16;

/// How many different globs one module of a macro's body may have. Each path looks behind them all, so
/// with more, one that starts at the name of a crate is not read.
const MAX_GLOBS: usize = 32;

/// What stands for the rest of a path that is not written out. No name is one.
const UNWRITTEN: &str = "$";

/// The context a file is read in: where the index places it.
struct Context<'i> {
    index: &'i WorkspaceIndex,
    file: &'i str,
    place: Option<Place>,
    krate: Option<CrateId>,
    kind: Option<TargetKind>,
}

impl Context<'_> {
    fn tree(&self) -> Option<&ModTree> {
        self.place
            .as_ref()
            .and_then(|place| self.index.target(place))
            .map(|target| &target.tree)
    }

    fn test(&self) -> bool {
        self.place.as_ref().is_some_and(|place| place.test)
    }

    fn prelude(&self, name: &str) -> Vec<CrateRef> {
        let target = self.place.as_ref().map(|place| place.target);
        self.index
            .extern_prelude(self.krate, target, self.test(), name)
    }
}

/// The item visited last, for the paths of its own attributes, whose macros run before the item is there.
struct Own {
    /// What it binds.
    names: Scope,
    /// Where its last attribute starts. Those of what is in the item come after it.
    last: proc_macro2::LineColumn,
}

/// Where a path in a macro is looked up.
struct Start {
    /// The groups of the body, the one of its module first.
    scopes: Vec<GroupId>,
    /// Globs of the body that may give the first name too.
    rivals: Vec<UseBinding>,
    /// It starts at what a `use` binds, and at no crate's name.
    is_bound: bool,
}

/// The globs of a macro's body.
struct BodyGlobs {
    of_group: HashMap<GroupId, Vec<UseBinding>>,
    /// Each of a module with the groups that have it: whether what is beside its group sees it is not known.
    of_module: HashMap<GroupId, Vec<(UseBinding, HashSet<GroupId>)>>,
}

impl BodyGlobs {
    fn of(paths: &Paths) -> Self {
        let mut out = Self {
            of_group: HashMap::new(),
            of_module: HashMap::new(),
        };
        for one in &paths.found {
            if !one.leaf.as_ref().is_some_and(|leaf| leaf.glob) {
                continue;
            }
            let glob = UseBinding {
                path: one.path.clone(),
                reach: Reach::Everywhere,
                gated: true,
                absolute: one.absolute,
            };
            let root = paths.groups.root(one.group);
            let of_module = out.of_module.entry(root).or_default();
            if let Some((_, at)) = of_module.iter_mut().find(|(held, _)| *held == glob) {
                at.insert(one.group);
            } else if of_module.len() <= MAX_GLOBS {
                of_module.push((glob.clone(), HashSet::from([one.group])));
            }
            let of_group = out.of_group.entry(one.group).or_default();
            if of_group.len() <= MAX_GLOBS && !of_group.contains(&glob) {
                of_group.push(glob);
            }
        }
        out
    }
}

/// Which of the groups around a path gives its first name by a `use`, and whether one nearer has a parameter of it.
fn binding_group(one: &Found, groups: &Groups, around: &[GroupId]) -> (Option<usize>, bool) {
    let Some(first) = one.path.first() else {
        return (None, false);
    };
    let bound = one.leaf.as_ref().and_then(|leaf| leaf.bound.as_ref());
    for (at, group) in around.iter().enumerate().rev() {
        let Some(names) = groups.names(*group) else {
            continue;
        };
        // No parameter starts an import.
        if one.leaf.is_none() && names.parameters.contains(first) {
            return (None, true);
        }
        // `use a::a;` does not start at itself.
        let is_itself = *group == one.group && bound == Some(first);
        if !is_itself && names.uses.contains_key(first) {
            return (Some(at), false);
        }
    }
    (None, false)
}

struct Reader<'c, 'i> {
    cx: &'c Context<'i>,
    lines: LineTable,
    scopes: Vec<Open>,
    /// The inline modules the index does not have: those of a body that is open, and every one of a
    /// file that no `mod` declaration reaches.
    inline: Inline,
    generics: Vec<Vec<String>>,
    own: Option<Own>,
    /// What each type this file declares is declared as, for an `impl` block's members.
    declared: HashMap<String, DeclarationKind>,
    before: Before,
    /// What is visited is under a `#[cfg(test)]`: only its names are read, into `sites`.
    in_test: bool,
    /// What is visited is in the arguments of a macro, whose `unsafe`s are read as tokens.
    in_macro: bool,
    /// What is visited is a pattern that is read as an expression: a path in it is no value.
    in_pattern: bool,
    literals: Literals,
    /// Which modules of the crate hold one with a file of its own, by their nodes, as far as was asked.
    files_below: RefCell<HashMap<usize, bool>>,
    /// Within a path in a macro that starts at a bound name: how many more `use`s it may be looked up by, and none
    /// once that was too many.
    uses_left: Cell<Option<usize>>,
    out: ReadFacts,
}

const UNREAD_ATTRIBUTE: &str =
    "the arguments of this attribute do not parse, so the paths in them are not all read";

const UNREAD_ARM: &str = "an arm of this `cfg_select!` does not parse as an expression, so where the next one begins is a guess";
const VERBATIM: &str =
    "this syntax is newer than the parser, or unstable: the paths and the names in it are not read";

/// What the arguments of a macro that quotes record, whether or not they parse.
fn quoted_body(name: &str) -> String {
    let becomes = if name == STRINGIFY {
        "becomes a string"
    } else {
        "is code for where it is expanded"
    };
    format!("the body of `{name}!` {becomes}, so the paths and the calls in it are not read")
}

/// What a macro's arguments record that are no expressions. In test code no path is read.
fn unread_body(name: &str, in_test: bool) -> String {
    if in_test {
        format!(
            "the body of `{name}!` does not parse as comma-separated expressions, so the paths in it are not read, and of its calls no bare `name(..)` is"
        )
    } else {
        format!(
            "the body of `{name}!` does not parse as comma-separated expressions: of its paths only those that start with `crate`, `self`, `super`, a crate or a name that a `use` binds are read, each as far as it is written out. Of its calls a bare `name(..)` and a function that is passed are not, and what may be a pattern or a type is read as one. A `#[cfg(test)]` in it before what is no Rust, or before a comparison with `<`, may leave more unread than it is on"
        )
    }
}

/// What every item under `#[cfg(test)]` records.
const TEST_ITEM: &str = "an item under `#[cfg(test)]` is read only by a rule with `tests: true`";

/// What anything smaller under `#[cfg(test)]` records.
const TEST_CODE: &str = "code under `#[cfg(test)]` is read only by a rule with `tests: true`";

fn segments_of(path: &Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|segment| name_of(&segment.ident))
        .collect()
}

fn generic_names(generics: &Generics) -> Vec<String> {
    generics
        .params
        .iter()
        .filter_map(|param| match param {
            syn::GenericParam::Type(one) => Some(name_of(&one.ident)),
            syn::GenericParam::Const(one) => Some(name_of(&one.ident)),
            syn::GenericParam::Lifetime(_) => None,
        })
        .collect()
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
fn declared_types(items: &[Item], out: &mut HashMap<String, DeclarationKind>) {
    for item in items {
        let found = match item {
            Item::Struct(one) => Some((&one.ident, DeclarationKind::Class)),
            Item::Union(one) => Some((&one.ident, DeclarationKind::Class)),
            Item::Enum(one) => Some((&one.ident, DeclarationKind::Enum)),
            Item::Trait(one) => Some((&one.ident, DeclarationKind::Interface)),
            Item::TraitAlias(one) => Some((&one.ident, DeclarationKind::Interface)),
            Item::Type(one) => Some((&one.ident, DeclarationKind::Type)),
            Item::Mod(one) => {
                if let Some((_, inner)) = &one.content {
                    declared_types(inner, out);
                }
                None
            }
            _ => None,
        };
        if let Some((ident, kind)) = found {
            out.entry(name_of(ident)).or_insert(kind);
        }
    }
}

impl Reader<'_, '_> {
    fn position_of(&self, span: proc_macro2::Span) -> Position {
        self.lines.position(span.start())
    }

    fn limit(&mut self, reason: String, position: Position) {
        self.out.limits.push(ReadLimit {
            reason,
            position,
            lost_path: false,
        });
    }

    /// A limit on a path of the source, which is an import no rule is asked about.
    fn lost_path(&mut self, reason: String, position: Position) {
        if self.in_test {
            return;
        }
        self.out.limits.push(ReadLimit {
            reason,
            position,
            lost_path: true,
        });
    }

    /// The module path of the nearest module scope at or above `scope`.
    fn module_at(&self, scope: usize) -> Vec<String> {
        self.scopes
            .get(..=scope)
            .unwrap_or_default()
            .iter()
            .rev()
            .find_map(|one| one.module.clone())
            .unwrap_or_default()
    }

    fn current(&self) -> usize {
        self.scopes.len().saturating_sub(1)
    }

    /// A `self::` or `super::` path, from the module of scope `from`.
    fn relative(&self, segments: &[String], from: usize, written: &str) -> Class {
        let mut path = self.module_at(from);
        let mut remaining = segments.iter().peekable();
        // `self::super::x` is `super::x`.
        remaining.next_if(|one| *one == "self");
        while remaining.next_if(|one| *one == "super").is_some() {
            if !climb(&mut path) {
                return Class::Limit(format!("`{written}` climbs past the crate root"));
            }
        }
        path.extend(remaining.cloned());
        Class::Edge(Absolute {
            krate: CrateRef::Own,
            path,
        })
    }

    /// Classifies a path by its first segment, looked up from scope `from` outward, in the
    /// order ADR 3 gives. `excluded` holds the `use` bindings already expanded on the way here.
    fn classify(
        &self,
        segments: &[String],
        absolute: bool,
        from: usize,
        excluded: &[(usize, String)],
        globs: Globs,
    ) -> Vec<Class> {
        let Some((first, rest)) = segments.split_first() else {
            return vec![Class::Internal];
        };
        let written = segments.join("::");
        let unattributable = || {
            vec![Class::Limit(format!(
                "`{written}` starts with `{first}`, which names nothing in scope, no crate this target depends on, and nothing in the prelude"
            ))]
        };
        if absolute {
            let crates = self.cx.prelude(first);
            if crates.is_empty() {
                return unattributable();
            }
            return edges_into(crates, rest);
        }
        if excluded.len() > MAX_EXPANSION {
            return unattributable();
        }
        if excluded.is_empty()
            && (first == "Self" || self.generics.iter().flatten().any(|name| name == first))
        {
            return vec![Class::Internal];
        }
        let placed = self.cx.place.is_some();
        match first.as_str() {
            "crate" | "self" | "super" if !placed => {
                return vec![Class::Limit(format!(
                    "`{written}` cannot be made crate-absolute: this file is under no target root"
                ))];
            }
            "crate" => {
                return vec![Class::Edge(Absolute {
                    krate: CrateRef::Own,
                    path: rest.to_vec(),
                })];
            }
            "self" | "super" => return vec![self.relative(segments, from, &written)],
            _ => {}
        }
        let scopes = (0..=from.min(self.current())).rev();
        let mut opaque = false;
        let mut doubts = Vec::new();
        for at in scopes.clone() {
            let Some(scope) = self.scopes.get(at) else {
                continue;
            };
            let key = (at, first.clone());
            let bindings: Vec<&UseBinding> = if rest.is_empty() {
                scope.uses.get(first).into_iter().flatten().collect()
            } else {
                self.starting(scope, &self.module_at(at), first)
            };
            if !bindings.is_empty() && !excluded.contains(&key) {
                let mut seen = excluded.to_vec();
                seen.push(key);
                if let Some(classes) = self.through_alias(&bindings, segments, at, &seen, globs) {
                    return classes;
                }
            }
            // Where the arm of a macro does not hold that has the module, a glob may give the name.
            if globs != Globs::Off
                && scope.by_macro.contains(first)
                && self.cx.prelude(first).is_empty()
                && let Some(classes) = self.through_globs(segments, at, excluded)
            {
                return classes;
            }
            if let Some(class) = self.declared_at(scope, at, segments) {
                return vec![class];
            }
            opaque |= !scope.globs.is_empty();
            if globs == Globs::First
                && let Some(classes) = self.through_globs(segments, at, excluded)
            {
                return classes;
            }
            if globs == Globs::First {
                doubts.extend(self.globbed_here(first, at, excluded));
            }
            if scope.module.is_some() {
                break;
            }
        }
        let crates = self.cx.prelude(first);
        if !crates.is_empty() {
            let doubt = (!doubts.is_empty()).then(|| Class::Doubt {
                crates: crates.clone(),
                bound_at: doubts,
                reason: format!(
                    "`{written}` starts with `{first}`, which is either the crate `{first}` or the name that a `use` of this file binds and a glob brings in: the pack cannot see whether the `use` binds a type or module"
                ),
            });
            let mut classes = edges_into(crates, rest);
            classes.extend(doubt);
            return classes;
        }
        if globs == Globs::Last {
            for at in scopes {
                if let Some(classes) = self.through_globs(segments, at, excluded) {
                    return classes;
                }
                if self.scopes.get(at).is_some_and(|one| one.module.is_some()) {
                    break;
                }
            }
        }
        if opaque || is_prelude_name(first) {
            vec![Class::Internal]
        } else {
            unattributable()
        }
    }

    /// What the `use`s of a name in the module `above` may start a longer path by. Beside a module that a macro
    /// declares, one that goes through the module itself leaves it the name.
    fn starting<'s>(&self, scope: &'s Scope, above: &[String], name: &str) -> Vec<&'s UseBinding> {
        let gives_way = scope.by_macro.contains(name) && self.cx.prelude(name).is_empty();
        let bindings = scope.starting(name);
        bindings
            .filter(|one| !gives_way || !one.goes_through(name, above))
            .collect()
    }

    /// Whether a path from the module `at` leads into the braces of a module that a macro writes, and to no module there.
    fn is_unread(&self, scope: &Scope, at: usize, segments: &[String]) -> bool {
        let mut path = self.module_at(at);
        path.extend(segments.iter().cloned());
        let tree = self.cx.tree().filter(|_| {
            let first = segments.first();
            first.is_some_and(|first| !scope.modules.contains_key(first))
        });
        tree.is_some_and(|tree| {
            let (node, taken) = tree.walk(&path);
            let found = tree.node(node).filter(|_| taken < path.len());
            found.is_some_and(|one| one.kind == ModKind::Inline && one.file == self.cx.file)
        })
    }

    /// A path whose first segment an item of the scope `at` declares.
    fn declared_at(&self, scope: &Scope, at: usize, segments: &[String]) -> Option<Class> {
        let (first, rest) = segments.split_first()?;
        // Which arm of the macro holds is not known, and the crate is there in the others.
        // What its braces hold beside modules with a file is not read, so a path there names nothing that is known.
        if scope.by_macro.contains(first)
            && (!self.cx.prelude(first).is_empty() || self.is_unread(scope, at, segments))
        {
            return None;
        }
        let module = self.module_at(at);
        let below = |mut path: Vec<String>| {
            path.extend(segments.iter().cloned());
            Class::Edge(Absolute {
                krate: CrateRef::Own,
                path,
            })
        };
        if scope.types.contains_key(first) && !scope.modules.contains_key(first) {
            // What a module written in this file holds may be a `use`.
            let mut path = module.clone();
            if self.scopes.get(at).is_some_and(|one| one.module.is_none()) {
                path.push(block_segment(at));
                path.push(first.clone());
                let is_inline = self.is_inline(&path);
                path.pop();
                return Some(if is_inline {
                    below(path)
                } else {
                    Class::Internal
                });
            }
            path.push(first.clone());
            return Some(if !rest.is_empty() && self.is_inline(&path) {
                below(module)
            } else {
                Class::Internal
            });
        }
        // A value is what a path of one segment may name, beside a crate of the same name.
        if rest.is_empty() && scope.values.contains(first) && self.cx.prelude(first).is_empty() {
            return Some(Class::Internal);
        }
        scope.modules.contains_key(first).then(|| below(module))
    }

    fn viewer(&self, at: usize) -> Option<Viewer> {
        self.cx.place.as_ref().map(|place| Viewer {
            krate: place.krate,
            target: place.target,
            module: self.module_at(at),
        })
    }

    /// A path whose first segment a glob in the scope `at` brings in as a type or module: an
    /// edge when it names a module other than the glob's own, whose edge carries the rest. `None`
    /// when no glob there is seen to (one over a foreign crate cannot be read), or when what it
    /// brings in is a crate this target names by itself.
    fn through_globs(
        &self,
        segments: &[String],
        at: usize,
        excluded: &[(usize, String)],
    ) -> Option<Vec<Class>> {
        let first = segments.first()?;
        let globs = &self.scopes.get(at)?.globs;
        let viewer = self.viewer(at)?;
        let declared = !self.cx.prelude(first).is_empty();
        // A glob that only brings back the module which a macro declares here gives no other.
        let mut beside = self.module_at(at);
        beside.push(first.clone());
        let by_macro = self.scopes.get(at)?.by_macro.contains(first);
        let brings_back = |of: &Absolute| {
            let over = (&of.krate, of.path.as_slice());
            let index = self.cx.index;
            by_macro
                && (of.krate == CrateRef::Own && of.path.starts_with(&beside)
                    || index.glob_supplies_only(&viewer, over, first, &beside))
        };
        let supplying = variants(globs.iter().filter(|glob| {
            let over = self.globbed(glob, at, excluded);
            over.iter().filter(|of| !brings_back(of)).any(|of| {
                match self.supplied(&viewer, of, first) {
                    NameKind::Type => true,
                    NameKind::Crate => !declared,
                    // A `use` of this file binds it, whatever it is.
                    NameKind::Unknown => !declared && self.binds_here(&viewer, of, first),
                    NameKind::Absent | NameKind::Value => false,
                }
            })
        }));
        let modules: Vec<(CrateRef, usize)> = supplying
            .iter()
            .flat_map(|glob| self.globbed(glob, at, excluded))
            .map(|of| (of.krate.clone(), self.depth_of(&of)))
            .collect();
        let mut classes = self.expanded(&supplying, segments, at, excluded, Globs::Off);
        for class in &mut classes {
            if let Class::Edge(of) = class
                && modules.contains(&(of.krate.clone(), self.depth_of(of)))
                && !self.is_inside(of)
            {
                *class = Class::Internal;
            }
        }
        (!classes.is_empty()).then_some(classes)
    }

    /// What a glob over a module supplies under a name.
    fn supplied(&self, viewer: &Viewer, of: &Absolute, name: &str) -> NameKind {
        if self.is_unplaced(of) {
            return self.supplied_unplaced(viewer, &of.path, name, &mut Vec::new());
        }
        let index = self.cx.index;
        index.glob_supplies(viewer, &of.krate, &of.path, name)
    }

    /// Whether a path is into this file, and to a module that the index does not have.
    fn is_unplaced(&self, of: &Absolute) -> bool {
        let place = self.cx.place.as_ref();
        of.krate == CrateRef::Own
            && (of.path.iter().any(|one| is_block_segment(one))
                || place
                    .is_some_and(|one| one.node.is_none() && of.path.starts_with(&one.module_path)))
    }

    /// [`Self::supplied`], of a module that the index does not have.
    fn supplied_unplaced(
        &self,
        viewer: &Viewer,
        module: &[String],
        name: &str,
        seen: &mut Vec<Vec<String>>,
    ) -> NameKind {
        if seen.iter().any(|one| one == module) {
            return NameKind::Absent;
        }
        seen.push(module.to_vec());
        let of = Absolute {
            krate: CrateRef::Own,
            path: module.to_vec(),
        };
        let mut found = NameKind::Absent;
        for (scope, taken) in self.scopes_inside(&of) {
            if taken < module.len() {
                return NameKind::Unknown;
            }
            let is_seen = |reach: &Reach| reach.covers(module, true, &viewer.module);
            let mut declared = [&scope.types, &scope.modules]
                .into_iter()
                .filter_map(|names| names.get(name))
                .flatten();
            if declared.any(is_seen) {
                return NameKind::Type;
            }
            if scope.values.contains(name) {
                found = found.max(NameKind::Value);
            }
            let mut bindings = scope.uses.get(name).into_iter().flatten();
            if bindings.any(|one| is_seen(&one.reach)) {
                found = found.max(NameKind::Unknown);
            }
            let here = Viewer {
                module: module.to_vec(),
                ..viewer.clone()
            };
            for glob in scope.globs.iter().filter(|one| is_seen(&one.reach)) {
                let Some(path) = module_of_glob(module, &scope, glob) else {
                    continue;
                };
                let over = Absolute {
                    krate: CrateRef::Own,
                    path,
                };
                let kind = if self.is_unplaced(&over) {
                    self.supplied_unplaced(&here, &over.path, name, seen)
                } else {
                    self.supplied(&here, &over, name)
                };
                // What the index cannot follow is a name only where this file binds it.
                if kind != NameKind::Unknown || self.binds_here(&here, &over, name) {
                    found = found.max(kind);
                }
            }
        }
        found
    }

    fn is_inline(&self, path: &[String]) -> bool {
        if self.inline.contains_key(path) {
            return true;
        }
        self.cx.tree().is_some_and(|tree| {
            let (nodes, taken) = tree.variants(path);
            let mut nodes = nodes.iter().filter_map(|id| tree.node(*id));
            taken == path.len() && nodes.any(|one| one.kind == ModKind::Inline)
        })
    }

    fn is_inside(&self, of: &Absolute) -> bool {
        matches!(self.split(of), Some(Split::Inside))
    }

    /// Whether a `use` of this very file binds the name in the module a glob is over.
    fn binds_here(&self, viewer: &Viewer, of: &Absolute, name: &str) -> bool {
        if self.is_unplaced(of) {
            let kind = self.supplied(viewer, of, name);
            return matches!(kind, NameKind::Unknown | NameKind::Crate);
        }
        let index = self.cx.index;
        index.binds_in_file(viewer, (&of.krate, &of.path), name, self.cx.file)
    }

    /// Where a glob of the scope `at` takes a name from that a `use` of this file binds there.
    fn globbed_here(&self, name: &str, at: usize, excluded: &[(usize, String)]) -> Vec<Absolute> {
        let Some(viewer) = self.viewer(at) else {
            return Vec::new();
        };
        let globs = self.scopes.get(at).map_or_default(|one| &one.globs[..]);
        let over = globs
            .iter()
            .flat_map(|glob| self.globbed(glob, at, excluded));
        over.filter(|of| self.binds_here(&viewer, of, name))
            .map(|mut of| {
                of.path.push(name.to_owned());
                of
            })
            .collect()
    }

    /// The scopes of the modules of this file that a path into it goes down to, each with how many
    /// segments that takes: one for each variant that a `cfg` picks between.
    fn scopes_inside(&self, of: &Absolute) -> Vec<(Open, usize)> {
        let open = self.scopes.iter().filter_map(|one| {
            let module = one.module.as_ref()?;
            of.path.starts_with(module).then_some((one, module.len()))
        });
        let open = open.max_by_key(|(_, taken)| *taken);
        let (nodes, taken) = self
            .cx
            .tree()
            .map_or_default(|tree| tree.variants(&of.path));
        // A module in a body is in no tree, nor is one of a file that no declaration reaches.
        let own = (0..=of.path.len()).rev().find_map(|depth| {
            let path = of.path.get(..depth)?;
            Some((self.inline.get(path)?, depth))
        });
        let below_open = open.map_or(0, |(_, depth)| depth);
        if let Some((found, depth)) = own
            && depth > below_open
            && depth >= taken
        {
            let module = of.path.get(..depth).map(<[String]>::to_vec);
            let placed = found.iter().map(|names| Open {
                names: Rc::clone(names),
                module: module.clone(),
            });
            return placed.map(|scope| (scope, depth)).collect();
        }
        if let Some((scope, depth)) = open
            && (depth >= taken || nodes.is_empty())
        {
            return vec![(scope.clone(), depth)];
        }
        let nodes = nodes
            .iter()
            .filter_map(|node| self.cx.tree()?.node(*node))
            .filter(|node| node.file == self.cx.file);
        nodes
            .map(|node| {
                let scope = Open {
                    names: Rc::clone(&node.names),
                    module: of.path.get(..taken).map(<[String]>::to_vec),
                };
                (scope, taken)
            })
            .collect()
    }

    /// Where a path into this very file leads when a `use` of the file binds the name it lands on:
    /// what that `use` names is all that a rule can be asked about.
    fn behind(&mut self, of: &Absolute, trail: &mut Trail) -> Vec<Class> {
        let mut out = Vec::new();
        for (scope, taken) in self.scopes_inside(of) {
            out.extend(self.through_scope(scope, taken, of, trail));
        }
        out
    }

    /// Where a path of this crate leads by a `use` that a `cfg` puts in the place of a module on it.
    fn beside(&mut self, of: &Absolute, trail: &mut Trail) -> Vec<Class> {
        let mut out = Vec::new();
        for (depth, segment) in of.path.iter().enumerate() {
            let module = Absolute {
                krate: CrateRef::Own,
                path: of.path.get(..depth).unwrap_or_default().to_vec(),
            };
            let scopes = self.scopes_inside(&module).into_iter();
            for (scope, _) in scopes.filter(|(_, taken)| *taken == depth) {
                let is_declared =
                    scope.types.contains_key(segment) || scope.modules.contains_key(segment);
                let above = scope.module.as_deref().unwrap_or_default();
                if is_declared && !self.starting(&scope, above, segment).is_empty() {
                    out.extend(self.through_scope(scope, depth, of, trail));
                }
            }
        }
        out
    }

    /// Where a path leads from the module of this file that its first `taken` segments are.
    fn through_scope(
        &mut self,
        scope: Open,
        taken: usize,
        of: &Absolute,
        trail: &mut Trail,
    ) -> Vec<Class> {
        let below = of.path.get(taken..).unwrap_or_default();
        let Some((first, rest)) = below.split_first() else {
            return Vec::new();
        };
        let names = Rc::clone(&scope.names);
        let name = (Rc::as_ptr(&names), first.clone(), rest.is_empty());
        let step = (Rc::as_ptr(&names), of.clone());
        if trail.open.contains(&name) {
            trail.turns += 1;
            return Vec::new();
        }
        if trail.done.contains(&step) {
            return Vec::new();
        }
        let is_declared = names.types.contains_key(first)
            || names.modules.contains_key(first)
            || rest.is_empty() && names.values.contains(first);
        self.scopes.push(scope);
        let at = self.current();
        let seen = [(at, first.clone())];
        // Only a type or a module can start a longer path.
        let bindings: Vec<&UseBinding> = if rest.is_empty() {
            names.uses.get(first).into_iter().flatten().collect()
        } else {
            let is_value =
                |one: &&UseBinding| self.alias_kind(one, at, &seen, Globs::Last) == NameKind::Value;
            let mut starting = self.starting(&names, &self.module_at(at), first);
            if !self.takes(starting.len()) {
                starting.clear();
            }
            starting.retain(|one| !is_value(one));
            starting
        };
        let classes = if !bindings.is_empty() {
            let bindings = variants(bindings.into_iter());
            self.expanded(&bindings, rest, at, &seen, Globs::Last)
        } else if is_declared || names.uses.contains_key(first) {
            Vec::new()
        } else {
            self.through_globs(below, at, &[]).unwrap_or_default()
        };
        self.scopes.pop();
        let turns = trail.turns;
        trail.open.push(name);
        let classes = self.followed(classes, trail);
        trail.open.pop();
        // One that was cut short may lead further by another way.
        if trail.turns == turns {
            trail.done.push(step);
        }
        classes
    }

    /// Where the name leads that a `use` of this file binds, however many globs bring it in.
    fn bound_through(&mut self, of: &Absolute, seen: &mut Vec<Absolute>) -> Vec<Class> {
        if seen.contains(of) {
            return Vec::new();
        }
        seen.push(of.clone());
        let mut out = Vec::new();
        for (scope, taken) in self.scopes_inside(of) {
            let Some(name) = of.path.get(taken) else {
                continue;
            };
            if scope.uses.contains_key(name) {
                out.extend(self.through_scope(scope, taken, of, &mut Trail::default()));
                continue;
            }
            self.scopes.push(scope);
            let over = self.globbed_here(name, self.current(), &[]);
            self.scopes.pop();
            for one in over {
                out.extend(self.bound_through(&one, seen));
            }
        }
        out
    }

    /// Each path that stays in this file, as what it is through the `use` it lands on.
    fn followed(&mut self, classes: Vec<Class>, trail: &mut Trail) -> Vec<Class> {
        let mut out = Vec::new();
        for class in classes {
            if let Class::Edge(of) = &class
                && of.krate == CrateRef::Own
            {
                out.extend(self.beside(of, trail));
            }
            match class {
                Class::Edge(of) if self.is_inside(&of) => {
                    if trail.open.len() > MAX_EXPANSION {
                        out.push(Class::Limit(format!(
                            "`{}` is a `use` of this file that leads through too many others",
                            of.path.join("::")
                        )));
                    } else {
                        out.extend(self.behind(&of, trail));
                    }
                }
                // A `use` that binds the crate itself leaves nothing open.
                Class::Doubt {
                    crates,
                    bound_at,
                    reason,
                } => {
                    let bound: Vec<Class> = bound_at
                        .iter()
                        .flat_map(|of| self.bound_through(of, &mut Vec::new()))
                        .collect();
                    let is_the_crate = |class: &Class| match class {
                        Class::Edge(of) => of.path.is_empty() && crates.contains(&of.krate),
                        Class::Internal | Class::Doubt { .. } | Class::Limit(_) => false,
                    };
                    if bound.is_empty() || !bound.iter().all(is_the_crate) {
                        out.push(Class::Limit(reason));
                    }
                }
                Class::Edge(_) | Class::Internal | Class::Limit(_) => out.push(class),
            }
        }
        let mut once = Vec::new();
        for class in out {
            if !once.contains(&class) {
                once.push(class);
            }
        }
        once
    }

    /// What a glob in the scope `at` is over.
    fn globbed(&self, glob: &UseBinding, at: usize, excluded: &[(usize, String)]) -> Vec<Absolute> {
        self.classify(&glob.path, glob.absolute, at, excluded, Globs::Off)
            .into_iter()
            .filter_map(|class| self.absolute_of(class, &glob.path, at))
            .collect()
    }

    /// The tree of the crate a path starts at, when the index reads it.
    fn tree_of(&self, krate: &CrateRef) -> Option<&ModTree> {
        match krate {
            CrateRef::Own => self.cx.tree(),
            CrateRef::InRepository(id) => self.cx.index.krate(*id)?.lib().map(|lib| &lib.tree),
            CrateRef::Foreign(_) | CrateRef::Builtin(_) => None,
        }
    }

    /// How many segments of a path its module takes.
    fn depth_of(&self, absolute: &Absolute) -> usize {
        self.tree_of(&absolute.krate)
            .map_or(0, |tree| tree.walk(&absolute.path).1)
    }

    /// The path each binding puts before `rest`, classified; what they agree on, once.
    fn expanded(
        &self,
        bindings: &[&UseBinding],
        rest: &[String],
        at: usize,
        seen: &[(usize, String)],
        globs: Globs,
    ) -> Vec<Class> {
        let mut classes = Vec::new();
        for binding in bindings {
            let path: Vec<String> = binding.path.iter().chain(rest).cloned().collect();
            for class in self.classify(&path, binding.absolute, at, seen, globs) {
                if !classes.contains(&class) {
                    classes.push(class);
                }
            }
        }
        classes
    }

    /// A path whose first segment `use`s in the scope `at` bind, expanded: through every one
    /// when a `cfg` picks between them. Rust looks the first segment of a longer path up among
    /// types, modules and crates alone, so `None` sends the lookup on when every binding is known
    /// to be a function, a const, a static or a macro.
    fn through_alias(
        &self,
        bindings: &[&UseBinding],
        segments: &[String],
        at: usize,
        seen: &[(usize, String)],
        globs: Globs,
    ) -> Option<Vec<Class>> {
        let (first, rest) = segments.split_first()?;
        if !self.takes(bindings.len()) {
            return Some(vec![Class::Limit(format!(
                "`{first}` is bound by too many `use`s"
            ))]);
        }
        // A binding's own path is an import's.
        let globs = if globs == Globs::Off {
            Globs::Off
        } else {
            Globs::Last
        };
        if rest.is_empty() {
            return Some(self.expanded(bindings, rest, at, seen, globs));
        }
        let kinds: Vec<(&UseBinding, NameKind)> = bindings
            .iter()
            .map(|one| (*one, self.alias_kind(one, at, seen, globs)))
            .collect();
        let of = |kind: NameKind| {
            kinds
                .iter()
                .filter(move |(_, one)| *one == kind)
                .map(|(binding, _)| *binding)
        };
        if of(NameKind::Type).next().is_some() {
            // Beside a type, only a `cfg` variant can be another.
            let types = of(NameKind::Type).chain(of(NameKind::Unknown).filter(|one| one.gated));
            return Some(self.expanded(&variants(types), rest, at, seen, globs));
        }
        let classes = self.expanded(&variants(of(NameKind::Unknown)), rest, at, seen, globs);
        if classes.is_empty() {
            return None;
        }
        // Nothing in the prelude competes with the alias. Nor does `alloc`, which rustc puts
        // there only by an `extern crate`, itself a binding in scope.
        let mut crates = self.cx.prelude(first);
        crates.retain(|krate| !matches!(krate, CrateRef::Builtin(name) if name == "alloc"));
        if crates.is_empty() {
            return Some(classes);
        }
        let classes = classes
            .into_iter()
            .map(|class| match class {
                Class::Edge(absolute) if crates.contains(&absolute.krate) => Class::Edge(Absolute {
                    krate: absolute.krate,
                    path: rest.to_vec(),
                }),
                Class::Internal | Class::Edge(_) | Class::Doubt { .. } | Class::Limit(_) => Class::Limit(format!(
                    "`{}` starts with `{first}`, which is either the name a `use` binds here or the crate `{first}`: the pack cannot see whether the `use` binds a type or module, or only a function, const, static or macro",
                    segments.join("::")
                )),
            })
            .collect();
        Some(classes)
    }

    /// Where a classified path of the scope `at` leads in the index, which holds a name of this
    /// very file under the module it is in.
    fn absolute_of(&self, class: Class, written: &[String], at: usize) -> Option<Absolute> {
        match class {
            Class::Edge(absolute) => Some(absolute),
            Class::Internal => {
                let mut path = self.module_at(at);
                path.extend(written.iter().cloned());
                Some(Absolute {
                    krate: CrateRef::Own,
                    path,
                })
            }
            Class::Doubt { .. } | Class::Limit(_) => None,
        }
    }

    /// The namespace of what a `use` in the scope `at` binds.
    fn alias_kind(
        &self,
        binding: &UseBinding,
        at: usize,
        seen: &[(usize, String)],
        globs: Globs,
    ) -> NameKind {
        let viewer = self.viewer(at);
        let name_kind = |of: &Absolute| match &viewer {
            Some(viewer) => self.cx.index.name_kind(viewer, &of.krate, &of.path),
            None => shipped_kind(&of.krate, &of.path),
        };
        let kind = self
            .classify(&binding.path, binding.absolute, at, seen, globs)
            .into_iter()
            .filter_map(|class| self.absolute_of(class, &binding.path, at))
            .map(|of| match name_kind(&of) {
                NameKind::Crate => NameKind::Type,
                kind
                @ (NameKind::Absent | NameKind::Value | NameKind::Unknown | NameKind::Type) => kind,
            })
            .max();
        match kind {
            // It binds something, which a macro may have written.
            None | Some(NameKind::Absent) => NameKind::Unknown,
            Some(NameKind::Value) if self.may_be_shipped(binding, at) => NameKind::Unknown,
            Some(kind) => kind,
        }
    }

    /// Whether a `use` of a function by one segment, in the scope `at`, names one of the compiler's crates beside it: the
    /// `use alloc as a;` of a file that has the function `alloc` too.
    fn may_be_shipped(&self, binding: &UseBinding, at: usize) -> bool {
        let scopes = self.scopes.get(..=at).unwrap_or_default();
        let module = scopes.iter().rposition(|one| one.module.is_some());
        let scopes = scopes.get(module.unwrap_or_default()..).unwrap_or_default();
        let scopes: Vec<&Scope> = scopes.iter().map(|one| &**one).collect();
        let names = renamed(binding, &scopes);
        names
            .iter()
            .flat_map(|name| self.cx.prelude(name))
            .any(|krate| matches!(krate, CrateRef::Builtin(_)))
    }

    /// Splits a crate-absolute path where its module ends: the specifier, and the rest.
    fn split(&self, absolute: &Absolute) -> Option<Split> {
        let head = match &absolute.krate {
            CrateRef::Own => {
                let place = self.cx.place.as_ref()?;
                if place.node.is_none() && absolute.path.starts_with(&place.module_path) {
                    return Some(Split::Inside);
                }
                "crate".to_owned()
            }
            CrateRef::InRepository(id) => {
                let krate = self.cx.index.krate(*id)?;
                krate
                    .lib_name
                    .clone()
                    .unwrap_or_else(|| krate.package.replace('-', "_"))
            }
            CrateRef::Foreign(package) => package.replace('-', "_"),
            CrateRef::Builtin(name) => name.clone(),
        };
        let tree = self.tree_of(&absolute.krate);
        let (node, taken) = tree.map_or((0, 0), |tree| tree.walk(&absolute.path));
        if let Some(found) = tree.and_then(|tree| tree.node(node)) {
            if found.kind == ModKind::Missing {
                return Some(Split::Missing(found.name.clone()));
            }
            if found.file == self.cx.file {
                return Some(Split::Inside);
            }
        }
        let module = absolute.path.get(..taken).unwrap_or_default();
        let rest = absolute.path.get(taken..).unwrap_or_default().to_vec();
        let depth = tree.map_or(0, |tree| tree.inline_depth(node));
        let inline = module.get(module.len().saturating_sub(depth)..);
        let inline = inline.unwrap_or_default().to_vec();
        let specifier = std::iter::once(head)
            .chain(module.iter().cloned())
            .collect::<Vec<_>>()
            .join("::");
        Some(Split::At {
            specifier,
            inline,
            rest,
        })
    }

    /// Records the edge a classified path makes. `bound` is the name a `use` leaf binds, set
    /// as `local` only when the rest is one segment or none; `glob` marks a glob leaf.
    fn record(
        &mut self,
        classes: Vec<Class>,
        written: &[String],
        bound: Option<&str>,
        glob: bool,
        position: Position,
    ) {
        let mut reasons: Vec<String> = Vec::new();
        for class in self.followed(classes, &mut Trail::default()) {
            let absolute = match class {
                Class::Internal => continue,
                Class::Limit(reason) | Class::Doubt { reason, .. } => {
                    reasons.push(reason);
                    continue;
                }
                Class::Edge(absolute) => absolute,
            };
            match self.split(&absolute) {
                None | Some(Split::Inside) => {}
                Some(Split::Missing(module)) => reasons.push(format!(
                    "`{}` goes through `mod {module};`, which has no file",
                    written.join("::")
                )),
                Some(Split::At {
                    specifier,
                    inline,
                    rest,
                }) => {
                    let whole: Vec<String> = inline.iter().chain(&rest).cloned().collect();
                    let path = Some(whole.join("::"));
                    let binding = match rest.first() {
                        None => Binding {
                            symbol: "*".to_owned(),
                            kind: BindingKind::Namespace,
                            local: if glob {
                                None
                            } else {
                                bound.map(ToOwned::to_owned)
                            },
                            path: path.filter(|_| !whole.is_empty()),
                            glob,
                            declares: false,
                        },
                        Some(symbol) => Binding {
                            symbol: symbol.clone(),
                            kind: BindingKind::Named,
                            local: if glob || rest.len() > 1 {
                                None
                            } else {
                                bound.map(ToOwned::to_owned)
                            },
                            path: path.filter(|_| whole.len() > 1),
                            glob,
                            declares: false,
                        },
                    };
                    let edge = ReadEdge {
                        specifier,
                        binding: Some(binding),
                        position,
                    };
                    if self.out.edges.last() != Some(&edge) {
                        self.out.edges.push(edge);
                    }
                }
            }
        }
        reasons.dedup();
        for reason in reasons {
            self.lost_path(reason, position);
        }
    }

    /// A path read in a body, a type, a pattern or an attribute: two segments or more.
    fn read_path(&mut self, path: &Path) {
        if self.in_test || (path.segments.len() < 2 && path.leading_colon.is_none()) {
            return;
        }
        let segments = segments_of(path);
        let classes = self.classify(
            &segments,
            path.leading_colon.is_some(),
            self.current(),
            &[],
            Globs::First,
        );
        self.record_path(path, &segments, classes);
    }

    fn record_path(&mut self, path: &Path, segments: &[String], classes: Vec<Class>) {
        let position = path
            .segments
            .first()
            .map_or(Position::START, |one| self.position_of(one.ident.span()));
        self.record(classes, segments, None, false, position);
    }

    fn read_attribute_paths(&mut self, attr: &Attribute) {
        let start = attr.pound_token.span.start();
        for path in &paths_of(attr) {
            let segments = segments_of(path);
            let own = self.own.as_ref().filter(|own| start <= own.last);
            match self.past_its_item(own.map(|own| &own.names), &segments) {
                Some(class) if !self.in_test => self.record_path(path, &segments, vec![class]),
                Some(_) | None => self.read_path(path),
            }
        }
    }

    /// A path of an attribute that starts at the name of a crate which only a generic parameter has too, or the
    /// item that the attribute is on, whose bindings are `own`. rustc looks past both, or refuses the code.
    /// Where anything else may give the name, the path is read as any other, and this is `None`.
    fn past_its_item(&self, own: Option<&Scope>, segments: &[String]) -> Option<Class> {
        let (first, rest) = segments.split_first()?;
        let bindings = |scope: &Scope| {
            scope.uses.get(first).map_or(0, Vec::len)
                + scope.types.get(first).map_or(0, Vec::len)
                + scope.modules.get(first).map_or(0, Vec::len)
        };
        // An `extern crate` of the crate root gives every module the name it binds.
        let renamed = |scope: &Scope| {
            let crates = scope.extern_crates.get(first).into_iter().flatten();
            crates.filter(|one| *one != first).count()
        };
        let cx = self.cx;
        let of_item = own.map_or(0, bindings);
        let is_hidden = of_item > 0 || self.generics.iter().flatten().any(|one| one == first);
        let module = self.scopes.iter().rposition(|one| one.module.is_some())?;
        let open = self.scopes.get(module..)?;
        let of_all: usize = open.iter().map(|one| bindings(one)).sum();
        let root = cx.tree().and_then(|tree| tree.node(0));
        let is_root =
            self.scopes.len() == 1 && cx.place.as_ref().is_some_and(|one| one.node == Some(0));
        let of_root = own.filter(|_| is_root).map_or(0, renamed);
        // `alloc` is a crate only by an `extern crate`, and an optional one only with its feature.
        let mut dependencies = cx.index.krate(cx.krate?)?.dependencies.iter();
        if !is_hidden
            || of_all != of_item
            || open.iter().any(|one| !one.globs.is_empty())
            || root.map_or(0, |root| renamed(&root.names)) != of_root
            || first == "alloc"
            || dependencies.any(|one| one.optional && one.name == *first)
        {
            return None;
        }
        let krate = cx
            .index
            .declared_crate(cx.krate, cx.kind, cx.test(), first)?;
        let path = rest.to_vec();
        Some(Class::Edge(Absolute { krate, path }))
    }

    /// The calls among the tokens of a macro, and the paths that start at a crate this file can name, or at a name that a `use`
    /// binds. What cannot be told for sure is none, and stays under the limit of the body.
    /// Of its calls a bare name is none, since in the macro's own syntax it need not be one.
    fn read_tokens(&mut self, paths: &Paths) {
        for one in &paths.calls {
            let bang = if one.kind == SiteKind::Macro { "!" } else { "" };
            let name = format!("{}{bang}", name_of(&one.name));
            let in_test = self.in_test || one.test;
            let before = std::mem::replace(&mut self.in_test, in_test);
            self.call(name, one.kind, one.name.span());
            self.in_test = before;
        }
        if self.in_test {
            return;
        }
        let groups = &paths.groups;
        let globs = BodyGlobs::of(paths);
        let mut scopes: HashMap<GroupId, Open> = HashMap::new();
        let here = self.scopes.len();
        for one in &paths.found {
            let Some(start) = self.start(one, groups, &globs) else {
                continue;
            };
            let root = groups.root(one.group);
            for at in start.scopes {
                let scope = scopes.entry(at).or_insert_with(|| Open {
                    names: Rc::new(Scope {
                        uses: groups.names(at).map_or_default(|names| names.uses.clone()),
                        globs: globs.of_group.get(&at).cloned().unwrap_or_default(),
                        ..Scope::default()
                    }),
                    module: (at == root)
                        .then(|| self.module_within(groups.within(at)))
                        .flatten(),
                });
                self.scopes.push(scope.clone());
            }
            self.uses_left.set(start.is_bound.then_some(MAX_USES + 1));
            if !self.may_be_globbed(one, start.rivals, start.is_bound) {
                self.read_found(one, start.is_bound);
            }
            self.uses_left.set(None);
            self.scopes.truncate(here);
        }
    }

    /// Where a path of a macro's tokens is to be looked up, if it is sure what its first name is: the crate of this
    /// file, another by its name, or what a `use` or an `extern crate` binds.
    fn start(&self, one: &Found, groups: &Groups, globs: &BodyGlobs) -> Option<Start> {
        let first = one.path.first()?;
        let root = groups.root(one.group);
        let is_own = matches!(first.as_str(), "crate" | "self" | "super");
        let is_a_crate = !self.cx.prelude(first).is_empty();
        if is_own || one.absolute {
            return (is_own || is_a_crate).then(|| Start {
                scopes: vec![root],
                rivals: Vec::new(),
                is_bound: false,
            });
        }
        let globs = globs.of_module.get(&root).map_or(&[][..], Vec::as_slice);
        if globs.len() > MAX_GLOBS || groups.is_declared(one.group, first) {
            return None;
        }
        let around = groups.around(one.group);
        let (bound_at, is_a_parameter) = around
            .as_ref()
            .map_or((None, false), |around| binding_group(one, groups, around));
        let is_bound = bound_at.is_some() || !is_a_crate;
        if bound_at.is_none() {
            let may_be_of_the_file =
                around.is_some() && !is_a_parameter && groups.within(one.group).is_empty();
            let is_known = is_a_crate || may_be_of_the_file && self.is_bound_by_a_use(first);
            if groups.is_taken(one.group, first) || !is_known {
                return None;
            }
        }
        let scopes = around.unwrap_or_else(|| vec![root]);
        // A glob beside a `use` or around it does not take the name. Any other may.
        let bound = bound_at.and_then(|at| scopes.get(at).copied());
        let sure = bound_at.map_or(&[][..], |at| scopes.get(..=at).unwrap_or_default());
        let is_rival = |at: &HashSet<GroupId>| at.iter().any(|group| !sure.contains(group));
        // The index knows nothing of what the body itself has in a module.
        if globs.iter().any(|(_, at)| is_rival(at)) && groups.is_named_beside(first, bound) {
            return None;
        }
        // A crate's name is one that a glob in scope gives first.
        let is_out_of_scope =
            |at: &HashSet<GroupId>| !scopes.iter().any(|group| at.contains(group));
        let rivals = globs.iter().filter(|(_, at)| {
            if is_bound {
                is_rival(at)
            } else {
                one.leaf.is_none() && is_out_of_scope(at)
            }
        });
        Some(Start {
            rivals: rivals.map(|(glob, _)| glob.clone()).collect(),
            scopes,
            is_bound,
        })
    }

    /// Whether one of these globs gives the first name of a path as well, from the present scope.
    fn may_be_globbed(&mut self, one: &Found, globs: Vec<UseBinding>, is_bound: bool) -> bool {
        let Some(first) = one.path.first().filter(|_| !globs.is_empty()) else {
            return false;
        };
        self.scopes.push(Open {
            names: Rc::new(Scope {
                globs,
                ..Scope::default()
            }),
            module: None,
        });
        let at = self.current();
        let is_given = self.through_globs(&one.path, at, &[]).is_some()
            || is_bound && !self.globbed_here(first, at, &[]).is_empty();
        self.scopes.pop();
        is_given
    }

    /// Counts the `use`s that a path in a macro is looked up by. Whether there is room for these.
    fn takes(&self, uses: usize) -> bool {
        let left = self.uses_left.get().map(|left| left.saturating_sub(uses));
        self.uses_left.set(left);
        left != Some(0)
    }

    /// Whether the nearest in scope that has this name is a `use` or an `extern crate`.
    fn is_bound_by_a_use(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            if scope.starting(name).next().is_some() {
                return true;
            }
            let is_declared = scope.types.contains_key(name) || scope.modules.contains_key(name);
            if is_declared || scope.module.is_some() {
                return false;
            }
        }
        false
    }

    /// The path of the module that a macro's tokens open inside others, from the present scope.
    fn module_within(&self, names: &[String]) -> Option<Vec<String>> {
        if names.is_empty() {
            return None;
        }
        let at = self.current();
        let mut path = self.module_at(at);
        if self.scopes.get(at).is_some_and(|one| one.module.is_none()) {
            path.push(block_segment(at));
        }
        path.extend(names.iter().cloned());
        Some(path)
    }

    /// One that starts at a bound name is left alone where it leads to a module that is not followed: the `use` may
    /// well be resolved, and no run is to fail by what only a macro says.
    fn read_found(&mut self, one: &Found, is_bound: bool) {
        let here = self.current();
        let (bound, glob) = one
            .leaf
            .as_ref()
            .map_or((None, false), |leaf| (leaf.bound.as_deref(), leaf.glob));
        let excluded: Vec<(usize, String)> = bound
            .iter()
            .map(|name| (here, (*name).to_owned()))
            .collect();
        let globs = match &one.leaf {
            None => Globs::First,
            Some(leaf) if leaf.glob => Globs::Off,
            Some(_) => Globs::Last,
        };
        // More follows what is not written out, so what it starts at is no function.
        let mut path = one.path.clone();
        path.extend(one.open.then(|| UNWRITTEN.to_owned()));
        let mut classes = match path.as_slice() {
            [name] if one.is_declared => vec![self.declared(name)],
            path => self.classify(path, one.absolute, here, &excluded, globs),
        };
        // It comes beside the edge into the crate, which ordinary code has too.
        classes.retain(|class| !matches!(class, Class::Doubt { .. }));
        let mut classes = self.followed(classes, &mut Trail::default());
        for class in &mut classes {
            if let Class::Edge(of) = class {
                of.path.pop_if(|last| last == UNWRITTEN);
            }
        }
        let is_sure = classes.iter().all(|class| match class {
            Class::Internal => true,
            Class::Edge(of) if is_bound && self.is_not_followed(of) => false,
            Class::Edge(of) => match self.split(of) {
                Some(Split::Missing(_)) => false,
                // What is not written out may be in the file of a module below.
                Some(Split::At { rest, .. }) if one.open && rest.is_empty() => {
                    of.krate != CrateRef::Own || !self.has_files_below(of)
                }
                Some(Split::At { .. } | Split::Inside) | None => true,
            },
            Class::Doubt { .. } | Class::Limit(_) => false,
        });
        if is_sure && self.uses_left.get() != Some(0) {
            self.record(classes, &one.path, bound, glob, one.position);
        }
    }

    /// Whether a path goes through a module that names its file with `#[path]`.
    fn is_not_followed(&self, of: &Absolute) -> bool {
        let tree = self.tree_of(&of.krate);
        let node = tree.and_then(|tree| tree.node(tree.walk(&of.path).0));
        node.is_some_and(|one| one.kind == ModKind::PathAttribute)
    }

    /// The crate that `extern crate` finds by a name, whatever another one renames to it.
    fn declared(&self, name: &str) -> Class {
        let cx = self.cx;
        let declared = cx.index.declared_crate(cx.krate, cx.kind, cx.test(), name);
        declared.map_or_else(
            || {
                Class::Limit(format!(
                    "`extern crate {name}` names no crate this target depends on"
                ))
            },
            |krate| {
                Class::Edge(Absolute {
                    krate,
                    path: Vec::new(),
                })
            },
        )
    }

    /// Whether a module of this path, of this crate, declares one that is not in its own file.
    fn has_files_below(&self, of: &Absolute) -> bool {
        let Some(tree) = self.tree_of(&of.krate) else {
            return false;
        };
        let start = tree.walk(&of.path).0;
        if let Some(known) = self.files_below.borrow().get(&start) {
            return *known;
        }
        let mut open = vec![start];
        let mut found = false;
        while let Some(at) = open.pop()
            && !found
        {
            let below = tree.node(at).into_iter();
            for id in below.flat_map(|one| one.children.values().flatten()) {
                let node = tree.node(*id);
                found |= node.is_some_and(|one| one.kind != ModKind::Inline);
                open.push(*id);
            }
        }
        self.files_below.borrow_mut().insert(start, found);
        found
    }

    /// Limits for the attributes whose expansion is a procedural macro's output. An unknown
    /// attribute beside a derive the compiler does not expand is taken to be that derive's
    /// helper, already covered by the derive's own limit.
    fn procedural_limits(&mut self, attrs: &[Attribute]) {
        if self.in_test {
            return;
        }
        let mut derived = false;
        let mut unknown = Vec::new();
        let mut metas = Vec::new();
        for attr in attrs {
            let read = applied(attr);
            if read.test_only {
                let reason = "what `#[cfg_attr(test, …)]` applies is not read";
                let position = self.position_of(syn::spanned::Spanned::span(attr.path()));
                self.limit(reason.to_owned(), position);
            }
            metas.extend(read.metas);
        }
        for meta in &metas {
            let path = meta.path();
            let segments = segments_of(path);
            let position = path
                .segments
                .first()
                .map_or(Position::START, |one| self.position_of(one.ident.span()));
            match segments.as_slice() {
                [name] if name == "derive" => {
                    for derive in derives_of(meta) {
                        let names = segments_of(&derive);
                        let last = names.last().cloned().unwrap_or_default();
                        let builtin = BUILTIN_DERIVES.contains(&last.as_str())
                            && (names.len() == 1
                                || names
                                    .first()
                                    .is_some_and(|first| first == "std" || first == "core"));
                        if !builtin {
                            derived = true;
                            self.limit(
                                format!(
                                    "the derive `{}` is a procedural macro, and its output is not in the source",
                                    names.join("::")
                                ),
                                position,
                            );
                        }
                    }
                }
                [name] if BUILTIN_ATTRIBUTES.contains(&name.as_str()) => {}
                [first, ..] if TOOL_PRELUDE.contains(&first.as_str()) => {}
                _ => unknown.push((segments.join("::"), position)),
            }
        }
        for (name, position) in unknown {
            let helper = derived && !name.contains("::");
            if !helper {
                self.limit(
                    format!(
                        "the attribute `#[{name}]` is a procedural macro, and its output is not in the source"
                    ),
                    position,
                );
            }
        }
    }

    fn with_generics(&mut self, generics: &Generics, body: impl FnOnce(&mut Self)) {
        self.generics.push(generic_names(generics));
        body(self);
        self.generics.pop();
    }

    /// A declared name, which its own attributes may put in test code.
    fn member(
        &mut self,
        attrs: &[Attribute],
        ident: &syn::Ident,
        kind: SiteKind,
        in_: &str,
        declares: DeclarationKind,
    ) {
        let site = Site {
            subject: MemberSubject::Members,
            name: name_of(ident),
            in_: Some(in_.to_owned()),
            declares: Some(declares),
            kind: Some(kind),
            test: self.in_test || is_cfg_test(attrs),
        };
        self.site(site, ident.span().start());
    }

    fn call(&mut self, name: String, kind: SiteKind, span: proc_macro2::Span) {
        let site = Site {
            subject: MemberSubject::Calls,
            name,
            in_: None,
            declares: None,
            kind: Some(kind),
            test: self.in_test,
        };
        self.site(site, span.start());
    }

    /// A path that is not the callee of a call. A bare name is nearly always a local variable, so it is none.
    fn value(&mut self, path: &syn::ExprPath) {
        if !self.in_pattern
            && !is_bare(path)
            && let Some(last) = path.path.segments.last()
        {
            self.call(name_of(&last.ident), SiteKind::Value, last.ident.span());
        }
    }

    fn within_pattern(&mut self, visit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.in_pattern, true);
        visit(self);
        self.in_pattern = before;
    }

    fn word(
        &mut self,
        subject: MemberSubject,
        name: &str,
        kind: Option<SiteKind>,
        test: bool,
        start: proc_macro2::LineColumn,
    ) {
        let site = Site {
            subject,
            name: name.to_owned(),
            in_: None,
            declares: None,
            kind,
            test: self.in_test || test,
        };
        self.site(site, start);
    }

    /// A keyword of the syntax tree. In a macro's arguments none is read so: `unsafe` is read there as
    /// tokens, whether or not they parse, and `async` is not.
    fn keyword(&mut self, name: &str, kind: Option<SiteKind>, span: Option<proc_macro2::Span>) {
        if let Some(span) = span
            && !self.in_macro
        {
            self.word(MemberSubject::Keywords, name, kind, false, span.start());
        }
    }

    /// Each `unsafe` among tokens that are no syntax tree.
    fn unsafe_tokens(&mut self, tokens: &proc_macro2::TokenStream, kind: Option<SiteKind>) {
        let mut found = Vec::new();
        unsafe_among(tokens, &mut found);
        for span in found {
            self.keyword("unsafe", kind, Some(span));
        }
    }

    /// Each predicate of a `cfg`. In a macro's arguments they are read as tokens, once, whether or not they
    /// parse.
    fn predicates(&mut self, found: Named) {
        if self.in_macro {
            return;
        }
        if let Some(start) = found.unread {
            let position = self.lines.position(start);
            self.limit(UNREAD_ARM.to_owned(), position);
        }
        for one in found.predicates {
            let subject = MemberSubject::Cfg;
            self.word(subject, &one.name, Some(one.kind), one.test, one.start);
        }
    }

    /// An attribute as names and words: the paths in it are edges, which `visit_attribute` reads.
    fn attribute(&mut self, attr: &Attribute) {
        let kind = match attr.style {
            syn::AttrStyle::Inner(_) => SiteKind::Inner,
            syn::AttrStyle::Outer => SiteKind::Outer,
        };
        let applies = Applies::of(&attr.meta);
        self.applied_names(&applies, kind);
        if !self.in_macro {
            for (start, test) in applies.unsafes {
                let kind = Some(SiteKind::Attribute);
                self.word(MemberSubject::Keywords, "unsafe", kind, test, start);
            }
        }
        if applies.unread {
            let position = self.position_of(syn::spanned::Spanned::span(attr.path()));
            self.limit(UNREAD_ATTRIBUTE.to_owned(), position);
        }
        self.predicates(cfgs::in_attribute(&attr.meta));
        if self.reads_strings() {
            let held = strings_of(&attr.meta);
            for (strings, test) in [(&held.strings, false), (&held.of_test, true)] {
                for one in strings {
                    self.string(one, held.kind, Some(&held.attribute), test);
                }
            }
        }
    }

    /// Whether a string met here is to be taken. Those in a macro's arguments are, once, as tokens.
    fn reads_strings(&self) -> bool {
        self.literals == Literals::Read && !self.in_macro
    }

    fn string(&mut self, literal: &LitStr, kind: SiteKind, in_: Option<&str>, test: bool) {
        let span = literal.span();
        let site = Site {
            subject: MemberSubject::Literals,
            name: literal.value(),
            in_: in_.map(ToOwned::to_owned),
            declares: None,
            kind: Some(kind),
            test: self.in_test || test,
        };
        self.out.sites.push(ReadSite {
            site,
            position: self.position_of(span),
            end: Some(self.lines.position(span.end())),
        });
    }

    /// Each string among tokens that are no syntax tree, or are a macro's.
    fn string_tokens(&mut self, tokens: &proc_macro2::TokenStream) {
        if !self.reads_strings() {
            return;
        }
        let mut found = Vec::new();
        strings_among(tokens, &mut found);
        for one in &found {
            self.string(one, SiteKind::Code, None, false);
        }
    }

    fn applied_names(&mut self, applies: &Applies, kind: SiteKind) {
        for one in &applies.attributes {
            let subject = MemberSubject::Attributes;
            self.word(subject, &one.name, Some(kind), one.test, one.span.start());
        }
    }

    /// Each attribute and each `mod` among tokens that are no syntax tree. Their `unsafe`s are among the tokens' own.
    fn written_tokens(&mut self, tokens: &proc_macro2::TokenStream) {
        self.written_attributes(tokens);
        let mut modules = Modules::default();
        modules.among(tokens, false);
        self.modules(modules);
    }

    fn written_attributes(&mut self, tokens: &proc_macro2::TokenStream) {
        let mut found = Vec::new();
        attributes_among(tokens, &mut found);
        for (kind, applies) in found {
            self.applied_names(&applies, kind);
        }
    }

    fn modules(&mut self, modules: Modules) {
        for one in modules.found {
            let subject = MemberSubject::Modules;
            self.word(
                subject,
                &one.name,
                Some(one.kind),
                one.test,
                one.span.start(),
            );
        }
    }

    /// The keyword and the attributes of a `mod`, and the module it declares.
    fn module_words(&mut self, module: &syn::ItemMod) {
        for attr in &module.attrs {
            self.visit_attribute(attr);
        }
        self.keyword("unsafe", None, module.unsafety.map(|one| one.span));
        let kind = match module.content {
            None => SiteKind::File,
            Some(_) => SiteKind::Inline,
        };
        let (subject, span) = (MemberSubject::Modules, module.ident.span());
        self.word(
            subject,
            &name_of(&module.ident),
            Some(kind),
            false,
            span.start(),
        );
    }

    /// A name in test code is kept apart, and so is a value, a keyword, an attribute or a predicate, so that what
    /// counts `member_sites` counts as it did.
    fn site(&mut self, site: Site, start: proc_macro2::LineColumn) {
        let position = self.lines.position(start);
        let is_a_word = match site.subject {
            MemberSubject::Keywords
            | MemberSubject::Attributes
            | MemberSubject::Cfg
            | MemberSubject::Modules
            | MemberSubject::Implementations
            | MemberSubject::MacroNames
            | MemberSubject::Literals => true,
            MemberSubject::Members | MemberSubject::Calls => false,
        };
        if site.test || is_a_word || site.kind == Some(SiteKind::Value) {
            self.out.sites.push(ReadSite {
                site,
                position,
                end: None,
            });
            return;
        }
        self.out.member_sites.push(ReadMemberSite {
            site: MemberSite {
                file: self.cx.file.to_owned(),
                subject: site.subject,
                name: site.name,
                in_: site.in_,
                declares: site.declares,
                kind: site.kind,
            },
            position,
        });
    }

    /// An out-of-line `mod x;`: the edge parent to child, `self::x` from here, when the tree
    /// holds the child. One it does not (no file, or a declaring file the tree does not reach) is
    /// a limit; only a `#[path]` one is an edge the resolver refuses.
    fn module_edge(&mut self, module: &syn::ItemMod) {
        if self.in_test {
            return;
        }
        let position = self.position_of(module.ident.span());
        let name = name_of(&module.ident);
        let has_path = has_path_attribute(&module.attrs);
        let in_a_block = self
            .scopes
            .get(self.current())
            .is_some_and(|one| one.module.is_none());
        // rustc takes none there but one with a `#[path]`, and only the macro knows where it puts this.
        if self.in_macro && in_a_block && (!has_path || self.is_declared_at(position)) {
            return;
        }
        if self.cx.place.is_none() {
            self.lost_path(
                format!("`mod {name};` cannot be placed: this file is under no target root"),
                position,
            );
            return;
        }
        let mut path = self.module_at(self.current());
        path.retain(|one| !is_block_segment(one));
        path.push(name.clone());
        if !has_path && !self.has_file(&path) {
            // The index says so itself when it looked for the file and found none.
            let mut said = self.out.limits.iter_mut();
            if let Some(said) = said.find(|one| one.position == position) {
                said.lost_path = true;
            } else {
                self.lost_path(
                    format!("`mod {name};` is not in the module tree the workspace index reads"),
                    position,
                );
            }
            return;
        }
        self.declaring_edge(name, path, position);
    }

    fn is_declared_at(&self, position: Position) -> bool {
        self.out.edges.iter().any(|one| one.position == position)
    }

    /// Whether the tree holds a module at this path, and not in the file of its parent.
    fn has_file(&self, path: &[String]) -> bool {
        self.cx.tree().is_some_and(|tree| {
            let (node, taken) = tree.walk(path);
            taken == path.len()
                && tree
                    .node(node)
                    .is_some_and(|found| !matches!(found.kind, ModKind::Inline | ModKind::Missing))
        })
    }

    /// The modules that a macro call among the items declares. One that the tree does not hold is none, since only the
    /// macro knows what it is. One by a `#[path]` is an import that does not resolve, as in code.
    fn declared_modules(&mut self, item: &syn::ItemMacro) {
        let here = self.scopes.get(self.current());
        let Some(path) = here.and_then(|one| one.module.clone()) else {
            return;
        };
        if path.iter().any(|one| is_block_segment(one)) {
            return;
        }
        self.declared_edges(declared_by(item), &path);
    }

    fn declared_edges(&mut self, modules: Vec<Declared>, above: &[String]) {
        for one in modules {
            let mut path = above.to_vec();
            path.push(one.name.clone());
            if let Some(held) = one.inline {
                self.declared_edges(held, &path);
            } else if one.path_attribute && self.cx.place.is_some() || self.has_file(&path) {
                self.declaring_edge(one.name, path, self.position_of(one.span));
            }
        }
    }

    /// The scope of a module at a path, with the modules that macros declare in it.
    fn scope_at(&self, items: &[Item], path: &[String]) -> Scope {
        let mut scope = scope_of(items.iter(), &self.lines);
        for item in items {
            if let Item::Macro(item) = item {
                for one in declared_by(item) {
                    let mut path = path.to_vec();
                    path.push(one.name.clone());
                    let is_inline = one.inline.is_some();
                    let is_held = if is_inline {
                        // As in code, none under test is in scope that has no file of its own.
                        !one.test && self.is_inline(&path)
                    } else {
                        self.has_file(&path)
                    };
                    if is_held {
                        scope.declare_by_macro(&one.name, one.reach, is_inline);
                    }
                }
            }
        }
        scope
    }

    fn declaring_edge(&mut self, name: String, path: Vec<String>, position: Position) {
        let specifier = std::iter::once("crate".to_owned())
            .chain(path)
            .collect::<Vec<_>>()
            .join("::");
        self.out.edges.push(ReadEdge {
            specifier,
            binding: Some(Binding {
                symbol: "*".to_owned(),
                kind: BindingKind::Namespace,
                local: Some(name),
                path: None,
                glob: false,
                declares: true,
            }),
            position,
        });
    }

    /// The out-of-line modules an inline test module declares, however deep: the one thing read
    /// there, so that their files are not orphans.
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
    )]
    fn test_modules(&mut self, module: &syn::ItemMod) {
        let Some((_, items)) = &module.content else {
            self.module_edge(module);
            return;
        };
        let mut path = self.module_at(self.current());
        path.push(name_of(&module.ident));
        self.scopes.push(Open {
            names: Rc::default(),
            module: Some(path),
        });
        for item in items {
            match item {
                Item::Mod(inner) => self.test_modules(inner),
                Item::Macro(inner) => self.declared_modules(inner),
                _ => {}
            }
        }
        self.scopes.pop();
    }

    /// Visits a node inside an item, which these attributes may put under `#[cfg(test)]`: `reason`
    /// is then recorded, and only names are read.
    fn gated(
        &mut self,
        attrs: &[Attribute],
        node: &impl syn::spanned::Spanned,
        reason: &str,
        visit: impl FnOnce(&mut Self),
    ) {
        if self.in_test || !is_cfg_test(attrs) {
            visit(self);
            return;
        }
        let position = self.position_of(node.span());
        self.limit(reason.to_owned(), position);
        self.within_test(visit);
    }

    fn within_test(&mut self, visit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.in_test, true);
        visit(self);
        self.in_test = before;
    }
}

/// Whether an expression is one name, with nothing that qualifies it.
fn is_bare(path: &syn::ExprPath) -> bool {
    path.qself.is_none() && path.path.leading_colon.is_none() && path.path.segments.len() == 1
}

/// The paths of an attribute that may be edges, of two segments or from `::`: its own, and those a `derive`
/// lists, through any `cfg_attr`.
fn paths_of(attr: &Attribute) -> Vec<Path> {
    let mut out = Vec::new();
    for meta in applied(attr).metas {
        if meta.path().is_ident("derive") {
            out.extend(derives_of(&meta));
        } else {
            out.push(meta.path().clone());
        }
    }
    out.retain(|one| one.segments.len() > 1 || one.leading_colon.is_some());
    out
}

/// The paths a `derive(…)` lists.
fn derives_of(meta: &Meta) -> Vec<Path> {
    meta.require_list()
        .and_then(|list| list.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated))
        .map_or_default(|paths| paths.into_iter().collect())
}

impl<'ast> Visit<'ast> for Reader<'_, '_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if let Item::Macro(one) = item
            && !self.in_test
        {
            self.declared_modules(one);
        }
        if !self.in_test && is_cfg_test(&item_attrs(item)) {
            if let Item::Mod(module) = item
                && module.content.is_none()
            {
                self.module_edge(module);
                self.within_test(|me| me.module_words(module));
                return;
            }
            let position = self.position_of(syn::spanned::Spanned::span(item));
            self.limit(TEST_ITEM.to_owned(), position);
            if let Item::Mod(module) = item {
                self.test_modules(module);
            }
            self.within_test(|me| visit::visit_item(me, item));
            return;
        }
        let attrs = item_attrs(item);
        self.procedural_limits(&attrs);
        let is_asked = !self.in_test && attrs.iter().any(|one| !paths_of(one).is_empty());
        self.own = attrs.last().filter(|_| is_asked).map(|last| Own {
            names: scope_of(std::iter::once(item), &self.lines),
            last: last.pound_token.span.start(),
        });
        visit::visit_item(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        if self.in_test {
            return;
        }
        let mut leaves = Vec::new();
        use_leaves(&item.tree, &[], &self.lines, &mut leaves);
        let here = self.current();
        for leaf in leaves {
            if leaf.path.is_empty() {
                continue;
            }
            let excluded: Vec<(usize, String)> = leaf
                .bound
                .iter()
                .map(|bound| (here, bound.clone()))
                .collect();
            let globs = if leaf.glob { Globs::Off } else { Globs::Last };
            let classes = self.classify(
                &leaf.path,
                item.leading_colon.is_some(),
                here,
                &excluded,
                globs,
            );
            self.record(
                classes,
                &leaf.path,
                leaf.bound.as_deref(),
                leaf.glob,
                leaf.position,
            );
        }
    }

    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        if self.in_test {
            return;
        }
        let name = name_of(&item.ident);
        if name == "self" {
            return;
        }
        let position = self.position_of(item.ident.span());
        let bound = item
            .rename
            .as_ref()
            .map_or_else(|| name.clone(), |(_, rename)| name_of(rename));
        let class = self.declared(&name);
        self.record(
            vec![class],
            std::slice::from_ref(&name),
            (bound != "_").then_some(bound.as_str()),
            false,
            position,
        );
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.module_words(item);
        let Some((_, items)) = &item.content else {
            self.module_edge(item);
            return;
        };
        let at = self.current();
        let mut path = self.module_at(at);
        if self.scopes.get(at).is_some_and(|one| one.module.is_none()) {
            path.push(block_segment(at));
        }
        path.push(name_of(&item.ident));
        self.scopes.push(Open {
            names: Rc::new(self.scope_at(items, &path)),
            module: Some(path),
        });
        for inner in items {
            self.visit_item(inner);
        }
        self.scopes.pop();
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        // `macro_rules!` defines a macro; its body is a pattern, not code. What it expands to is
        // read at no call, so an import or a call written in it reaches no rule.
        if let Some(name) = &item.ident {
            for attr in &item.attrs {
                self.visit_attribute(attr);
            }
            self.unsafe_tokens(&item.mac.tokens, Some(SiteKind::Macro));
            let bodies = expansions(&item.mac.tokens);
            for body in &bodies {
                self.written_tokens(&body.body);
            }
            self.read_tokens(&Paths::of_expansions(&bodies, &self.lines));
            self.predicates(cfgs::in_rules(&item.mac.tokens));
            self.string_tokens(&item.mac.tokens);
            let position = self.position_of(syn::spanned::Spanned::span(&item.mac.path));
            let name = name_of(name);
            let read = if self.in_test {
                "what its arms name is not read"
            } else {
                "of the paths in its arms only those that start with `$crate` are read, each as far as it is written out, and no call in them is. A `#[cfg(test)]` in them before what is no Rust, or before a comparison with `<`, may leave more unread than it is on"
            };
            self.limit(
                format!("`macro_rules! {name}` is a pattern: {read}"),
                position,
            );
            return;
        }
        visit::visit_item_macro(self, item);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        // No path is looked up in test code.
        if self.in_test {
            visit::visit_block(self, block);
            return;
        }
        let items = || {
            block.stmts.iter().filter_map(|stmt| match stmt {
                syn::Stmt::Item(item) => Some(item),
                syn::Stmt::Local(_) | syn::Stmt::Expr(..) | syn::Stmt::Macro(_) => None,
            })
        };
        let mut inline = Inline::new();
        let mut module = self.module_at(self.current());
        module.push(block_segment(self.scopes.len()));
        inline_modules(items(), &module, &self.lines, &mut inline);
        let held: Vec<Vec<String>> = inline.keys().cloned().collect();
        self.inline.extend(inline);
        self.scopes.push(Open {
            names: Rc::new(scope_of(items(), &self.lines)),
            module: None,
        });
        visit::visit_block(self, block);
        self.scopes.pop();
        for path in held {
            self.inline.remove(&path);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
        let attrs = match stmt {
            syn::Stmt::Local(one) => one.attrs.as_slice(),
            syn::Stmt::Macro(one) => one.attrs.as_slice(),
            syn::Stmt::Item(_) | syn::Stmt::Expr(..) => &[],
        };
        self.gated(attrs, stmt, TEST_CODE, |me| visit::visit_stmt(me, stmt));
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.gated(expr_attrs(expr), expr, TEST_CODE, |me| {
            if let Expr::Path(path) = expr {
                me.value(path);
            }
            visit::visit_expr(me, expr);
        });
    }

    /// The ends of a range are expressions to syn in a pattern too.
    fn visit_pat(&mut self, pat: &'ast syn::Pat) {
        if let syn::Pat::Range(_) = pat {
            self.within_pattern(|me| visit::visit_pat(me, pat));
        } else {
            visit::visit_pat(self, pat);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.gated(&arm.attrs, arm, TEST_CODE, |me| visit::visit_arm(me, arm));
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        self.gated(&field.attrs, field, TEST_CODE, |me| {
            visit::visit_field(me, field);
        });
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        self.gated(&variant.attrs, variant, TEST_CODE, |me| {
            visit::visit_variant(me, variant);
        });
    }

    fn visit_field_value(&mut self, value: &'ast syn::FieldValue) {
        self.gated(&value.attrs, value, TEST_CODE, |me| {
            visit::visit_field_value(me, value);
        });
    }

    fn visit_field_pat(&mut self, pat: &'ast syn::FieldPat) {
        self.gated(&pat.attrs, pat, TEST_CODE, |me| {
            visit::visit_field_pat(me, pat);
        });
    }

    /// A parameter of a function or a closure.
    fn visit_pat_type(&mut self, pat: &'ast syn::PatType) {
        self.gated(&pat.attrs, pat, TEST_CODE, |me| {
            visit::visit_pat_type(me, pat);
        });
    }

    fn visit_bare_fn_arg(&mut self, arg: &'ast syn::BareFnArg) {
        self.gated(&arg.attrs, arg, TEST_CODE, |me| {
            visit::visit_bare_fn_arg(me, arg);
        });
    }

    fn visit_generic_param(&mut self, param: &'ast syn::GenericParam) {
        let attrs = match param {
            syn::GenericParam::Type(one) => &one.attrs,
            syn::GenericParam::Const(one) => &one.attrs,
            syn::GenericParam::Lifetime(one) => &one.attrs,
        };
        self.gated(attrs, param, TEST_CODE, |me| {
            visit::visit_generic_param(me, param);
        });
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.with_generics(&item.sig.generics, |me| visit::visit_item_fn(me, item));
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let owner = name_of(&item.ident);
        if let Fields::Named(fields) = &item.fields {
            for field in &fields.named {
                if let Some(ident) = &field.ident {
                    self.member(
                        &field.attrs,
                        ident,
                        SiteKind::Field,
                        &owner,
                        DeclarationKind::Class,
                    );
                }
            }
        }
        self.with_generics(&item.generics, |me| visit::visit_item_struct(me, item));
    }

    fn visit_item_union(&mut self, item: &'ast syn::ItemUnion) {
        let owner = name_of(&item.ident);
        for field in &item.fields.named {
            if let Some(ident) = &field.ident {
                self.member(
                    &field.attrs,
                    ident,
                    SiteKind::Field,
                    &owner,
                    DeclarationKind::Class,
                );
            }
        }
        self.with_generics(&item.generics, |me| visit::visit_item_union(me, item));
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        self.with_generics(&item.generics, |me| visit::visit_item_enum(me, item));
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.with_generics(&item.generics, |me| visit::visit_item_type(me, item));
    }

    fn visit_item_trait_alias(&mut self, item: &'ast syn::ItemTraitAlias) {
        self.with_generics(&item.generics, |me| visit::visit_item_trait_alias(me, item));
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
    )]
    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        let unsafety = item.unsafety.map(|one| one.span);
        self.keyword("unsafe", Some(SiteKind::Trait), unsafety);
        let owner = name_of(&item.ident);
        for inner in &item.items {
            let (ident, attrs, kind) = match inner {
                syn::TraitItem::Fn(one) => (&one.sig.ident, &one.attrs, SiteKind::Function),
                syn::TraitItem::Type(one) => (&one.ident, &one.attrs, SiteKind::Type),
                syn::TraitItem::Const(one) => (&one.ident, &one.attrs, SiteKind::Constant),
                _ => continue,
            };
            self.member(attrs, ident, kind, &owner, DeclarationKind::Interface);
        }
        self.with_generics(&item.generics, |me| visit::visit_item_trait(me, item));
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
    )]
    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let unsafety = item.unsafety.map(|one| one.span);
        self.keyword("unsafe", Some(SiteKind::Impl), unsafety);
        if !self.in_macro
            && let Some((site, span)) = implementation_of(item, self.in_test)
        {
            self.site(site, span.start());
        }
        let owner = match item.self_ty.as_ref() {
            Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| name_of(&segment.ident)),
            _ => None,
        };
        if let Some(owner) = owner {
            let declares = self
                .declared
                .get(&owner)
                .copied()
                .unwrap_or(DeclarationKind::Other);
            for inner in &item.items {
                let (ident, attrs, kind) = match inner {
                    syn::ImplItem::Fn(one) => (&one.sig.ident, &one.attrs, SiteKind::Function),
                    syn::ImplItem::Type(one) => (&one.ident, &one.attrs, SiteKind::Type),
                    syn::ImplItem::Const(one) => (&one.ident, &one.attrs, SiteKind::Constant),
                    _ => continue,
                };
                self.member(attrs, ident, kind, &owner, declares);
            }
        }
        self.with_generics(&item.generics, |me| visit::visit_item_impl(me, item));
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
    )]
    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        let attrs = match item {
            syn::ImplItem::Fn(one) => one.attrs.as_slice(),
            syn::ImplItem::Type(one) => one.attrs.as_slice(),
            syn::ImplItem::Const(one) => one.attrs.as_slice(),
            syn::ImplItem::Macro(one) => one.attrs.as_slice(),
            _ => &[],
        };
        self.gated(attrs, item, TEST_ITEM, |me| {
            me.procedural_limits(attrs);
            visit::visit_impl_item(me, item);
        });
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
    )]
    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        let attrs = match item {
            syn::TraitItem::Fn(one) => one.attrs.as_slice(),
            syn::TraitItem::Type(one) => one.attrs.as_slice(),
            syn::TraitItem::Const(one) => one.attrs.as_slice(),
            syn::TraitItem::Macro(one) => one.attrs.as_slice(),
            _ => &[],
        };
        self.gated(attrs, item, TEST_ITEM, |me| {
            me.procedural_limits(attrs);
            visit::visit_trait_item(me, item);
        });
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.with_generics(&item.sig.generics, |me| visit::visit_impl_item_fn(me, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.with_generics(&item.sig.generics, |me| {
            visit::visit_trait_item_fn(me, item);
        });
    }

    fn visit_impl_item_type(&mut self, item: &'ast syn::ImplItemType) {
        self.with_generics(&item.generics, |me| visit::visit_impl_item_type(me, item));
    }

    fn visit_trait_item_type(&mut self, item: &'ast syn::TraitItemType) {
        self.with_generics(&item.generics, |me| visit::visit_trait_item_type(me, item));
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
    )]
    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        let attrs = match item {
            syn::ForeignItem::Fn(one) => one.attrs.as_slice(),
            syn::ForeignItem::Static(one) => one.attrs.as_slice(),
            syn::ForeignItem::Type(one) => one.attrs.as_slice(),
            syn::ForeignItem::Macro(one) => one.attrs.as_slice(),
            _ => &[],
        };
        self.gated(attrs, item, TEST_ITEM, |me| {
            visit::visit_foreign_item(me, item);
        });
    }

    fn visit_foreign_item_fn(&mut self, item: &'ast syn::ForeignItemFn) {
        self.with_generics(&item.sig.generics, |me| {
            visit::visit_foreign_item_fn(me, item);
        });
    }

    fn visit_item_foreign_mod(&mut self, item: &'ast syn::ItemForeignMod) {
        let unsafety = item.unsafety.map(|one| one.span);
        self.keyword("unsafe", Some(SiteKind::Extern), unsafety);
        visit::visit_item_foreign_mod(self, item);
    }

    fn visit_signature(&mut self, signature: &'ast syn::Signature) {
        let kind = Some(SiteKind::Function);
        self.keyword("async", kind, signature.asyncness.map(|one| one.span));
        self.keyword("unsafe", kind, signature.unsafety.map(|one| one.span));
        visit::visit_signature(self, signature);
    }

    fn visit_expr_unsafe(&mut self, expr: &'ast syn::ExprUnsafe) {
        let span = Some(expr.unsafe_token.span);
        self.keyword("unsafe", Some(SiteKind::Block), span);
        visit::visit_expr_unsafe(self, expr);
    }

    fn visit_expr_async(&mut self, expr: &'ast syn::ExprAsync) {
        let span = Some(expr.async_token.span);
        self.keyword("async", Some(SiteKind::Block), span);
        visit::visit_expr_async(self, expr);
    }

    fn visit_expr_closure(&mut self, expr: &'ast syn::ExprClosure) {
        let span = expr.asyncness.map(|one| one.span);
        self.keyword("async", Some(SiteKind::Closure), span);
        visit::visit_expr_closure(self, expr);
    }

    fn visit_type_bare_fn(&mut self, of: &'ast syn::TypeBareFn) {
        let span = of.unsafety.map(|one| one.span);
        self.keyword("unsafe", Some(SiteKind::Type), span);
        visit::visit_type_bare_fn(self, of);
    }

    /// Syntax that syn keeps as it is written, such as an `unsafe static` in an `extern` block.
    fn visit_token_stream(&mut self, tokens: &'ast proc_macro2::TokenStream) {
        let Some(first) = tokens.clone().into_iter().next() else {
            return;
        };
        let attrs = syn::parse2::<Verbatim>(tokens.clone()).map_or_default(|one| one.attrs);
        let position = self.position_of(first.span());
        self.limit(VERBATIM.to_owned(), position);
        let read = |me: &mut Self| {
            me.unsafe_tokens(tokens, None);
            me.written_tokens(tokens);
            me.predicates(cfgs::in_code(tokens));
            me.string_tokens(tokens);
            let mut found = Vec::new();
            async_among(tokens, &mut found);
            for (span, kind) in found {
                me.keyword("async", kind, Some(span));
            }
        };
        if is_cfg_test(&attrs) {
            self.within_test(read);
        } else {
            read(self);
        }
    }

    // `pub(in crate::a)` names where a name is visible, not something it uses.
    fn visit_vis_restricted(&mut self, _restricted: &'ast syn::VisRestricted) {}

    /// An attribute's own path, and the paths a `derive` lists, through any `cfg_attr`. Other
    /// arguments are tokens the attribute reads, not paths.
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        self.attribute(attr);
        self.read_attribute_paths(attr);
    }

    /// The type in `<Type as Trait>::name`, visited just before the path that follows it, which
    /// starts with the trait or, when there is none, with a name of the type's own.
    fn visit_qself(&mut self, qself: &'ast syn::QSelf) {
        visit::visit_qself(self, qself);
        if qself.position == 0 {
            self.before =
                path_of_type(&qself.ty).map_or(Before::Type, |of| Before::Path(of.clone()));
        }
    }

    fn visit_path(&mut self, path: &'ast Path) {
        match std::mem::replace(&mut self.before, Before::Nothing) {
            Before::Nothing => self.read_path(path),
            Before::Type => {}
            Before::Path(mut whole) => {
                whole.segments.extend(path.segments.iter().cloned());
                self.read_path(&whole);
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(callee) = call.func.as_ref()
            && let Some(last) = callee.path.segments.last()
        {
            let kind = if is_bare(callee) {
                SiteKind::Function
            } else {
                SiteKind::Path
            };
            self.call(name_of(&last.ident), kind, last.ident.span());
            // As `visit::visit_expr_call`, but that the callee is not visited as an expression, which is a value.
            for attr in &call.attrs {
                self.visit_attribute(attr);
            }
            self.visit_expr_path(callee);
            for one in &call.args {
                self.visit_expr(one);
            }
            return;
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.call(name_of(&call.method), SiteKind::Method, call.method.span());
        visit::visit_expr_method_call(self, call);
    }

    fn visit_lit_str(&mut self, literal: &'ast LitStr) {
        if self.reads_strings() {
            self.string(literal, SiteKind::Code, None, false);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.read_path(&mac.path);
        self.unsafe_tokens(&mac.tokens, Some(SiteKind::Macro));
        self.predicates(cfgs::in_call(mac));
        self.string_tokens(&mac.tokens);
        let names = segments_of(&mac.path);
        let Some(last) = mac.path.segments.last() else {
            return;
        };
        let name = name_of(&last.ident);
        self.call(format!("{name}!"), SiteKind::Macro, last.ident.span());
        let position = self.position_of(last.ident.span());
        let is_of_std = names.len() == 1
            || names
                .first()
                .is_some_and(|first| first == "std" || first == "core");
        if name == "include" && is_of_std {
            match mac.parse_body::<LitStr>() {
                Ok(_) if self.in_test => {
                    self.limit(format!("`{name}!` in test code is not followed"), position);
                }
                Ok(literal) => self.out.edges.push(ReadEdge {
                    specifier: literal.value(),
                    binding: None,
                    position,
                }),
                Err(_) => self.limit(
                    format!("the body of `{name}!` is not a string literal"),
                    position,
                ),
            }
            self.written_tokens(&mac.tokens);
            return;
        }
        // Not parsed, so that the same tokens say the same whether or not they are expressions.
        if is_quote(&name) {
            self.written_tokens(&mac.tokens);
            if !mac.tokens.is_empty() {
                self.limit(quoted_body(&name), position);
            }
            return;
        }
        let around = std::mem::replace(&mut self.in_macro, true);
        let has_pattern = is_of_std && MATCHES.contains(&name.as_str());
        if let Ok(exprs) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            // `matches!(x, a::B)` parses as two expressions, and the second is a pattern. What an assertion
            // has after it is its message.
            for (at, expr) in exprs.iter().enumerate() {
                if has_pattern && at == 1 {
                    self.within_pattern(|me| me.visit_expr(expr));
                } else {
                    self.visit_expr(expr);
                }
            }
        } else if let Some(body) = (name == "matches" && is_of_std)
            .then(|| mac.parse_body::<MatchesBody>().ok())
            .flatten()
        {
            self.visit_expr(&body.value);
            self.visit_pat(&body.pattern);
            if let Some(guard) = &body.guard {
                self.visit_expr(guard);
            }
        } else {
            if name == "cfg_select" && is_of_std {
                self.written_attributes(&mac.tokens);
                let mut modules = Modules::default();
                modules.selected(&mac.tokens, false);
                self.modules(modules);
                self.read_tokens(&Paths::of_select(&mac.tokens, &self.lines));
            } else {
                self.written_tokens(&mac.tokens);
                let of = if has_pattern {
                    Paths::of_matches
                } else {
                    Paths::of_call
                };
                self.read_tokens(&of(&mac.tokens, &self.lines));
            }
            self.limit(unread_body(&name, self.in_test), position);
        }
        self.in_macro = around;
    }
}

/// The file's surface: its top-level items with any visibility but private, in source order.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "syn's syntax tree is `#[non_exhaustive]`: only the kinds that carry a fact are named"
)]
fn export_sites(file: &str, items: &[Item], lines: &LineTable) -> Vec<ReadExportSite> {
    let mut sites = Vec::new();
    let site = |name: String, kind: BindingKind, declares, reexport, position| ReadExportSite {
        site: ExportSite {
            file: file.to_owned(),
            name,
            kind,
            declares,
            reexport,
        },
        position,
    };
    let at = |ident: &syn::Ident| lines.position(ident.span().start());
    for item in items {
        if is_cfg_test(&item_attrs(item)) {
            continue;
        }
        let (vis, ident, declares) = match item {
            Item::Fn(one) => (&one.vis, &one.sig.ident, DeclarationKind::Function),
            Item::Struct(one) => (&one.vis, &one.ident, DeclarationKind::Class),
            Item::Union(one) => (&one.vis, &one.ident, DeclarationKind::Class),
            Item::Trait(one) => (&one.vis, &one.ident, DeclarationKind::Interface),
            Item::TraitAlias(one) => (&one.vis, &one.ident, DeclarationKind::Interface),
            Item::Enum(one) => (&one.vis, &one.ident, DeclarationKind::Enum),
            Item::Type(one) => (&one.vis, &one.ident, DeclarationKind::Type),
            Item::Const(one) => (&one.vis, &one.ident, DeclarationKind::Variable),
            Item::Static(one) => (&one.vis, &one.ident, DeclarationKind::Variable),
            Item::Mod(one) => (&one.vis, &one.ident, DeclarationKind::Other),
            Item::ExternCrate(one) => {
                if !matches!(one.vis, Visibility::Inherited) {
                    let name = one
                        .rename
                        .as_ref()
                        .map_or_else(|| name_of(&one.ident), |(_, rename)| name_of(rename));
                    sites.push(site(
                        name,
                        BindingKind::Named,
                        DeclarationKind::Other,
                        false,
                        at(&one.ident),
                    ));
                }
                continue;
            }
            Item::Macro(one) => {
                if let (Some(ident), true) = (&one.ident, is_macro_exported(&one.attrs)) {
                    sites.push(site(
                        name_of(ident),
                        BindingKind::Named,
                        DeclarationKind::Other,
                        false,
                        at(ident),
                    ));
                }
                continue;
            }
            Item::Use(one) => {
                if matches!(one.vis, Visibility::Inherited) {
                    continue;
                }
                let mut leaves = Vec::new();
                use_leaves(&one.tree, &[], lines, &mut leaves);
                for leaf in leaves {
                    if leaf.glob {
                        sites.push(site(
                            "*".to_owned(),
                            BindingKind::Namespace,
                            DeclarationKind::Other,
                            true,
                            leaf.position,
                        ));
                    } else if let Some(bound) = leaf.bound {
                        sites.push(site(
                            bound,
                            BindingKind::Named,
                            DeclarationKind::Other,
                            true,
                            leaf.position,
                        ));
                    }
                }
                continue;
            }
            _ => continue,
        };
        if !matches!(vis, Visibility::Inherited) {
            sites.push(site(
                name_of(ident),
                BindingKind::Named,
                declares,
                false,
                at(ident),
            ));
        }
    }
    sites
}

/// Reads one file's facts, as if it sat at `file` in the index.
pub fn read_file_facts_use_case(
    index: &WorkspaceIndex,
    file: &str,
    text: &str,
    literals: Literals,
) -> ReadFacts {
    let place = index.place_of(file);
    let krate = place
        .as_ref()
        .map(|one| one.krate)
        .or_else(|| index.crate_holding(file));
    let kind = place
        .as_ref()
        .and_then(|one| index.target(one))
        .map(|target| target.kind);
    let cx = Context {
        index,
        file,
        place,
        krate,
        kind,
    };
    let lines = LineTable::new(text);
    let mut out = ReadFacts::default();
    match &cx.place {
        None => out.limits.push(ReadLimit {
            reason: "this file is under no target root of a package the workspace index reads, so it has no module path".to_owned(),
            position: Position::START,
            lost_path: false,
        }),
        Some(place) if place.node.is_none() => {
            let root = index
                .target(place)
                .map_or_default(|target| target.root.clone());
            out.limits.push(ReadLimit {
                reason: format!(
                    "no `mod` declaration reaches this file from {root}, and one that a macro makes up is not seen; its module path is the one its layout gives"
                ),
                position: Position::START,
                lost_path: false,
            });
        }
        Some(_) => {}
    }
    out.limits
        .extend(index.limits_of(file).iter().map(|one| ReadLimit {
            reason: one.reason.clone(),
            position: one.position,
            lost_path: false,
        }));
    let parsed = match syn::parse_file(text) {
        Ok(parsed) => parsed,
        Err(error) => {
            out.limits.push(ReadLimit {
                reason: format!("the file does not parse: {error}"),
                position: lines.position(error.span().start()),
                lost_path: false,
            });
            out.unparsed = true;
            return out;
        }
    };
    let module = cx
        .place
        .as_ref()
        .map_or_default(|one| one.module_path.clone());
    let mut inline = Inline::new();
    if cx.place.as_ref().is_some_and(|one| one.node.is_none()) {
        inline_modules(parsed.items.iter(), &module, &lines, &mut inline);
    }
    let mut declared = HashMap::new();
    declared_types(&parsed.items, &mut declared);
    let mut reader = Reader {
        cx: &cx,
        scopes: vec![Open {
            names: Rc::default(),
            module: Some(module),
        }],
        inline,
        generics: Vec::new(),
        own: None,
        declared,
        before: Before::Nothing,
        in_test: false,
        in_macro: false,
        in_pattern: false,
        literals,
        files_below: RefCell::default(),
        uses_left: Cell::new(None),
        out,
        lines,
    };
    if let Some(root) = reader.scopes.first().and_then(|one| one.module.clone()) {
        let names = Rc::new(reader.scope_at(&parsed.items, &root));
        if let Some(open) = reader.scopes.first_mut() {
            open.names = names;
        }
    }
    reader.procedural_limits(&parsed.attrs);
    for attr in &parsed.attrs {
        reader.visit_attribute(attr);
    }
    for item in &parsed.items {
        reader.visit_item(item);
    }
    for (site, span) in macro_names(&parsed.items) {
        reader.site(site, span.start());
    }
    let mut out = reader.out;
    out.export_sites = export_sites(file, &parsed.items, &reader.lines);
    out.items = item_sites(&parsed.items, &reader.lines)
        .into_iter()
        .map(|(site, position)| ReadItemSite { site, position })
        .collect();
    out
}

/// A path into each of the crates its first segment names.
fn edges_into(crates: Vec<CrateRef>, rest: &[String]) -> Vec<Class> {
    crates
        .into_iter()
        .map(|krate| {
            Class::Edge(Absolute {
                krate,
                path: rest.to_vec(),
            })
        })
        .collect()
}
