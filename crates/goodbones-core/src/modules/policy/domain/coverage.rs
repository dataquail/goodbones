//! How much of the tree the policy reaches (`packages/core/src/core/coverage.ts`): per family, the
//! files it reaches; the residue no family reaches; and the vacant nodes no file reaches.
//!
//! A probe proves a rule can fire. This is the other question: does the tree reach the files? A
//! policy that is 40% silence looks exactly like one that is 100% enforced, until counted.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::{IndexMap, IndexSet};

use crate::kernel::js_regex::JsRegex;
use crate::kernel::ordering::compare_utf16;
use crate::modules::manifest::domain::rules::AllowanceKind;
use crate::modules::policy::domain::coverage_family::CoverageFamily;
use crate::modules::policy::domain::graph::CompiledGraph;
use crate::modules::policy::domain::imports::CompiledImportRule;
use crate::modules::policy::domain::members::CompiledMemberRule;
use crate::modules::policy::domain::patterns::{Pattern, any_matches, first_from_match};
use crate::modules::policy::domain::report::{Residue, SnapshotVacancy};
use crate::modules::policy::domain::structure::{CompiledStructure, owes};
use crate::modules::policy::domain::surface::CompiledSurfaceRule;

/// `OPEN_LAYOUT`: the pattern `layout: open` lowers a folder's files to.
pub const OPEN_LAYOUT: &str = "^.*$";

/// The rules coverage reads.
#[derive(Debug, Clone, Copy)]
pub struct CoverageInputs<'a> {
    pub imports: &'a [CompiledImportRule],
    pub structure: &'a CompiledStructure,
    pub members: &'a [CompiledMemberRule],
    pub surface: &'a [CompiledSurfaceRule],
    pub graph: &'a CompiledGraph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FamilyCoverage {
    pub covered: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructureCoverage {
    /// Its folder's files are listed by name.
    pub enumerated: usize,
    /// Its folder is claimed, and admits any name.
    pub open: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub files: usize,
    pub imports: FamilyCoverage,
    pub structure: StructureCoverage,
    pub members: FamilyCoverage,
    pub surface: FamilyCoverage,
    pub graph: FamilyCoverage,
}

impl Coverage {
    /// What a family covers: for structure, the enumerated folders only.
    pub fn covered(&self, family: CoverageFamily) -> usize {
        match family {
            CoverageFamily::Imports => self.imports.covered,
            CoverageFamily::Structure => self.structure.enumerated,
            CoverageFamily::Members => self.members.covered,
            CoverageFamily::Surface => self.surface.covered,
            CoverageFamily::Graph => self.graph.covered,
        }
    }
}

/// How a folder rule claims a file's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructureReach {
    Enumerated,
    Open,
}

/// Which families reach one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub file: String,
    pub imports: bool,
    pub structure: Option<StructureReach>,
    pub members: bool,
    pub surface: bool,
    pub graph: bool,
}

/// An allowlist names no `to`: it fires when the target matches none of its `toNot`. Only an
/// allowlist bounds a file.
fn is_allowlist(rule: &CompiledImportRule) -> bool {
    rule.to.is_empty() && !rule.to_not.is_empty()
}

/// The folder of a repo-relative file, `""` at the root.
fn dirname_of(file: &str) -> &str {
    file.rfind('/').and_then(|at| file.get(..at)).unwrap_or("")
}

fn selects(from: &[JsRegex], from_not: &[Pattern], file: &str) -> bool {
    first_from_match(from, from_not, file).is_some()
}

/// `reachOf`: which families reach each file.
pub fn reach_of(policy: CoverageInputs<'_>, files: &[String]) -> Vec<Reach> {
    let allowlists: Vec<&CompiledImportRule> = policy
        .imports
        .iter()
        .filter(|rule| is_allowlist(rule))
        .collect();
    files
        .iter()
        .map(|file| {
            let folder = dirname_of(file);
            let governing: Vec<_> = policy
                .structure
                .folders
                .iter()
                .filter(|rule| any_matches(&rule.folder, folder))
                .collect();
            let structure = if governing.is_empty() {
                None
            } else if governing.iter().all(|rule| {
                rule.files
                    .iter()
                    .any(|pattern| pattern.source() == OPEN_LAYOUT)
            }) {
                Some(StructureReach::Open)
            } else {
                Some(StructureReach::Enumerated)
            };
            Reach {
                file: file.clone(),
                imports: allowlists
                    .iter()
                    .any(|rule| selects(&rule.from, &rule.from_not, file)),
                structure,
                members: policy
                    .members
                    .iter()
                    .any(|rule| selects(&rule.from, &rule.from_not, file)),
                surface: policy
                    .surface
                    .iter()
                    .any(|rule| selects(&rule.from, &rule.from_not, file)),
                graph: policy
                    .graph
                    .cycles
                    .iter()
                    .map(|rule| (&rule.within, &rule.within_not))
                    .chain(
                        policy
                            .graph
                            .orphans
                            .iter()
                            .map(|rule| (&rule.within, &rule.within_not)),
                    )
                    .any(|(within, within_not)| {
                        any_matches(within, file) && !any_matches(within_not, file)
                    }),
            }
        })
        .collect()
}

/// `coverageOf`.
pub fn coverage_of(policy: CoverageInputs<'_>, files: &[String]) -> Coverage {
    let reach = reach_of(policy, files);
    let count = |is: &dyn Fn(&Reach) -> bool| reach.iter().filter(|one| is(one)).count();
    let total = files.len();
    Coverage {
        files: total,
        imports: FamilyCoverage {
            covered: count(&|one| one.imports),
            total,
        },
        structure: StructureCoverage {
            enumerated: count(&|one| one.structure == Some(StructureReach::Enumerated)),
            open: count(&|one| one.structure == Some(StructureReach::Open)),
            total,
        },
        members: FamilyCoverage {
            covered: count(&|one| one.members),
            total,
        },
        surface: FamilyCoverage {
            covered: count(&|one| one.surface),
            total,
        },
        graph: FamilyCoverage {
            covered: count(&|one| one.graph),
            total,
        },
    }
}

/// `residueOf`: the files no family reaches (a file in an open folder under no allowlist is
/// residue: claimed, not policed), and the topmost folders wholly made of them.
pub fn residue_of(policy: CoverageInputs<'_>, files: &[String]) -> Residue {
    let mut unreached: Vec<String> = reach_of(policy, files)
        .into_iter()
        .filter(|one| {
            !one.imports
                && one.structure != Some(StructureReach::Enumerated)
                && !one.members
                && !one.surface
                && !one.graph
        })
        .map(|one| one.file)
        .collect();
    unreached.sort_by(|left, right| compare_utf16(left, right));
    let folders = folders_wholly_in(&unreached, files);
    Residue {
        files: unreached,
        folders,
    }
}

/// Every ancestor folder of a file, nearest first, the root excluded.
fn ancestors_of(file: &str) -> Vec<&str> {
    let mut folders = Vec::new();
    let mut folder = dirname_of(file);
    while !folder.is_empty() {
        folders.push(folder);
        folder = dirname_of(folder);
    }
    folders
}

/// The topmost folders every walked file of which is in `subset`.
fn folders_wholly_in(subset: &[String], files: &[String]) -> Vec<String> {
    let mut walked: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        for folder in ancestors_of(file) {
            *walked.entry(folder).or_default() += 1;
        }
    }
    let mut in_subset: BTreeMap<&str, usize> = BTreeMap::new();
    for file in subset {
        for folder in ancestors_of(file) {
            *in_subset.entry(folder).or_default() += 1;
        }
    }
    let mut whole: Vec<&str> = in_subset
        .into_iter()
        .filter(|(folder, count)| walked.get(folder) == Some(count))
        .map(|(folder, _)| folder)
        .collect();
    whole.sort_by(|left, right| compare_utf16(left, right));
    whole
        .iter()
        .filter(|folder| {
            !whole.iter().any(|other| {
                other != *folder
                    && folder
                        .strip_prefix(*other)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        .map(|folder| (*folder).to_owned())
        .collect()
}

/// `vacantNodesOf`: the nodes whose allowances no live rule carries. A node's allowlist is
/// inherited by every descendant's rule, so a node is live while any rule carrying its
/// allowances selects a walked file.
pub fn vacant_nodes_of(rules: &[CompiledImportRule], files: &[String]) -> BTreeSet<String> {
    let mut declaring = IndexSet::new();
    let mut reached = BTreeSet::new();
    for rule in rules {
        if rule.allowances.is_empty() {
            continue;
        }
        let live = files
            .iter()
            .any(|file| selects(&rule.from, &rule.from_not, file));
        for allowance in &rule.allowances {
            declaring.insert(allowance.node.clone());
            if live {
                reached.insert(allowance.node.clone());
            }
        }
    }
    declaring
        .into_iter()
        .filter(|node| !reached.contains(node))
        .collect()
}

pub fn allowance_kind_str(kind: AllowanceKind) -> &'static str {
    match kind {
        AllowanceKind::Allow => "allow",
        AllowanceKind::External => "external",
    }
}

/// `vacancyOf`: every vacant node with how many distinct entries it wrote, in the order the
/// allowlists declared them.
pub fn vacancy_of(rules: &[CompiledImportRule], files: &[String]) -> Vec<SnapshotVacancy> {
    let vacant = vacant_nodes_of(rules, files);
    let mut entries: IndexMap<&str, BTreeSet<String>> = IndexMap::new();
    for rule in rules {
        for allowance in &rule.allowances {
            if !vacant.contains(&allowance.node) {
                continue;
            }
            entries
                .entry(allowance.node.as_str())
                .or_default()
                .insert(format!(
                    "{} {}",
                    allowance_kind_str(allowance.kind),
                    allowance.entry
                ));
        }
    }
    entries
        .into_iter()
        .map(|(node, written)| SnapshotVacancy {
            node: node.to_owned(),
            allowances: written.len(),
            ..SnapshotVacancy::default()
        })
        .collect()
}

/// The node of a place, `<node>/<family>-<index>`.
fn node_of<'p>(place: &'p str, family: &str) -> &'p str {
    place
        .rsplit_once(&format!("/{family}-"))
        .map_or(place, |(node, _)| node)
}

/// Every entry of `requires`, and then of `lines`, that is about no walked file, each in the order the
/// manifest has them.
pub fn vacant_entries_of(structure: &CompiledStructure, files: &[String]) -> Vec<SnapshotVacancy> {
    let entries = structure.parity.iter().filter(|rule| rule.from_root);
    let requires = entries
        .filter(|rule| !files.iter().any(|file| owes(rule, file)))
        .map(|rule| SnapshotVacancy {
            node: node_of(&rule.place, "requires").to_owned(),
            allowances: 0,
            requires: Some(rule.place.clone()),
            ..SnapshotVacancy::default()
        });
    let ceilings = structure.lines.iter();
    let lines = ceilings
        .filter(|rule| !files.iter().any(|file| rule.selects(file)))
        .map(|rule| SnapshotVacancy {
            node: rule.node.clone(),
            lines: Some(rule.place.clone()),
            ..SnapshotVacancy::default()
        });
    requires.chain(lines).collect()
}

/// Every entry of `members` and of `surface` whose `files` select no walked file that its `except`
/// leaves in, in the order the manifest has them. One without `files` is about its node.
pub fn vacant_files_of(rules: CoverageInputs<'_>, files: &[String]) -> Vec<SnapshotVacancy> {
    let is_vacant = |of_files: bool, from: &[JsRegex], from_not: &[Pattern]| {
        of_files && !files.iter().any(|file| selects(from, from_not, file))
    };
    let members = rules
        .members
        .iter()
        .filter(|rule| is_vacant(rule.of_files, &rule.from, &rule.from_not))
        .map(|rule| SnapshotVacancy {
            node: rule.node.clone().unwrap_or_default(),
            members: Some(rule.place.clone()),
            ..SnapshotVacancy::default()
        });
    let surface = rules
        .surface
        .iter()
        .filter(|rule| is_vacant(rule.of_files, &rule.from, &rule.from_not))
        .map(|rule| SnapshotVacancy {
            node: rule.node.clone().unwrap_or_default(),
            surface: Some(rule.place.clone()),
            ..SnapshotVacancy::default()
        });
    members.chain(surface).collect()
}

/// Every rule of `graph` that can report nothing over the walked files, by the key that selects none of
/// them. Its probe does not show that: it is a graph made of the rule's own patterns.
pub fn vacant_graph_rules_of(graph: &CompiledGraph, files: &[String]) -> Vec<SnapshotVacancy> {
    let selects = |of: &[JsRegex], not: &[JsRegex]| {
        files
            .iter()
            .any(|file| any_matches(of, file) && !any_matches(not, file))
    };
    let cycles = graph.cycles.iter().map(|rule| {
        (
            "graph.cycles.within",
            &rule.name,
            selects(&rule.within, &rule.within_not),
        )
    });
    let orphans = graph.orphans.iter().map(|rule| {
        (
            "graph.orphans.within",
            &rule.name,
            selects(&rule.within, &rule.within_not),
        )
    });
    // Where the rule selects no file at all, that is what is said.
    let knows_targets = |file: &str| {
        let mut scopes = graph.target_scopes.iter();
        scopes
            .find(|one| one.files.test(file))
            .is_some_and(|one| one.knows_targets)
    };
    let targets = graph.orphans.iter().filter(|rule| rule.build_targets);
    let targets = targets.map(|rule| {
        let mut selected = files
            .iter()
            .filter(|file| any_matches(&rule.within, file) && !any_matches(&rule.within_not, file))
            .peekable();
        let known = selected.peek().is_none() || selected.any(|file| knows_targets(file));
        ("graph.orphans.buildTargets", &rule.name, known)
    });
    let reach = graph.reach.iter().flat_map(|rule| {
        [
            (
                "graph.reach.from",
                &rule.name,
                selects(&rule.from, &rule.from_not),
            ),
            (
                "graph.reach.to",
                &rule.name,
                selects(&rule.to, &rule.to_not),
            ),
        ]
    });
    cycles
        .chain(orphans)
        .chain(targets)
        .chain(reach)
        .filter(|(_, _, selects)| !selects)
        .map(|(key, name, _)| SnapshotVacancy {
            node: key.to_owned(),
            allowances: 0,
            graph: Some(name.clone()),
            ..SnapshotVacancy::default()
        })
        .collect()
}

/// `countedFiles`: every walked file but those under a pattern `limits.outside` names.
pub fn counted_files(files: &[String], outside: &[JsRegex]) -> Vec<String> {
    files
        .iter()
        .filter(|file| !any_matches(outside, file))
        .cloned()
        .collect()
}

/// `fractionOf`: an empty tree is wholly covered.
pub fn fraction_of(covered: usize, total: usize) -> f64 {
    if total == 0 {
        1.0
    } else {
        covered as f64 / total as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::manifest::domain::rules::{GraphConfig, StructureConfig};
    use crate::modules::policy::domain::graph::compile_graph_rules;
    use crate::modules::policy::domain::structure::compile_structure;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|one| (*one).to_owned()).collect()
    }

    #[test]
    fn the_residue_names_the_topmost_folders_wholly_unreached() {
        let structure = compile_structure(&StructureConfig::default()).unwrap();
        let graph = compile_graph_rules(&GraphConfig::default()).unwrap();
        let inputs = CoverageInputs {
            imports: &[],
            structure: &structure,
            members: &[],
            surface: &[],
            graph: &graph,
        };
        let walked = files(&["b/z.ts", "a/x/1.ts", "a/y/2.ts", "root.ts"]);
        let residue = residue_of(inputs, &walked);
        assert_eq!(residue.files, ["a/x/1.ts", "a/y/2.ts", "b/z.ts", "root.ts"]);
        assert_eq!(residue.folders, ["a", "b"]);
        let coverage = coverage_of(inputs, &[]);
        assert_eq!(coverage.files, 0);
        assert!((fraction_of(0, 0) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_folder_is_not_wholly_residue_beside_a_sibling_prefix() {
        // `ab/` is not under `a/`.
        assert_eq!(
            folders_wholly_in(
                &files(&["a/1.ts", "ab/2.ts"]),
                &files(&["a/1.ts", "ab/2.ts"])
            ),
            ["a", "ab"]
        );
    }
}
