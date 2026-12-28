//! The rules that have a say in what was planted. A rule that has none reports nothing whatever is
//! written, so an `allowed` of it is no news.

use std::collections::BTreeSet;

use crate::kernel::js_regex::JsRegex;
use crate::kernel::paths;
use crate::kernel::walked::Entry;
use crate::modules::policy::domain::exports::CompiledExportRule;
use crate::modules::policy::domain::graph::CompiledGraph;
use crate::modules::policy::domain::imports::CompiledImportRule;
use crate::modules::policy::domain::members::{CompiledMemberRule, lists_of};
use crate::modules::policy::domain::patterns::{any_matches, first_from_match};
use crate::modules::policy::domain::structure::{
    CompiledStructure, FileKind, first_naming_match, owes, required_siblings_of,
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
    /// Every file that was planted, whether `check` judges it or not.
    pub planted: Vec<String>,
    /// Those it judged, or would have, that were taken away.
    pub removed: Vec<String>,
    /// What the strict folders judge of it, a file of any ending.
    pub held: Vec<Entry>,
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
            .chain(structure.lines.iter().map(|one| &one.name))
            .chain(graph.cycles.iter().map(|one| &one.name))
            .chain(graph.orphans.iter().map(|one| &one.name))
            .chain(graph.reach.iter().map(|one| &one.name))
            .map(String::as_str)
            .collect()
    }

    /// The files that a rule reads for these, whether a walk takes them in or not: those they require,
    /// and those that have to list their names.
    pub fn read_for(&self, walked: &[String]) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for file in walked {
            let parity = self.structure.parity.iter();
            for rule in parity.filter(|rule| owes(rule, file)) {
                out.extend(required_siblings_of(rule, file));
            }
            out.extend(lists_of(self.members, file));
        }
        out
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
        let mut take = |name: &str, asked: bool| {
            if asked {
                out.insert(name.to_owned());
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
            // A list that is planted or taken away is judged by each file whose names it has to list.
            let is_list =
                |list: &String| touched.planted.contains(list) || touched.removed.contains(list);
            let one = std::slice::from_ref(rule);
            let mut walked = touched.walked.iter();
            let listed = rule.listed_in.is_some()
                && walked.any(|file| lists_of(one, file).iter().any(is_list));
            take(&rule.name, read(&rule.from) || listed);
        }
        for rule in self.surface {
            take(&rule.name, read(&rule.from));
        }
        for file in &touched.written {
            if let Some(placed) = self.structure.placed(file, FileKind::Source) {
                take(placed.rule, true);
            }
        }
        for entry in &touched.held {
            if let Some(placed) = self.structure.placed_entry(entry) {
                take(placed.rule, true);
            }
        }
        for rule in &self.structure.parity {
            // What is planted in the place of a file that some other asks for is judged where the rule
            // says what it must hold.
            let planted: &[String] = if rule.content.is_some() {
                &touched.planted
            } else {
                &[]
            };
            let mut judged = touched
                .walked
                .iter()
                .filter(|one| any_matches(&rule.file, one));
            let is_wanted = !(touched.removed.is_empty() && planted.is_empty())
                && judged.any(|file| {
                    let wanted = required_siblings_of(rule, file);
                    let mut wanted = wanted.iter();
                    wanted.any(|one| touched.removed.contains(one) || planted.contains(one))
                });
            take(&rule.name, is_wanted || written(&rule.file));
        }
        for rule in &self.structure.lines {
            take(&rule.name, written(&rule.file));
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

#[cfg(test)]
mod tests {
    use crate::modules::manifest::domain::rules::StructureConfig;
    use crate::modules::policy::domain::structure::{
        CompiledStructure, FileKind, compile_structure,
    };

    fn structure() -> CompiledStructure {
        let folder = |name: &str, at: &str| {
            serde_json::json!({
                "name": name, "message": "m", "probe": { "path": "src/a/zz.ts" },
                "folder": at, "files": ["\\.ts$"],
            })
        };
        let config: StructureConfig = serde_json::from_value(serde_json::json!({
            "roots": [{ "name": "src/taxonomy", "message": "m", "probe": { "path": "src/z/zz.ts" }, "path": "^src/" }],
            "folders": [folder("src/layout", "^src$"), folder("src/other", "^src$")],
            "parity": [],
            "naming": [],
        }))
        .unwrap();
        compile_structure(&config).unwrap()
    }

    #[test]
    fn the_one_layout_rule_that_would_report_a_file_has_a_say_in_it() {
        let structure = structure();
        let over = |file: &str| structure.placed(file, FileKind::Source).map(|one| one.rule);
        assert_eq!(over("src/z.ts"), Some("src/layout"));
        assert_eq!(over("src/deep/z.ts"), Some("src/taxonomy"));
        assert_eq!(over("lib/z.ts"), None);
    }
}
