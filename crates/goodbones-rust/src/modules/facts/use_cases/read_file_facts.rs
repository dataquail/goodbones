//! Reads one Rust file's facts over the workspace index (ADR 3, "The fact model"): every leaf of
//! every `use` tree and every path of two or more segments in an expression, a type, a pattern,
//! an attribute or a parseable macro body, each classified by its first segment in the scopes
//! enclosing it and split where the index says its module ends; the export sites, member sites
//! and calls; and, as limits, what the pack cannot see.
//!
//! Every item under `#[cfg(test)]` is skipped and recorded as a limit, since an inline test
//! module has no path a policy could tell it apart by. A file reached through an out-of-line
//! `#[cfg(test)] mod x;` is the exception: the declaration is still an edge, and the file's own
//! items are read, with the package's dev-dependencies in its extern prelude.

use std::collections::HashMap;

use goodbones_core::kernel::facts::{
    Binding, BindingKind, DeclarationKind, ExportSite, MemberSite, MemberSubject,
};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Fields, Generics, Item, LitStr, Meta, Path, Token, Type, Visibility};

use crate::kernel::{LineTable, Position};
use crate::modules::facts::domain::prelude::{
    BUILTIN_ATTRIBUTES, BUILTIN_DERIVES, TOOL_PRELUDE, is_prelude_name,
};
use crate::modules::facts::domain::read_facts::{
    ReadEdge, ReadExportSite, ReadFacts, ReadLimit, ReadMemberSite,
};
use crate::modules::workspace::domain::workspace_index::{
    CrateId, CrateRef, ModKind, ModTree, NameKind, Place, TargetKind, WorkspaceIndex,
};
use crate::scope::{Scope, UseBinding, scope_of, use_leaves};
use crate::syntax::{applied, has_path_attribute, is_cfg_test, item_attrs, name_of};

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
    Limit(String),
}

/// How deep alias expansion may go before a name is taken to be unattributable.
const MAX_EXPANSION: usize = 16;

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

    fn prelude(&self, name: &str) -> Option<CrateRef> {
        let test = self.place.as_ref().is_some_and(|place| place.test);
        self.index.extern_prelude(self.krate, self.kind, test, name)
    }

    /// The namespace of the name a crate-absolute path ends at.
    fn name_kind(&self, absolute: &Absolute) -> NameKind {
        self.place.as_ref().map_or(NameKind::Unknown, |place| {
            self.index
                .name_kind(place.krate, place.target, &absolute.krate, &absolute.path)
        })
    }
}

struct Reader<'c, 'i> {
    cx: &'c Context<'i>,
    lines: LineTable,
    scopes: Vec<Scope>,
    generics: Vec<Vec<String>>,
    /// What each type this file declares is declared as, for an `impl` block's members.
    declared: HashMap<String, DeclarationKind>,
    /// The next path visited is what follows a bare `<Type>`, as `::method` in `<u8>::method`: a
    /// name of the type, not a path of its own.
    after_bare_type: bool,
    out: ReadFacts,
}

/// What every item under `#[cfg(test)]` records.
const TEST_ITEM: &str = "an item under `#[cfg(test)]` is not read";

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
        self.out.limits.push(ReadLimit { reason, position });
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

    /// Classifies a path by its first segment, looked up from scope `from` outward, in the
    /// order ADR 3 gives. `excluded` holds the `use` bindings already expanded on the way here.
    fn classify(
        &self,
        segments: &[String],
        absolute: bool,
        from: usize,
        excluded: &[(usize, String)],
    ) -> Class {
        let Some((first, rest)) = segments.split_first() else {
            return Class::Internal;
        };
        let written = segments.join("::");
        let unattributable = || {
            Class::Limit(format!(
                "`{written}` starts with `{first}`, which names nothing in scope, no crate this target depends on, and nothing in the prelude"
            ))
        };
        if absolute {
            return match self.cx.prelude(first) {
                Some(krate) => Class::Edge(Absolute {
                    krate,
                    path: rest.to_vec(),
                }),
                None => unattributable(),
            };
        }
        if excluded.len() > MAX_EXPANSION {
            return unattributable();
        }
        if excluded.is_empty()
            && (first == "Self" || self.generics.iter().flatten().any(|name| name == first))
        {
            return Class::Internal;
        }
        let placed = self.cx.place.is_some();
        match first.as_str() {
            "crate" | "self" | "super" if !placed => {
                return Class::Limit(format!(
                    "`{written}` cannot be made crate-absolute: this file is under no target root"
                ));
            }
            "crate" => {
                return Class::Edge(Absolute {
                    krate: CrateRef::Own,
                    path: rest.to_vec(),
                });
            }
            "self" | "super" => {
                let mut path = self.module_at(from);
                let mut remaining = segments.iter().peekable();
                // `self::super::x` is `super::x`.
                remaining.next_if(|one| *one == "self");
                while remaining.next_if(|one| *one == "super").is_some() {
                    if path.pop().is_none() {
                        return Class::Limit(format!("`{written}` climbs past the crate root"));
                    }
                }
                path.extend(remaining.cloned());
                return Class::Edge(Absolute {
                    krate: CrateRef::Own,
                    path,
                });
            }
            _ => {}
        }
        for at in (0..=from.min(self.current())).rev() {
            let Some(scope) = self.scopes.get(at) else {
                continue;
            };
            let key = (at, first.clone());
            if let Some(bindings) = scope.uses.get(first)
                && !excluded.contains(&key)
            {
                let mut seen = excluded.to_vec();
                seen.push(key);
                if let Some(class) = self.through_alias(bindings, segments, at, &seen) {
                    return class;
                }
            }
            if scope.types.contains(first) && !scope.modules.contains(first) {
                return Class::Internal;
            }
            // A value is what a path of one segment may name, beside a crate of the same name.
            if rest.is_empty() && scope.values.contains(first) && self.cx.prelude(first).is_none() {
                return Class::Internal;
            }
            if scope.modules.contains(first) {
                let mut path = self.module_at(at);
                path.extend(segments.iter().cloned());
                return Class::Edge(Absolute {
                    krate: CrateRef::Own,
                    path,
                });
            }
            if scope.module.is_some() {
                break;
            }
        }
        if let Some(krate) = self.cx.prelude(first) {
            return Class::Edge(Absolute {
                krate,
                path: rest.to_vec(),
            });
        }
        if is_prelude_name(first) {
            return Class::Internal;
        }
        let glob = self
            .scopes
            .get(..=from.min(self.current()))
            .unwrap_or_default()
            .iter()
            .rev()
            .scan(false, |past_module, scope| {
                if *past_module {
                    return None;
                }
                *past_module = scope.module.is_some();
                Some(scope.glob)
            })
            .any(|glob| glob);
        if glob {
            Class::Internal
        } else {
            unattributable()
        }
    }

    /// A path whose first segment `use`s in the scope `at` bind, expanded. Rust looks the first
    /// segment of a longer path up among types, modules and crates alone, so `None` sends the
    /// lookup on when every binding is known to be a function, a const, a static or a macro.
    fn through_alias(
        &self,
        bindings: &[UseBinding],
        segments: &[String],
        at: usize,
        seen: &[(usize, String)],
    ) -> Option<Class> {
        let (first, rest) = segments.split_first()?;
        let expand = |binding: &UseBinding| {
            let path: Vec<String> = binding.path.iter().chain(rest).cloned().collect();
            self.classify(&path, binding.absolute, at, seen)
        };
        if rest.is_empty() {
            return bindings.first().map(expand);
        }
        let mut unknown = None;
        for binding in bindings {
            match self.alias_kind(binding, at, seen) {
                NameKind::Type => return Some(expand(binding)),
                NameKind::Unknown => unknown = unknown.or(Some(binding)),
                NameKind::Value => {}
            }
        }
        let class = expand(unknown?);
        // Nothing in the prelude competes with the alias. Nor does `alloc`, which rustc puts
        // there only by an `extern crate`, itself a binding in scope.
        let krate = match self.cx.prelude(first) {
            None => return Some(class),
            Some(CrateRef::Builtin(name)) if name == "alloc" => return Some(class),
            Some(krate) => krate,
        };
        Some(match class {
            Class::Edge(absolute) if absolute.krate == krate => Class::Edge(Absolute {
                krate,
                path: rest.to_vec(),
            }),
            _ => Class::Limit(format!(
                "`{}` starts with `{first}`, which is either the name a `use` binds here or the crate `{first}`: the pack cannot see whether the `use` binds a type or module, or only a function, const, static or macro",
                segments.join("::")
            )),
        })
    }

    /// The namespace of what a `use` in the scope `at` binds.
    fn alias_kind(&self, binding: &UseBinding, at: usize, seen: &[(usize, String)]) -> NameKind {
        match self.classify(&binding.path, binding.absolute, at, seen) {
            Class::Edge(absolute) => self.cx.name_kind(&absolute),
            // A name of this very file, which the index holds under the module it is in.
            Class::Internal => {
                let mut path = self.module_at(at);
                path.extend(binding.path.iter().cloned());
                self.cx.name_kind(&Absolute {
                    krate: CrateRef::Own,
                    path,
                })
            }
            Class::Limit(_) => NameKind::Unknown,
        }
    }

    /// Splits a crate-absolute path where its module ends: the specifier, and the rest. `None`
    /// when the module is held in this very file.
    fn split(&self, absolute: &Absolute) -> Option<(String, Vec<String>)> {
        let (head, tree) = match &absolute.krate {
            CrateRef::Own => {
                let place = self.cx.place.as_ref()?;
                if place.node.is_none() && absolute.path.starts_with(&place.module_path) {
                    return None;
                }
                ("crate".to_owned(), self.cx.tree())
            }
            CrateRef::InRepository(id) => {
                let krate = self.cx.index.krate(*id)?;
                let name = krate
                    .lib_name
                    .clone()
                    .unwrap_or_else(|| krate.package.replace('-', "_"));
                (name, krate.lib().map(|lib| &lib.tree))
            }
            CrateRef::Foreign(package) => (package.replace('-', "_"), None),
            CrateRef::Builtin(name) => (name.clone(), None),
        };
        let (node, taken) = tree.map_or((0, 0), |tree| tree.walk(&absolute.path));
        if let Some(found) = tree.and_then(|tree| tree.node(node))
            && found.file == self.cx.file
        {
            return None;
        }
        let module = absolute.path.get(..taken).unwrap_or_default();
        let rest = absolute.path.get(taken..).unwrap_or_default().to_vec();
        let specifier = std::iter::once(head)
            .chain(module.iter().cloned())
            .collect::<Vec<_>>()
            .join("::");
        Some((specifier, rest))
    }

    /// Records the edge a classified path makes. `bound` is the name a `use` leaf binds, set
    /// as `local` only when the rest is one segment or none; `glob` marks a glob leaf.
    fn record(&mut self, class: Class, bound: Option<&str>, glob: bool, position: Position) {
        match class {
            Class::Internal => {}
            Class::Limit(reason) => self.limit(reason, position),
            Class::Edge(absolute) => {
                let Some((specifier, rest)) = self.split(&absolute) else {
                    return;
                };
                let binding = match rest.first() {
                    None => Binding {
                        symbol: "*".to_owned(),
                        kind: BindingKind::Namespace,
                        local: if glob {
                            None
                        } else {
                            bound.map(ToOwned::to_owned)
                        },
                    },
                    Some(symbol) => Binding {
                        symbol: symbol.clone(),
                        kind: BindingKind::Named,
                        local: if glob || rest.len() > 1 {
                            None
                        } else {
                            bound.map(ToOwned::to_owned)
                        },
                    },
                };
                self.out.edges.push(ReadEdge {
                    specifier,
                    binding: Some(binding),
                    position,
                });
            }
        }
    }

    /// A path read in a body, a type, a pattern or an attribute: two segments or more.
    fn read_path(&mut self, path: &Path) {
        if path.segments.len() < 2 && path.leading_colon.is_none() {
            return;
        }
        let segments = segments_of(path);
        let position = path
            .segments
            .first()
            .map_or(Position::START, |one| self.position_of(one.ident.span()));
        let class = self.classify(&segments, path.leading_colon.is_some(), self.current(), &[]);
        self.record(class, None, false, position);
    }

    /// Limits for the attributes whose expansion is a procedural macro's output. An unknown
    /// attribute beside a derive the compiler does not expand is taken to be that derive's
    /// helper, already covered by the derive's own limit.
    fn procedural_limits(&mut self, attrs: &[Attribute]) {
        let mut derived = false;
        let mut unknown = Vec::new();
        let mut metas = Vec::new();
        for attr in attrs {
            let read = applied(attr);
            let refused = if read.test_only {
                Some("what `#[cfg_attr(test, …)]` applies is not read")
            } else if read.unparsed {
                Some(
                    "the arguments of `#[cfg_attr(…)]` do not parse, so the paths in them are not read",
                )
            } else {
                None
            };
            if let Some(reason) = refused {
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

    fn member(
        &mut self,
        subject: MemberSubject,
        name: String,
        in_: Option<String>,
        declares: Option<DeclarationKind>,
        span: proc_macro2::Span,
    ) {
        let position = self.position_of(span);
        self.out.member_sites.push(ReadMemberSite {
            site: MemberSite {
                file: self.cx.file.to_owned(),
                subject,
                name,
                in_,
                declares,
            },
            position,
        });
    }

    fn call(&mut self, name: String, span: proc_macro2::Span) {
        self.member(MemberSubject::Calls, name, None, None, span);
    }

    /// An out-of-line `mod x;`: the edge parent to child, `self::x` from here, when the tree
    /// holds the child. One it does not (no file, or a declaring file the tree does not reach) is
    /// a limit; only a `#[path]` one is an edge the resolver refuses.
    fn module_edge(&mut self, module: &syn::ItemMod) {
        let position = self.position_of(module.ident.span());
        let name = name_of(&module.ident);
        if self.cx.place.is_none() {
            self.limit(
                format!("`mod {name};` cannot be placed: this file is under no target root"),
                position,
            );
            return;
        }
        let mut path = self.module_at(self.current());
        path.push(name.clone());
        let held = has_path_attribute(&module.attrs)
            || self.cx.tree().is_some_and(|tree| {
                let (node, taken) = tree.walk(&path);
                taken == path.len()
                    && tree
                        .node(node)
                        .is_some_and(|found| found.kind != ModKind::Inline)
            });
        if !held {
            // The index says so itself when it looked for the file and found none.
            if !self.out.limits.iter().any(|one| one.position == position) {
                self.limit(
                    format!("`mod {name};` is not in the module tree the workspace index reads"),
                    position,
                );
            }
            return;
        }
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
            }),
            position,
        });
    }

    /// The out-of-line modules an inline test module declares, however deep: the one thing read
    /// there, so that their files are not orphans.
    fn test_modules(&mut self, module: &syn::ItemMod) {
        let Some((_, items)) = &module.content else {
            self.module_edge(module);
            return;
        };
        let mut path = self.module_at(self.current());
        path.push(name_of(&module.ident));
        self.scopes.push(Scope {
            module: Some(path),
            ..Scope::default()
        });
        for item in items {
            if let Item::Mod(inner) = item {
                self.test_modules(inner);
            }
        }
        self.scopes.pop();
    }

    /// Whether an item inside another (a trait's, an `impl`'s, an `extern` block's) is skipped as
    /// a test one, recording it.
    fn skips(&mut self, attrs: &[Attribute], span: proc_macro2::Span) -> bool {
        let skipped = is_cfg_test(attrs);
        if skipped {
            let position = self.position_of(span);
            self.limit(TEST_ITEM.to_owned(), position);
        }
        skipped
    }
}

/// The paths a `derive(…)` lists.
fn derives_of(meta: &Meta) -> Vec<Path> {
    meta.require_list()
        .and_then(|list| list.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated))
        .map(|paths| paths.into_iter().collect())
        .unwrap_or_default()
}

impl<'ast> Visit<'ast> for Reader<'_, '_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if is_cfg_test(item_attrs(item)) {
            if let Item::Mod(module) = item
                && module.content.is_none()
            {
                self.module_edge(module);
                return;
            }
            let position = self.position_of(syn::spanned::Spanned::span(item));
            self.limit(TEST_ITEM.to_owned(), position);
            if let Item::Mod(module) = item {
                self.test_modules(module);
            }
            return;
        }
        self.procedural_limits(item_attrs(item));
        visit::visit_item(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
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
            let class = self.classify(&leaf.path, item.leading_colon.is_some(), here, &excluded);
            self.record(class, leaf.bound.as_deref(), leaf.glob, leaf.position);
        }
    }

    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        let name = name_of(&item.ident);
        if name == "self" {
            return;
        }
        let position = self.position_of(item.ident.span());
        let bound = item
            .rename
            .as_ref()
            .map_or_else(|| name.clone(), |(_, rename)| name_of(rename));
        let class = match self.cx.prelude(&name) {
            Some(krate) => Class::Edge(Absolute {
                krate,
                path: Vec::new(),
            }),
            None => Class::Limit(format!(
                "`extern crate {name}` names no crate this target depends on"
            )),
        };
        self.record(
            class,
            (bound != "_").then_some(bound.as_str()),
            false,
            position,
        );
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        let Some((_, items)) = &item.content else {
            self.module_edge(item);
            return;
        };
        let mut path = self.module_at(self.current());
        path.push(name_of(&item.ident));
        let scope = scope_of(items.iter(), Some(path), &self.lines);
        self.scopes.push(scope);
        for inner in items {
            self.visit_item(inner);
        }
        self.scopes.pop();
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        // `macro_rules!` defines a macro; its body is a pattern, not code.
        if item.ident.is_some() {
            return;
        }
        visit::visit_item_macro(self, item);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let items = block.stmts.iter().filter_map(|stmt| match stmt {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        });
        let scope = scope_of(items, None, &self.lines);
        self.scopes.push(scope);
        visit::visit_block(self, block);
        self.scopes.pop();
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
                        MemberSubject::Members,
                        name_of(ident),
                        Some(owner.clone()),
                        Some(DeclarationKind::Class),
                        ident.span(),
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
                    MemberSubject::Members,
                    name_of(ident),
                    Some(owner.clone()),
                    Some(DeclarationKind::Class),
                    ident.span(),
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

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        let owner = name_of(&item.ident);
        for inner in &item.items {
            let (ident, attrs) = match inner {
                syn::TraitItem::Fn(one) => (&one.sig.ident, &one.attrs),
                syn::TraitItem::Type(one) => (&one.ident, &one.attrs),
                syn::TraitItem::Const(one) => (&one.ident, &one.attrs),
                _ => continue,
            };
            if is_cfg_test(attrs) {
                continue;
            }
            self.member(
                MemberSubject::Members,
                name_of(ident),
                Some(owner.clone()),
                Some(DeclarationKind::Interface),
                ident.span(),
            );
        }
        self.with_generics(&item.generics, |me| visit::visit_item_trait(me, item));
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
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
                let (ident, attrs) = match inner {
                    syn::ImplItem::Fn(one) => (&one.sig.ident, &one.attrs),
                    syn::ImplItem::Type(one) => (&one.ident, &one.attrs),
                    syn::ImplItem::Const(one) => (&one.ident, &one.attrs),
                    _ => continue,
                };
                if is_cfg_test(attrs) {
                    continue;
                }
                self.member(
                    MemberSubject::Members,
                    name_of(ident),
                    Some(owner.clone()),
                    Some(declares),
                    ident.span(),
                );
            }
        }
        self.with_generics(&item.generics, |me| visit::visit_item_impl(me, item));
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        let attrs = match item {
            syn::ImplItem::Fn(one) => one.attrs.as_slice(),
            syn::ImplItem::Type(one) => one.attrs.as_slice(),
            syn::ImplItem::Const(one) => one.attrs.as_slice(),
            syn::ImplItem::Macro(one) => one.attrs.as_slice(),
            _ => &[],
        };
        if self.skips(attrs, syn::spanned::Spanned::span(item)) {
            return;
        }
        self.procedural_limits(attrs);
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        let attrs = match item {
            syn::TraitItem::Fn(one) => one.attrs.as_slice(),
            syn::TraitItem::Type(one) => one.attrs.as_slice(),
            syn::TraitItem::Const(one) => one.attrs.as_slice(),
            syn::TraitItem::Macro(one) => one.attrs.as_slice(),
            _ => &[],
        };
        if self.skips(attrs, syn::spanned::Spanned::span(item)) {
            return;
        }
        self.procedural_limits(attrs);
        visit::visit_trait_item(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.with_generics(&item.sig.generics, |me| visit::visit_impl_item_fn(me, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.with_generics(&item.sig.generics, |me| {
            visit::visit_trait_item_fn(me, item)
        });
    }

    fn visit_impl_item_type(&mut self, item: &'ast syn::ImplItemType) {
        self.with_generics(&item.generics, |me| visit::visit_impl_item_type(me, item));
    }

    fn visit_trait_item_type(&mut self, item: &'ast syn::TraitItemType) {
        self.with_generics(&item.generics, |me| visit::visit_trait_item_type(me, item));
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        let attrs = match item {
            syn::ForeignItem::Fn(one) => one.attrs.as_slice(),
            syn::ForeignItem::Static(one) => one.attrs.as_slice(),
            syn::ForeignItem::Type(one) => one.attrs.as_slice(),
            syn::ForeignItem::Macro(one) => one.attrs.as_slice(),
            _ => &[],
        };
        if !self.skips(attrs, syn::spanned::Spanned::span(item)) {
            visit::visit_foreign_item(self, item);
        }
    }

    fn visit_foreign_item_fn(&mut self, item: &'ast syn::ForeignItemFn) {
        self.with_generics(&item.sig.generics, |me| {
            visit::visit_foreign_item_fn(me, item)
        });
    }

    // `pub(in crate::a)` names where a name is visible, not something it uses.
    fn visit_vis_restricted(&mut self, _restricted: &'ast syn::VisRestricted) {}

    /// An attribute's own path, and the paths a `derive` lists, through any `cfg_attr`. Other
    /// arguments are tokens the attribute reads, not paths.
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        for meta in &applied(attr).metas {
            self.read_path(meta.path());
            if meta.path().is_ident("derive") {
                for derive in &derives_of(meta) {
                    self.read_path(derive);
                }
            }
        }
    }

    /// The type in `<Type as Trait>::name`, visited just before the path that follows it, which
    /// starts with the trait or, when there is none, with a name of the type's own.
    fn visit_qself(&mut self, qself: &'ast syn::QSelf) {
        visit::visit_qself(self, qself);
        self.after_bare_type = qself.position == 0;
    }

    fn visit_path(&mut self, path: &'ast Path) {
        if !std::mem::take(&mut self.after_bare_type) {
            self.read_path(path);
        }
        visit::visit_path(self, path);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(callee) = call.func.as_ref()
            && let Some(last) = callee.path.segments.last()
        {
            self.call(name_of(&last.ident), last.ident.span());
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.call(name_of(&call.method), call.method.span());
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.read_path(&mac.path);
        let names = segments_of(&mac.path);
        let Some(last) = mac.path.segments.last() else {
            return;
        };
        let name = name_of(&last.ident);
        self.call(format!("{name}!"), last.ident.span());
        let position = self.position_of(last.ident.span());
        let include = name == "include"
            && (names.len() == 1
                || names
                    .first()
                    .is_some_and(|first| first == "std" || first == "core"));
        if include {
            match mac.parse_body::<LitStr>() {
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
            return;
        }
        match mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            Ok(exprs) => {
                for expr in &exprs {
                    self.visit_expr(expr);
                }
            }
            Err(_) => self.limit(
                format!(
                    "the body of `{name}!` does not parse as comma-separated expressions, so the paths in it are not read"
                ),
                position,
            ),
        }
    }
}

/// The file's surface: its top-level items with any visibility but private, in source order.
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
        if is_cfg_test(item_attrs(item)) {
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
                let exported = one
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("macro_export"));
                if let (Some(ident), true) = (&one.ident, exported) {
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
pub fn read_file_facts(index: &WorkspaceIndex, file: &str, text: &str) -> ReadFacts {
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
        }),
        Some(place) if place.node.is_none() => {
            let root = index
                .target(place)
                .map(|target| target.root.clone())
                .unwrap_or_default();
            out.limits.push(ReadLimit {
                reason: format!(
                    "no `mod` declaration reaches this file from {root}; its module path is the one its layout gives"
                ),
                position: Position::START,
            });
        }
        Some(_) => {}
    }
    out.limits
        .extend(index.limits_of(file).iter().map(|one| ReadLimit {
            reason: one.reason.clone(),
            position: one.position,
        }));
    let parsed = match syn::parse_file(text) {
        Ok(parsed) => parsed,
        Err(error) => {
            out.limits.push(ReadLimit {
                reason: format!("the file does not parse: {error}"),
                position: lines.position(error.span().start()),
            });
            return out;
        }
    };
    let module = cx
        .place
        .as_ref()
        .map(|one| one.module_path.clone())
        .unwrap_or_default();
    let mut declared = HashMap::new();
    declared_types(&parsed.items, &mut declared);
    let mut reader = Reader {
        cx: &cx,
        scopes: vec![scope_of(parsed.items.iter(), Some(module), &lines)],
        generics: Vec::new(),
        declared,
        after_bare_type: false,
        out,
        lines,
    };
    reader.procedural_limits(&parsed.attrs);
    for attr in &parsed.attrs {
        reader.visit_attribute(attr);
    }
    for item in &parsed.items {
        reader.visit_item(item);
    }
    let mut out = reader.out;
    out.export_sites = export_sites(file, &parsed.items, &reader.lines);
    out
}
