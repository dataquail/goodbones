//! The `graph` family (`packages/core/src/core/graph.ts`): compiled, evaluated over the
//! repository's import graph, and judged on its own synthetic probe graph by the same evaluators.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use indexmap::IndexSet;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::SourceFacts;
use crate::kernel::js_regex::JsRegex;
use crate::kernel::ordering::compare_utf16;
use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::manifest::domain::rules::{GraphConfig, GraphProbe};
use crate::modules::policy::domain::patterns::{any_matches, compile_patterns};
use crate::ports::{DependencyKind, ModuleResolver};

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
    pub build_targets: bool,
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
    pub target_scopes: Vec<TargetScope>,
}

/// A resolve scope, and whether its language knows the files a build starts at. The first that
/// covers a file decides, as it does what reads one.
#[derive(Debug, Clone)]
pub struct TargetScope {
    pub files: JsRegex,
    pub knows_targets: bool,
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
                build_targets: rule.build_targets,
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
        target_scopes: Vec::new(),
    })
}

/// A graph: its files, sorted, and each file's targets.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    pub files: Vec<String>,
    pub edges: BTreeMap<String, Vec<String>>,
    /// Those of the files that a build starts at.
    pub build_targets: BTreeSet<String>,
}

/// `buildGraph`: every walked file, and the walked files each resolves to. An external, a
/// builtin, a file outside the walk and an edge nobody can resolve are not in it: the first three
/// are not the repository's shape, and the last is reported by `check` on its own.
pub fn build_graph<S: Borrow<SourceFacts>>(
    files: &[String],
    resolver: &dyn ModuleResolver,
    mut facts_of: impl FnMut(&str) -> S,
) -> Graph {
    let known: HashSet<&str> = files.iter().map(String::as_str).collect();
    let mut edges = BTreeMap::new();
    for file in files {
        let held = facts_of(file);
        let facts: &SourceFacts = held.borrow();
        let mut targets: IndexSet<String> = IndexSet::new();
        for specifier in &facts.specifiers {
            if let Ok(target) = resolver.resolve(file, specifier)
                && target.kind == DependencyKind::Local
                && known.contains(target.path.as_str())
            {
                targets.insert(target.path);
            }
        }
        edges.insert(file.clone(), targets.into_iter().collect());
    }
    Graph {
        files: files.to_vec(),
        edges,
        build_targets: targets_among(files, resolver),
    }
}

/// Those of `files` that a build starts at.
pub fn targets_among(files: &[String], resolver: &dyn ModuleResolver) -> BTreeSet<String> {
    let targets = files.iter().filter(|file| resolver.is_build_target(file));
    targets.cloned().collect()
}

/// `graphOf`: a probe's synthetic graph, in which no build starts at a file.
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
        build_targets: BTreeSet::new(),
    }
}

fn neighbours<'g>(graph: &'g Graph, file: &str) -> Vec<&'g String> {
    let mut out: Vec<&String> = graph.edges.get(file).into_iter().flatten().collect();
    out.sort_by(|left, right| compare_utf16(left, right));
    out
}

fn imports_itself(graph: &Graph, file: &str) -> bool {
    graph
        .edges
        .get(file)
        .is_some_and(|targets| targets.iter().any(|target| target == file))
}

/// One frame of the depth-first walk: a node, its sorted neighbours, and how many it has seen.
struct Frame<'g> {
    node: &'g str,
    targets: Vec<&'g String>,
    next: usize,
}

/// Tarjan's strongly connected components over the subgraph `nodes` spans, each sorted, in the
/// order the oracle's recursive walk completes them: roots in sorted order, neighbours sorted.
/// Iterative, so a deep import chain cannot exhaust the stack.
fn strongly_connected<'g>(nodes: &[&'g String], graph: &'g Graph) -> Vec<Vec<String>> {
    let members: HashSet<&str> = nodes.iter().map(|one| one.as_str()).collect();
    let mut index: HashMap<&'g str, usize> = HashMap::new();
    let mut low: HashMap<&'g str, usize> = HashMap::new();
    let mut on_stack: HashSet<&'g str> = HashSet::new();
    let mut stack: Vec<&'g str> = Vec::new();
    let mut components = Vec::new();
    let mut next = 0;

    let mut roots: Vec<&'g String> = nodes.to_vec();
    roots.sort_by(|left, right| compare_utf16(left, right));

    for root in roots {
        if index.contains_key(root.as_str()) {
            continue;
        }
        let mut frames: Vec<Frame<'g>> = Vec::new();
        let mut enter = |node: &'g str,
                         frames: &mut Vec<Frame<'g>>,
                         index: &mut HashMap<&'g str, usize>,
                         low: &mut HashMap<&'g str, usize>,
                         stack: &mut Vec<&'g str>,
                         on_stack: &mut HashSet<&'g str>| {
            index.insert(node, next);
            low.insert(node, next);
            next += 1;
            stack.push(node);
            on_stack.insert(node);
            frames.push(Frame {
                node,
                targets: neighbours(graph, node),
                next: 0,
            });
        };
        enter(
            root,
            &mut frames,
            &mut index,
            &mut low,
            &mut stack,
            &mut on_stack,
        );
        while let Some(frame) = frames.last_mut() {
            let node = frame.node;
            if let Some(target) = frame.targets.get(frame.next).copied() {
                frame.next += 1;
                let target = target.as_str();
                if !members.contains(target) {
                    continue;
                }
                if !index.contains_key(target) {
                    enter(
                        target,
                        &mut frames,
                        &mut index,
                        &mut low,
                        &mut stack,
                        &mut on_stack,
                    );
                } else if on_stack.contains(target) {
                    let lowest = low
                        .get(node)
                        .copied()
                        .unwrap_or(0)
                        .min(index.get(target).copied().unwrap_or(0));
                    low.insert(node, lowest);
                }
                continue;
            }
            // Every neighbour seen: close the node, and hand its low link to its parent.
            frames.pop();
            let node_low = low.get(node).copied().unwrap_or(0);
            if let Some(parent) = frames.last() {
                let lowest = low.get(parent.node).copied().unwrap_or(0).min(node_low);
                low.insert(parent.node, lowest);
            }
            if Some(node_low) == index.get(node).copied() {
                let mut component = Vec::new();
                while let Some(popped) = stack.pop() {
                    on_stack.remove(popped);
                    component.push(popped.to_owned());
                    if popped == node {
                        break;
                    }
                }
                component.sort_by(|left, right| compare_utf16(left, right));
                components.push(component);
            }
        }
    }
    components
}

fn is_cycle(component: &[String], graph: &Graph) -> bool {
    match component {
        [] => false,
        [only] => imports_itself(graph, only),
        _ => true,
    }
}

/// `cyclesIn`: every cycle in the graph, each as its sorted member set.
pub fn cycles_in(graph: &Graph) -> Vec<Vec<String>> {
    let nodes: Vec<&String> = graph.files.iter().collect();
    strongly_connected(&nodes, graph)
        .into_iter()
        .filter(|component| is_cycle(component, graph))
        .collect()
}

/// `heightOf`: how far each file stands above a leaf, measured over the strongly connected
/// components, so the members of a cycle share one height.
pub fn height_of(graph: &Graph) -> HashMap<String, usize> {
    let nodes: Vec<&String> = graph.files.iter().collect();
    let components = strongly_connected(&nodes, graph);
    let mut component_of: HashMap<&str, usize> = HashMap::new();
    for (at, component) in components.iter().enumerate() {
        for file in component {
            component_of.insert(file, at);
        }
    }
    // Tarjan completes a component only after every component it reaches, so each one's
    // successors are measured before it.
    let mut heights: Vec<usize> = Vec::with_capacity(components.len());
    for (at, component) in components.iter().enumerate() {
        let mut tallest: Option<usize> = None;
        for file in component {
            for target in neighbours(graph, file) {
                if let Some(other) = component_of.get(target.as_str()).copied()
                    && other != at
                    && let Some(height) = heights.get(other).copied()
                {
                    tallest = Some(tallest.map_or(height, |one| one.max(height)));
                }
            }
        }
        heights.push(tallest.map_or(0, |one| one + 1));
    }
    graph
        .files
        .iter()
        .filter_map(|file| {
            let at = component_of.get(file.as_str())?;
            Some((file.clone(), heights.get(*at).copied()?))
        })
        .collect()
}

fn graph_violation(rule: &str, message: String, file: &str, subject: Option<String>) -> Violation {
    Violation {
        kind: ViolationKind::Graph,
        rule_name: rule.to_owned(),
        message,
        file: file.to_owned(),
        subject,
    }
}

/// A cycles rule: one violation per strongly connected component in its scope that is a cycle,
/// its subject the component as a set, so the entry survives an edge moving inside the cycle.
pub fn evaluate_cycles(rule: &CompiledGraphCycleRule, graph: &Graph) -> Vec<Violation> {
    let nodes: Vec<&String> = graph
        .files
        .iter()
        .filter(|file| any_matches(&rule.within, file) && !any_matches(&rule.within_not, file))
        .collect();
    strongly_connected(&nodes, graph)
        .into_iter()
        .filter(|component| is_cycle(component, graph))
        .filter_map(|component| {
            let first = component.first()?.clone();
            Some(graph_violation(
                &rule.name,
                rule.message.clone(),
                &first,
                Some(component.join(" ↔ ")),
            ))
        })
        .collect()
}

/// Whether nothing has to import the file.
fn is_entry(rule: &CompiledGraphOrphanRule, graph: &Graph, file: &str) -> bool {
    any_matches(&rule.entry, file) || rule.build_targets && graph.build_targets.contains(file)
}

/// An orphans rule: every file in its scope, not an entry, that nothing imports.
pub fn evaluate_orphans(rule: &CompiledGraphOrphanRule, graph: &Graph) -> Vec<Violation> {
    let imported: HashSet<&String> = graph.edges.values().flatten().collect();
    graph
        .files
        .iter()
        .filter(|file| {
            any_matches(&rule.within, file)
                && !any_matches(&rule.within_not, file)
                && !is_entry(rule, graph, file)
                && !imported.contains(file)
        })
        .map(|file| graph_violation(&rule.name, rule.message.clone(), file, None))
        .collect()
}

/// A reach rule: breadth-first from each `from` file, never stepping onto a `via` node. The route
/// goes in the message, the target in the subject, so the fingerprint is (from, to).
pub fn evaluate_reach(rule: &CompiledGraphReachRule, graph: &Graph) -> Vec<Violation> {
    let mut violations = Vec::new();
    for origin in &graph.files {
        if !any_matches(&rule.from, origin) || any_matches(&rule.from_not, origin) {
            continue;
        }
        let mut parent: HashMap<&str, &str> = HashMap::new();
        let mut seen: HashSet<&str> = HashSet::from([origin.as_str()]);
        let mut queue: VecDeque<&str> = VecDeque::from([origin.as_str()]);
        while let Some(node) = queue.pop_front() {
            for target in neighbours(graph, node) {
                let target = target.as_str();
                if seen.contains(target) || any_matches(&rule.via, target) {
                    continue;
                }
                seen.insert(target);
                parent.insert(target, node);
                if any_matches(&rule.to, target) && !any_matches(&rule.to_not, target) {
                    let mut route = vec![target];
                    let mut step = target;
                    while step != origin.as_str() {
                        let Some(previous) = parent.get(step).copied() else {
                            break;
                        };
                        route.push(previous);
                        step = previous;
                    }
                    route.reverse();
                    violations.push(graph_violation(
                        &rule.name,
                        format!("{} (route: {})", rule.message, route.join(" → ")),
                        origin,
                        Some(target.to_owned()),
                    ));
                }
                queue.push_back(target);
            }
        }
    }
    violations
}

/// `evaluateGraph`: every cycles rule, then every orphans rule, then every reach rule.
pub fn evaluate_graph(rules: &CompiledGraph, graph: &Graph) -> Vec<Violation> {
    let cycles = rules
        .cycles
        .iter()
        .flat_map(|rule| evaluate_cycles(rule, graph));
    let orphans = rules
        .orphans
        .iter()
        .flat_map(|rule| evaluate_orphans(rule, graph));
    let reach = rules
        .reach
        .iter()
        .flat_map(|rule| evaluate_reach(rule, graph));
    cycles.chain(orphans).chain(reach).collect()
}

/// `hasGraphRules`.
pub fn has_graph_rules(rules: &CompiledGraph) -> bool {
    !(rules.cycles.is_empty() && rules.orphans.is_empty() && rules.reach.is_empty())
}

/// Whether a cycles rule reports on a graph: what its probe asks.
pub fn reports_cycle(rule: &CompiledGraphCycleRule, graph: &Graph) -> bool {
    !evaluate_cycles(rule, graph).is_empty()
}

pub fn reports_orphan(rule: &CompiledGraphOrphanRule, graph: &Graph) -> bool {
    !evaluate_orphans(rule, graph).is_empty()
}

pub fn reports_reach(rule: &CompiledGraphReachRule, graph: &Graph) -> bool {
    !evaluate_reach(rule, graph).is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(edges: &[(&str, &str)], files: &[&str]) -> Graph {
        graph_of(&GraphProbe {
            edges: edges
                .iter()
                .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
                .collect(),
            files: Some(files.iter().map(|one| (*one).to_owned()).collect()),
        })
    }

    fn cycle_rule() -> CompiledGraphCycleRule {
        CompiledGraphCycleRule {
            name: "no-cycles".to_owned(),
            message: "m".to_owned(),
            within: vec![JsRegex::new("^").unwrap()],
            within_not: Vec::new(),
            probe: GraphProbe {
                edges: Vec::new(),
                files: None,
            },
        }
    }

    #[test]
    fn components_come_in_the_order_the_recursive_walk_completes_them() {
        let shape = graph(
            &[("a", "b"), ("b", "a"), ("b", "c"), ("c", "c"), ("d", "a")],
            &["e"],
        );
        assert_eq!(
            cycles_in(&shape),
            [vec!["c".to_owned()], vec!["a".to_owned(), "b".to_owned()]]
        );
        let found = evaluate_cycles(&cycle_rule(), &shape);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].subject.as_deref(), Some("a ↔ b"));
        let heights = height_of(&shape);
        assert_eq!(heights.get("c"), Some(&0));
        assert_eq!(heights.get("a"), Some(&1));
        assert_eq!(heights.get("d"), Some(&2));
        assert_eq!(heights.get("e"), Some(&0));
    }

    #[test]
    fn a_cycle_is_seen_through_the_files_its_rule_speaks_to() {
        let rule = CompiledGraphCycleRule {
            within: vec![JsRegex::new("^src/").unwrap()],
            within_not: vec![JsRegex::new(r"\.test\.ts$").unwrap()],
            ..cycle_rule()
        };
        for through in ["src/a.test.ts", "lib/b.ts"] {
            let shape = graph(&[("src/a.ts", through), (through, "src/a.ts")], &[]);
            assert_eq!(evaluate_cycles(&rule, &shape).len(), 0, "{through}");
        }
        let shape = graph(&[("src/a.ts", "src/b.ts"), ("src/b.ts", "src/a.ts")], &[]);
        assert_eq!(evaluate_cycles(&rule, &shape).len(), 1);
    }

    #[test]
    fn a_deep_chain_does_not_exhaust_the_stack() {
        let names: Vec<String> = (0..200_000).map(|at| format!("f{at:06}")).collect();
        let mut edges: BTreeMap<String, Vec<String>> = names
            .windows(2)
            .map(|pair| (pair[0].clone(), vec![pair[1].clone()]))
            .collect();
        edges.insert(names[199_999].clone(), vec![names[0].clone()]);
        let chain = Graph {
            files: names,
            edges,
            build_targets: BTreeSet::new(),
        };
        let cycles = cycles_in(&chain);
        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0].len(), 200_000);
    }

    #[test]
    fn a_reach_rule_reports_the_route_and_steps_around_its_mediator() {
        let shape = graph(
            &[
                ("d/a", "app/s"),
                ("app/s", "i/db"),
                ("d/a", "l/x"),
                ("l/x", "i/db"),
            ],
            &[],
        );
        let rule = CompiledGraphReachRule {
            name: "r".to_owned(),
            message: "m".to_owned(),
            from: vec![JsRegex::new("^d/").unwrap()],
            from_not: Vec::new(),
            to: vec![JsRegex::new("^i/").unwrap()],
            to_not: Vec::new(),
            via: vec![JsRegex::new("^app/").unwrap()],
            probe: GraphProbe {
                edges: Vec::new(),
                files: None,
            },
        };
        let found = evaluate_reach(&rule, &shape);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].message, "m (route: d/a → l/x → i/db)");
        assert_eq!(found[0].subject.as_deref(), Some("i/db"));
    }

    #[test]
    fn a_rule_that_no_longer_reports_its_probe_is_named() {
        let probe = |edges: &[(&str, &str)], files: &[&str]| GraphProbe {
            edges: edges
                .iter()
                .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
                .collect(),
            files: Some(files.iter().map(|one| (*one).to_owned()).collect()),
        };
        let patterns = |source: &str| vec![JsRegex::new(source).unwrap()];
        let rules = |within: &str, entry: &str, via: &str| CompiledGraph {
            cycles: vec![CompiledGraphCycleRule {
                within: patterns(within),
                probe: probe(&[("src/a.ts", "src/b.ts"), ("src/b.ts", "src/a.ts")], &[]),
                ..cycle_rule()
            }],
            orphans: vec![CompiledGraphOrphanRule {
                name: "no-orphans".to_owned(),
                message: "m".to_owned(),
                within: patterns("^src/"),
                within_not: Vec::new(),
                entry: patterns(entry),
                build_targets: true,
                probe: probe(&[], &["src/lone.ts"]),
            }],
            reach: vec![CompiledGraphReachRule {
                name: "through-the-port".to_owned(),
                message: "m".to_owned(),
                from: patterns("^src/domain/"),
                from_not: Vec::new(),
                to: patterns("^src/infrastructure/"),
                to_not: Vec::new(),
                via: patterns(via),
                probe: probe(&[("src/domain/a.ts", "src/infrastructure/db.ts")], &[]),
            }],
            target_scopes: Vec::new(),
        };
        let failing =
            |within, entry, via| graph_rules_failing_their_probe(&rules(within, entry, via));
        let (within, entry, via) = ("^src/", "^src/main\\.ts$", "^src/ports/");
        assert!(failing(within, entry, via).is_empty());
        // The scope no longer holds the probe's cycle.
        assert_eq!(failing("^never/", entry, via), ["no-cycles"]);
        // The entries have widened to take in the probe's orphan.
        assert_eq!(failing(within, "^src/", via), ["no-orphans"]);
        // The mediator has widened to cover the target itself.
        assert_eq!(
            failing(within, entry, "^src/infrastructure/"),
            ["through-the-port"]
        );
    }
}
