//! The rules that have a say in what was planted. A rule that has none reports nothing whatever is
//! written, so an `allowed` of it is no news.

use std::collections::BTreeSet;

use crate::kernel::js_regex::JsRegex;
use crate::kernel::paths;
use crate::modules::policy::domain::exports::CompiledExportRule;
use crate::modules::policy::domain::graph::CompiledGraph;
use crate::modules::policy::domain::imports::CompiledImportRule;
use crate::modules::policy::domain::members::CompiledMemberRule;
use crate::modules::policy::domain::patterns::{any_matches, first_from_match};
use crate::modules::policy::domain::structure::{
    CompiledStructure, first_naming_match, required_siblings_of,
};
use crate::modules::policy::domain::surface::CompiledSurfaceRule;

/// The rules of the core's families.
#[derive(Clone, Copy)]
pub struct CoreRules<'p> {
    pub imports: &'p [CompiledImportRule],
    pub exports: &'p [CompiledExportRule],
    pub members: &'p [CompiledMemberRule],
    pub surface: &'p [CompiledSurfaceRule],
    pub structure: &'p CompiledStructure,
    pub graph: &'p CompiledGraph,
}

/// What of a tree a plant touched. An entry that plants nothing asks about the whole of it.
#[derive(Debug, Clone, Default)]
pub struct Touched {
    /// The files `check` judges that were planted.
    pub written: Vec<String>,
    /// Those of them that a language pack reads: the only ones with imports, names or a surface.
    pub read: Vec<String>,
    /// Those it judged, or would have, that were taken away.
    pub removed: Vec<String>,
    /// Every file it judges in the tree as planted.
    pub walked: Vec<String>,
}

impl CoreRules<'_> {
    pub fn names(&self) -> BTreeSet<&str> {
        let (structure, graph) = (self.structure, self.graph);
        let imports = self.imports.iter().map(|one| &one.name);
        imports
            .chain(self.exports.iter().map(|one| &one.name))
            .chain(self.members.iter().map(|one| &one.name))
            .chain(self.surface.iter().map(|one| &one.name))
            .chain(structure.roots.iter().map(|one| &one.name))
            .chain(structure.folders.iter().map(|one| &one.name))
            .chain(structure.parity.iter().map(|one| &one.name))
            .chain(structure.naming.iter().map(|one| &one.name))
            .chain(graph.cycles.iter().map(|one| &one.name))
            .chain(graph.orphans.iter().map(|one| &one.name))
            .chain(graph.reach.iter().map(|one| &one.name))
            .map(String::as_str)
            .collect()
    }

    /// The rules that select a file that was planted, or that make an exception of one. An allowlist
    /// makes none: a file it leaves alone is under a narrower one. What only a look past the file
    /// can tell, a missing sibling or a graph, is asked of a file taken away too.
    pub fn asked(&self, touched: &Touched) -> BTreeSet<&str> {
        let written = |scope: &[JsRegex]| touched.written.iter().any(|one| any_matches(scope, one));
        let read = |scope: &[JsRegex]| touched.read.iter().any(|one| any_matches(scope, one));
        let removed = |scope: &[JsRegex]| touched.removed.iter().any(|one| any_matches(scope, one));
        let either = |scope: &[JsRegex]| read(scope) || removed(scope);
        let mut out = BTreeSet::new();
        let mut take = |name: &'_ String, asked: bool| {
            if asked {
                out.insert(name.clone());
            }
        };
        for rule in self.imports {
            let governed = touched.read.iter().any(|file| {
                first_from_match(&rule.from, &rule.from_not, file).is_some()
                    || (rule.allowances.is_empty() && any_matches(&rule.from, file))
            });
            take(&rule.name, governed);
        }
        for rule in self.exports {
            take(&rule.name, read(&rule.from));
        }
        for rule in self.members {
            take(&rule.name, read(&rule.from));
        }
        for rule in self.surface {
            take(&rule.name, read(&rule.from));
        }
        for rule in &self.structure.roots {
            take(&rule.name, written(&rule.path));
        }
        for rule in &self.structure.folders {
            let mut folders = touched.written.iter().map(|one| folder_of(one));
            take(
                &rule.name,
                folders.any(|one| any_matches(&rule.folder, one)),
            );
        }
        for rule in &self.structure.parity {
            let mut judged = touched
                .walked
                .iter()
                .filter(|one| any_matches(&rule.file, one));
            let lacks = !touched.removed.is_empty()
                && judged.any(|file| {
                    let wanted = required_siblings_of(rule, file);
                    wanted.iter().any(|one| touched.removed.contains(one))
                });
            take(&rule.name, lacks || written(&rule.file));
        }
        for rule in &self.structure.naming {
            let mut files = touched.written.iter();
            let named = files.any(|file| {
                any_matches(&rule.file_not, file) || first_naming_match(rule, file).is_some()
            });
            take(&rule.name, named);
        }
        for rule in &self.graph.cycles {
            take(&rule.name, either(&rule.within));
        }
        for rule in &self.graph.orphans {
            take(&rule.name, either(&rule.within));
        }
        for rule in &self.graph.reach {
            take(&rule.name, either(&rule.from) || either(&rule.to));
        }
        let all = self.names();
        all.into_iter().filter(|one| out.contains(*one)).collect()
    }
}

/// The folder a structure rule matches, `""` at the root.
fn folder_of(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// Whether a file is under one of the roots `check` would be given.
pub fn is_under(roots: &[String], file: &str) -> bool {
    roots.iter().any(|root| {
        let root = paths::normalize(root);
        root == "."
            || root == file
            || file
                .strip_prefix(&root)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}
