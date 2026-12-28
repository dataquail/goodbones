//! The Architecture Browser's model, from a policy and what the host's one pass over the tree
//! found (`buildAtlas`).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use goodbones_core::kernel::clock::iso_instant;
use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::{Collation, compare_utf16};
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::baseline::domain::baseline::Baseline;
use goodbones_core::modules::policy::domain::evaluate::structure::{Read, Texts};
use goodbones_core::modules::policy::domain::findings::Findings;
use goodbones_core::modules::policy::domain::graph::{Graph, cycles_in};
use goodbones_core::modules::policy::domain::slack::slack_of;
use goodbones_core::modules::policy::domain::structure::{basename_of, dirname_of};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::FileSystem;

use crate::kernel::position::WrittenManifest;
use crate::modules::atlas::domain::document::{
    Atlas, AtlasFile, AtlasManifest, AtlasRule, AtlasViolation, ManifestText,
};
use crate::modules::atlas::domain::edges::{JudgedFile, JudgedFiles};
use crate::modules::atlas::domain::nodes::{PlacedNode, Unplaced, chain_of, nodes_of};
use crate::modules::atlas::domain::places::folders_of;

pub struct AtlasInput<'a> {
    pub policy: &'a LoadedPolicy<'a>,
    pub file_system: &'a dyn FileSystem,
    /// The whole-tree pass's.
    pub findings: &'a Findings,
    /// The import graph over every evaluated file, which is also the list of them.
    pub graph: &'a Graph,
    pub facts_of: &'a dyn Fn(&str) -> Rc<SourceFacts>,
    pub baseline: &'a Baseline,
    pub collation: &'a Collation,
    /// The repository's.
    pub name: &'a str,
    pub roots: &'a [String],
    pub manifest: WrittenManifest<'a>,
    /// The manifest's files, the root one first.
    pub texts: Vec<ManifestText>,
}

fn rules_of(policy: &LoadedPolicy<'_>, manifest: WrittenManifest<'_>) -> Vec<AtlasRule> {
    let rule = |family, name: &str, message: &str, position| AtlasRule {
        family,
        name: name.to_owned(),
        message: message.to_owned(),
        position,
    };
    let mut out = Vec::new();
    for (index, one) in policy.config.exports.iter().flatten().enumerate() {
        let at = manifest.position(&["exports".into(), index.into()]);
        out.push(rule("exports", &one.name, &one.message, at));
    }
    let Some(graph) = &policy.config.graph else {
        return out;
    };
    let position = |family: &str, index: usize| {
        manifest.position(&["graph".into(), family.into(), index.into()])
    };
    for (index, one) in graph.cycles.iter().flatten().enumerate() {
        let at = position("cycles", index);
        out.push(rule("cycles", &one.name, &one.message, at));
    }
    for (index, one) in graph.orphans.iter().flatten().enumerate() {
        let at = position("orphans", index);
        out.push(rule("orphans", &one.name, &one.message, at));
    }
    for (index, one) in graph.reach.iter().flatten().enumerate() {
        let at = position("reach", index);
        out.push(rule("reach", &one.name, &one.message, at));
    }
    out
}

/// The nodes whose entries report a violation, by the places of its rule.
fn nodes_reporting(policy: &LoadedPolicy<'_>, one: &Violation) -> Vec<String> {
    let mut places = policy.places_of(one);
    if places.is_empty() {
        places.push(&one.rule_name);
    }
    let mut out: Vec<String> = Vec::new();
    for (node, _) in places.iter().filter_map(|place| place.rsplit_once('/')) {
        if one.kind != ViolationKind::Cargo && !out.iter().any(|known| known == node) {
            out.push(node.to_owned());
        }
    }
    out
}

/// The row that a finding is counted on: of its own file, or of the one that requires that, where no
/// walk saw it and nothing imports it.
fn row_with<'v>(one: &'v Violation, rows: &HashSet<String>) -> &'v str {
    let asker = one.asker().filter(|_| !rows.contains(&one.file));
    asker.unwrap_or(&one.file)
}

fn violations_of(input: &AtlasInput<'_>, rows: &HashSet<String>) -> Vec<AtlasViolation> {
    let baselined = input.baseline.filter();
    let mut out: Vec<AtlasViolation> = input
        .findings
        .violations
        .iter()
        .map(|one| AtlasViolation {
            fingerprint: one.fingerprint(),
            kind: one.kind,
            rule: one.rule_name.clone(),
            nodes: nodes_reporting(input.policy, one),
            file: one.file.clone(),
            shown_on: Some(row_with(one, rows))
                .filter(|row| *row != one.file)
                .map(ToOwned::to_owned),
            subject: one.subject.clone(),
            message: one.formatted_message(),
            baselined: baselined.is_baselined(one),
        })
        .collect();
    out.sort_by(|a, b| input.collation.compare(&a.fingerprint, &b.fingerprint));
    out
}

/// A file's row, counted on the node that governs it.
fn row_of(path: String, judged: Option<&JudgedFile>, nodes: &mut [PlacedNode]) -> AtlasFile {
    // One no walk saw is governed by nothing.
    let governing = match judged {
        Some(_) => chain_of(nodes, &path),
        None => Vec::new(),
    };
    if let Some(one) = governing.last().and_then(|index| nodes.get_mut(*index)) {
        one.node.files += 1;
    }
    let chain: Vec<String> = governing
        .iter()
        .filter_map(|index| nodes.get(*index))
        .map(|one| one.node.id.clone())
        .collect();
    AtlasFile {
        name: basename_of(&path).to_owned(),
        folder: dirname_of(&path).to_owned(),
        walked: judged.is_some(),
        node: chain.last().cloned(),
        chain,
        import_rules: judged.map_or_else(Vec::new, |one| one.import_rules.clone()),
        requires: judged.map_or_else(Vec::new, |one| one.requires.clone()),
        externals: judged.map_or_else(Vec::new, |one| one.externals.values().cloned().collect()),
        builtins: judged.map_or_else(Vec::new, |one| one.builtins.clone()),
        violations: 0,
        path,
    }
}

pub fn build_atlas_use_case(mut input: AtlasInput<'_>) -> Result<Atlas, Unplaced> {
    let policy = input.policy;
    let walked = &input.graph.files;
    let slack = slack_of(&policy.import_rules, &input.findings.edges, walked);
    let mut nodes = nodes_of(policy, input.manifest, &slack)?;

    // A file under two of the roots is walked twice: it has a row for each, and both say what the
    // whole pass held of it.
    let mut judged = JudgedFiles::default();
    let mut unresolved = Vec::new();
    let file_system = input.file_system;
    let text_of =
        |file: &str| -> Rc<str> { file_system.read_text(file).unwrap_or_default().into() };
    let read = |file: &str| Read {
        facts: (input.facts_of)(file),
        unparsed: false,
    };
    let texts = Texts::new(&text_of, &read);
    for file in walked {
        let facts = (input.facts_of)(file);
        unresolved.extend(judged.judge(policy, file_system, &texts, file, &facts));
    }
    let mut files = Vec::new();
    for file in walked {
        files.push(row_of(file.clone(), judged.of(file), &mut nodes));
    }
    let mut edges = judged.into_edges();
    // The targets no walk saw, each once.
    let known: HashSet<&str> = walked.iter().map(String::as_str).collect();
    let reached: HashSet<&str> = edges.iter().map(|edge| edge.to.as_str()).collect();
    let mut outside: Vec<String> = reached
        .difference(&known)
        .map(|file| (*file).to_owned())
        .collect();
    outside.sort_by(|a, b| compare_utf16(a, b));
    for file in outside {
        files.push(row_of(file, None, &mut nodes));
    }
    let rows: HashSet<String> = files.iter().map(|one| one.path.clone()).collect();
    let mut violating: HashMap<&str, usize> = HashMap::new();
    for one in &input.findings.violations {
        *violating.entry(row_with(one, &rows)).or_default() += 1;
    }
    for row in &mut files {
        row.violations = violating.get(row.path.as_str()).copied().unwrap_or(0);
    }

    let collation = input.collation;
    files.sort_by(|a, b| collation.compare(&a.path, &b.path));
    edges.sort_by(|a, b| {
        collation
            .compare(&a.from, &b.from)
            .then_with(|| collation.compare(&a.to, &b.to))
    });

    // A file that is no source has no row: what a strict folder says of it is shown at its folder.
    let structure = input.findings.violations.iter();
    let strays: Vec<&str> = structure
        .filter(|one| one.kind == ViolationKind::Structure)
        .map(|one| row_with(one, &rows))
        .filter(|file| !rows.contains(*file))
        .collect();

    Ok(Atlas {
        version: 1,
        name: input.name.to_owned(),
        generated_at: iso_instant(policy.now),
        roots: input.roots.to_vec(),
        folders: folders_of(&files, &strays, &nodes),
        files,
        edges,
        violations: violations_of(&input, &rows),
        unresolved,
        unparsed: input.findings.unparsed.clone(),
        unread: input.findings.unread.clone(),
        cycles: cycles_in(input.graph).len(),
        manifest: AtlasManifest {
            path: input.manifest.path.to_owned(),
            rules: rules_of(policy, input.manifest),
            files: std::mem::take(&mut input.texts),
            aliases: policy.config.aliases.clone().unwrap_or_default(),
            nodes: nodes.into_iter().map(|one| one.node).collect(),
        },
    })
}
