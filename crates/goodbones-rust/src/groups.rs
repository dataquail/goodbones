//! What the groups among the tokens of a macro bind, and around which of them a path stands (ADR 7, "Why #414
//! changes what an existing manifest finds").

use std::collections::{HashMap, HashSet};

use proc_macro2::TokenTree;

use crate::extent::{generics, is_punct, is_word};
use crate::scope::UseBinding;
use crate::syntax::name_of;

/// How many groups that bind something may be around a path. Each path is looked up through them all, and no code
/// comes near.
const MAX_AROUND: usize = 64;

/// How many `use`s a path through a bound name may be looked up by, each counted as often as it is taken. A group holds
/// no more of one name.
pub(crate) const MAX_USES: usize = 32;

/// The place of a group among the [`Groups`] of a body.
pub(crate) type GroupId = usize;

/// The names of the modules that a body opens around a token, the outermost first.
pub(crate) type Within = Vec<String>;

#[derive(Default)]
pub(crate) struct Names {
    /// What each name that a `use` or an `extern crate` binds stands for.
    pub uses: HashMap<String, Vec<UseBinding>>,
    /// The generic parameters of the items of the group. Each is known in its own item only, but which tokens are that
    /// item is not told, so it puts the name in doubt in all of the group.
    pub parameters: HashSet<String>,
    has_glob: bool,
}

impl Names {
    fn bind_something(&self) -> bool {
        self.has_glob || !self.uses.is_empty() || !self.parameters.is_empty()
    }
}

struct Group {
    /// `None` for one that no name comes into: the body itself, and a `mod`.
    parent: Option<GroupId>,
    /// The one of its module.
    root: GroupId,
    names: Names,
}

pub(crate) struct Groups {
    all: Vec<Group>,
    within: HashMap<GroupId, Within>,
    /// The names that an item declares in a module, and those of a `use` that leads through one. Whether a path sees
    /// it is not known.
    declared: HashSet<(GroupId, String)>,
    /// Those that a `use` in some group of a module takes from the crate of the name.
    taken: HashSet<(GroupId, String)>,
    /// The groups that either of the two is of, by the name.
    named: HashMap<String, Vec<GroupId>>,
    /// For each group the nearest that binds something, itself included, or else its root.
    nearest: Vec<GroupId>,
}

impl Groups {
    pub(crate) fn new() -> Self {
        let mut out = Self {
            all: Vec::new(),
            within: HashMap::new(),
            declared: HashSet::new(),
            taken: HashSet::new(),
            named: HashMap::new(),
            nearest: Vec::new(),
        };
        out.open_module(Vec::new());
        out
    }

    pub(crate) fn open_module(&mut self, within: Within) -> GroupId {
        let id = self.all.len();
        self.within.insert(id, within);
        self.add(None, id)
    }

    pub(crate) fn open(&mut self, parent: GroupId) -> GroupId {
        self.add(Some(parent), self.root(parent))
    }

    fn add(&mut self, parent: Option<GroupId>, root: GroupId) -> GroupId {
        self.all.push(Group {
            parent,
            root,
            names: Names::default(),
        });
        self.all.len() - 1
    }

    /// The group of the module that one is in, which stands for the module.
    pub(crate) fn root(&self, id: GroupId) -> GroupId {
        self.all.get(id).map_or(0, |one| one.root)
    }

    /// The path of the module that a group is in, from the body.
    pub(crate) fn within(&self, id: GroupId) -> &[String] {
        self.within
            .get(&self.root(id))
            .map_or(&[][..], Vec::as_slice)
    }

    pub(crate) fn names(&self, id: GroupId) -> Option<&Names> {
        self.all.get(id).map(|one| &one.names)
    }

    pub(crate) fn declare(&mut self, id: GroupId, name: String) {
        self.name(id, &name);
        self.declared.insert((self.root(id), name));
    }

    fn name(&mut self, id: GroupId, name: &str) {
        let held = self.named.entry(name.to_owned()).or_default();
        if held.last() != Some(&id) {
            held.push(id);
        }
    }

    pub(crate) fn bind(&mut self, id: GroupId, name: &str, to: UseBinding) {
        // `use a::a;` beside a path leaves the crate its name.
        if to.path.first().is_none_or(|first| first != name) {
            self.name(id, name);
            self.taken.insert((self.root(id), name.to_owned()));
        }
        let Some(one) = self.all.get_mut(id) else {
            return;
        };
        let held = one.names.uses.entry(name.to_owned()).or_default();
        if held.len() >= MAX_USES {
            self.declare(id, name.to_owned());
        } else if !held.contains(&to) {
            held.push(to);
        }
    }

    pub(crate) fn add_glob(&mut self, id: GroupId) {
        if let Some(one) = self.all.get_mut(id) {
            one.names.has_glob = true;
        }
    }

    /// The names of the `<…>` that these tokens begin with.
    pub(crate) fn add_parameters(&mut self, id: GroupId, tokens: &[TokenTree]) {
        if let Some(one) = self.all.get_mut(id) {
            one.names.parameters.extend(parameters(tokens));
        }
    }

    /// To be called once, when all is read.
    pub(crate) fn settle(&mut self) {
        self.doubt_what_leads_through_a_declared_name();
        // A group comes after the one it is in.
        for (id, one) in self.all.iter().enumerate() {
            let around = one.parent.filter(|_| !one.names.bind_something());
            let nearest = around.and_then(|parent| self.nearest.get(parent).copied());
            self.nearest.push(nearest.unwrap_or(id));
        }
    }

    /// No path is read from a name that the module declares, so none through a `use` of something in it either: after
    /// `mod key; use key::Key;`, `key` may be a crate too, or what another `use` binds.
    fn doubt_what_leads_through_a_declared_name(&mut self) {
        let mut through: HashMap<(GroupId, &str), Vec<&str>> = HashMap::new();
        for one in &self.all {
            for (name, uses) in &one.names.uses {
                let firsts = uses.iter().filter(|to| !to.absolute);
                for first in firsts.filter_map(|to| to.path.first()) {
                    through.entry((one.root, first)).or_default().push(name);
                }
            }
        }
        let mut open: Vec<(GroupId, &str)> = self
            .declared
            .iter()
            .map(|(id, name)| (*id, name.as_str()))
            .collect();
        let mut found = HashSet::new();
        while let Some(at) = open.pop() {
            // Taken out, so that a circle of `use`s ends.
            for led in through.remove(&at).unwrap_or_default() {
                found.insert((at.0, led.to_owned()));
                open.push((at.0, led));
            }
        }
        self.declared.extend(found);
    }

    /// The groups whose names a path in this one sees, the module's own first; `None` for too many.
    pub(crate) fn around(&self, id: GroupId) -> Option<Vec<GroupId>> {
        let mut out = Vec::new();
        let mut next = Some(id);
        let mut bind_something = 0;
        while let Some(at) = next.and_then(|id| self.nearest.get(id).copied()) {
            let one = self.all.get(at);
            bind_something += usize::from(one.is_some_and(|one| one.names.bind_something()));
            if bind_something > MAX_AROUND {
                return None;
            }
            out.push(at);
            next = one.and_then(|one| one.parent);
        }
        if out.last() != Some(&self.root(id)) {
            out.push(self.root(id));
        }
        out.reverse();
        Some(out)
    }

    pub(crate) fn is_declared(&self, id: GroupId, name: &str) -> bool {
        self.declared.contains(&(self.root(id), name.to_owned()))
    }

    /// Whether a `use` somewhere in the module gives the name to something else than the crate. The braces it
    /// stands in may be a block, or an arm of a macro such as `cfg_if!`.
    pub(crate) fn is_taken(&self, id: GroupId, name: &str) -> bool {
        self.taken.contains(&(self.root(id), name.to_owned()))
    }

    /// Whether an item or a `use` gives the name anywhere in the body, but for those of one group.
    pub(crate) fn is_named_beside(&self, name: &str, but: Option<GroupId>) -> bool {
        let mut held = self.named.get(name).into_iter().flatten();
        held.any(|one| Some(*one) != but)
    }
}

/// The names of the types and the constants in a `<…>` of an item.
fn parameters(tokens: &[TokenTree]) -> Vec<String> {
    let own = is_punct(tokens.first(), '<').then(|| generics(tokens));
    let length = own.flatten().unwrap_or(0);
    let tokens = tokens.get(..length).unwrap_or_default();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut before = None;
    for (at, token) in tokens.iter().enumerate() {
        let starts =
            depth == 1 && is_punct(Some(token), ',') || depth == 0 && is_punct(Some(token), '<');
        if is_punct(Some(token), '<') {
            depth += 1;
        } else if is_punct(Some(token), '>') && !is_punct(before, '-') && !is_punct(before, '=') {
            depth = depth.saturating_sub(1);
        }
        before = Some(token);
        if starts {
            let mut rest = tokens.get(at + 1..).unwrap_or_default();
            while let [hash, TokenTree::Group(_), beyond @ ..] = rest
                && is_punct(Some(hash), '#')
            {
                rest = beyond;
            }
            if is_word(rest.first(), "const") {
                rest = rest.get(1..).unwrap_or_default();
            }
            if let Some(TokenTree::Ident(name)) = rest.first() {
                out.push(name_of(name));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parameters_of_an_item_are_its_types_and_constants() {
        for (text, expected) in [
            ("<T>", &["T"][..]),
            (
                "<'a, T: A<B, C> + 'a, #[x] const N: usize, U = V<W>> X",
                &["T", "N", "U"],
            ),
            ("<F: Fn(A, B) -> C, G>", &["F", "G"]),
            ("<>", &[]),
            ("<T", &[]),
            ("(T)", &[]),
            ("() -> A<T>", &[]),
        ] {
            let tokens: proc_macro2::TokenStream = text.parse().unwrap();
            let tokens: Vec<TokenTree> = tokens.into_iter().collect();
            assert_eq!(parameters(&tokens), expected, "{text}");
        }
    }
}
