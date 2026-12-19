//! The `graph` family, compiled. Evaluation over the repository's import graph is #168's; the
//! judgements here are what a rule's synthetic probe graph needs.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::kernel::errors::PatternInvalid;
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{GraphConfig, GraphProbe};
use crate::modules::policy::domain::patterns::{any_matches, compile_patterns};

#[derive(Debug, Clone)]
pub struct CompiledGraphCycleRule {
    pub name: String,
    pub message: String,
    pub within: Vec<JsRegex>,
    pub within_not: Vec<JsRegex>,
    pub probe: GraphProbe,
}

#[derive(Debug, Clone)]
pub struct CompiledGraphOrphanRule {
    pub name: String,
    pub message: String,
    pub within: Vec<JsRegex>,
    pub within_not: Vec<JsRegex>,
    pub entry: Vec<JsRegex>,
    pub probe: GraphProbe,
}

#[derive(Debug, Clone)]
pub struct CompiledGraphReachRule {
    pub name: String,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<JsRegex>,
    pub to: Vec<JsRegex>,
    pub to_not: Vec<JsRegex>,
    pub via: Vec<JsRegex>,
    pub probe: GraphProbe,
}

#[derive(Debug, Clone, Default)]
pub struct CompiledGraph {
    pub cycles: Vec<CompiledGraphCycleRule>,
    pub orphans: Vec<CompiledGraphOrphanRule>,
    pub reach: Vec<CompiledGraphReachRule>,
}

pub fn compile_graph_rules(config: &GraphConfig) -> Result<CompiledGraph, PatternInvalid> {
    let cycles = config
        .cycles
        .iter()
        .map(|rule| {
            Ok(CompiledGraphCycleRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                within: compile_patterns(&rule.name, "within", Some(&rule.within))?,
                within_not: compile_patterns(&rule.name, "withinNot", rule.within_not.as_ref())?,
                probe: rule.probe.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    let orphans = config
        .orphans
        .iter()
        .map(|rule| {
            Ok(CompiledGraphOrphanRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                within: compile_patterns(&rule.name, "within", Some(&rule.within))?,
                within_not: compile_patterns(&rule.name, "withinNot", rule.within_not.as_ref())?,
                entry: compile_patterns(&rule.name, "entry", Some(&rule.entry))?,
                probe: rule.probe.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    let reach = config
        .reach
        .iter()
        .map(|rule| {
            Ok(CompiledGraphReachRule {
                name: rule.name.clone(),
                message: rule.message.clone(),
                from: compile_patterns(&rule.name, "from", Some(&rule.from))?,
                from_not: compile_patterns(&rule.name, "fromNot", rule.from_not.as_ref())?,
                to: compile_patterns(&rule.name, "to", Some(&rule.to))?,
                to_not: compile_patterns(&rule.name, "toNot", rule.to_not.as_ref())?,
                via: compile_patterns(&rule.name, "via", rule.via.as_ref())?,
                probe: rule.probe.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    Ok(CompiledGraph {
        cycles,
        orphans,
        reach,
    })
}

/// A graph: its files, sorted, and each file's targets.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    pub files: Vec<String>,
    pub edges: BTreeMap<String, Vec<String>>,
}

/// `graphOf`: a probe's synthetic graph.
pub fn graph_of(probe: &GraphProbe) -> Graph {
    let mut files: BTreeSet<String> = probe.files.iter().flatten().cloned().collect();
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (from, to) in &probe.edges {
        files.insert(from.clone());
        files.insert(to.clone());
        edges.entry(from.clone()).or_default().push(to.clone());
    }
    Graph {
        files: files.into_iter().collect(),
        edges,
    }
}

fn neighbours<'g>(graph: &'g Graph, file: &str) -> Vec<&'g String> {
    let mut out: Vec<&String> = graph.edges.get(file).into_iter().flatten().collect();
    out.sort();
    out
}

fn reachable(graph: &Graph, from: &str, members: &BTreeSet<&str>) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([from.to_owned()]);
    while let Some(node) = queue.pop_front() {
        for target in neighbours(graph, &node) {
            if members.contains(target.as_str()) && seen.insert(target.clone()) {
                queue.push_back(target.clone());
            }
        }
    }
    seen
}

/// Whether the in-scope subgraph holds a cycle (a file that reaches itself).
pub fn reports_cycle(rule: &CompiledGraphCycleRule, graph: &Graph) -> bool {
    let members: BTreeSet<&str> = graph
        .files
        .iter()
        .filter(|file| any_matches(&rule.within, file) && !any_matches(&rule.within_not, file))
        .map(String::as_str)
        .collect();
    members
        .iter()
        .any(|file| reachable(graph, file, &members).contains(*file))
}

pub fn reports_orphan(rule: &CompiledGraphOrphanRule, graph: &Graph) -> bool {
    let imported: BTreeSet<&String> = graph.edges.values().flatten().collect();
    graph.files.iter().any(|file| {
        any_matches(&rule.within, file)
            && !any_matches(&rule.within_not, file)
            && !any_matches(&rule.entry, file)
            && !imported.contains(file)
    })
}

pub fn reports_reach(rule: &CompiledGraphReachRule, graph: &Graph) -> bool {
    graph.files.iter().any(|origin| {
        if !any_matches(&rule.from, origin) || any_matches(&rule.from_not, origin) {
            return false;
        }
        let mut seen = BTreeSet::from([origin.clone()]);
        let mut queue = VecDeque::from([origin.clone()]);
        while let Some(node) = queue.pop_front() {
            for target in neighbours(graph, &node) {
                if seen.contains(target) || any_matches(&rule.via, target) {
                    continue;
                }
                seen.insert(target.clone());
                if any_matches(&rule.to, target) && !any_matches(&rule.to_not, target) {
                    return true;
                }
                queue.push_back(target.clone());
            }
        }
        false
    })
}

pub fn graph_rules_failing_their_probe(rules: &CompiledGraph) -> Vec<String> {
    let cycles = rules
        .cycles
        .iter()
        .filter(|rule| !reports_cycle(rule, &graph_of(&rule.probe)));
    let orphans = rules
        .orphans
        .iter()
        .filter(|rule| !reports_orphan(rule, &graph_of(&rule.probe)));
    let reach = rules
        .reach
        .iter()
        .filter(|rule| !reports_reach(rule, &graph_of(&rule.probe)));
    cycles
        .map(|rule| rule.name.clone())
        .chain(orphans.map(|rule| rule.name.clone()))
        .chain(reach.map(|rule| rule.name.clone()))
        .collect()
}
