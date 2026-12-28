//! `goodbones infer`: the as-built manifest, for a repository that has none (`infer.ts`). The
//! core decides what the tree says (`infer_manifest`); this is the host around it: it walks,
//! parses and resolves every file, asks the questions only a human can answer, proves the result
//! loads, and writes the YAML.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::kernel::walked::WalkError;
use goodbones_core::modules::manifest::domain::glob::literal_glob;
use goodbones_core::modules::manifest::domain::infer::{
    Candidate, Generalization, InferInput, InferOptions, InferPackage, InferredTarget,
    candidates_of, infer_manifest,
};
use goodbones_core::modules::manifest::domain::manifest::Manifest;
use goodbones_core::modules::manifest::infrastructure::yaml_format::format_manifest_yaml;
use goodbones_core::modules::policy::domain::coverage::{Coverage, coverage_of, fraction_of};
use goodbones_core::modules::policy::domain::coverage_family::{COVERAGE_FAMILIES, CoverageFamily};
use goodbones_core::modules::policy::domain::graph::{build_graph, cycles_in};
use goodbones_core::modules::policy::domain::unread::{UnreadFolder, key_of_endings};
use goodbones_core::modules::policy::load::{LoadedPolicy, reached_languages};
use goodbones_core::ports::{DependencyKind, Language, ModuleResolver};

use crate::domain::CliFailure;
use crate::domain::manifest_files::present_manifests;
use crate::host::Host;
use goodbones_core::modules::policy::use_cases::evaluate_tree::FactsCache;

pub(crate) const INFER_USAGE: &str = "infer [--depth N] [--root DIR]... [--tsconfig PATH] [--write] [--yes | --exhaustive] [--collapse]";

/// How a policy is loaded, which the composition root knows: it builds the extensions.
pub(crate) struct PolicyLoads<'l, 'h> {
    /// The manifest a path names, or the discovered one.
    pub from_file: &'l dyn Fn(Option<&str>) -> Result<LoadedPolicy<'h>, CliFailure>,
    /// A manifest held as a value.
    pub from_manifest: &'l dyn Fn(&Value) -> Result<LoadedPolicy<'h>, LoadError>,
}

/// How the questions are answered: at the terminal, all yes, or not asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answers {
    Ask,
    Yes,
    Exhaustive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InferFlags {
    pub depth: usize,
    pub roots: Vec<String>,
    pub tsconfig: Option<String>,
    pub write: bool,
    pub answers: Answers,
    pub collapse: bool,
}

/// `Number(text)`, for the strings a flag is given: whitespace trimmed, empty is zero, and the
/// `0x`, `0o` and `0b` prefixes read.
fn js_number_of(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    let radix = |prefix: &str, base: u32| {
        trimmed
            .strip_prefix(prefix)
            .or_else(|| trimmed.strip_prefix(&prefix.to_uppercase()))
            .and_then(|digits| u64::from_str_radix(digits, base).ok())
    };
    if let Some(value) = radix("0x", 16)
        .or_else(|| radix("0o", 8))
        .or_else(|| radix("0b", 2))
    {
        // Past 2^53 this rounds as `Number` does, but the radix parse is not yet `Number`'s (#267).
        return Some(value as f64);
    }
    let unsigned = trimmed.trim_start_matches(['+', '-']);
    if unsigned == "Infinity" {
        return Some(if trimmed.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if unsigned
        .chars()
        .any(|one| one.is_ascii_alphabetic() && one != 'e' && one != 'E')
    {
        return None;
    }
    trimmed.parse::<f64>().ok()
}

/// `parseInferFlags`.
pub(crate) fn parse_infer_flags(argv: &[String]) -> Result<InferFlags, String> {
    let mut flags = InferFlags {
        depth: 2,
        roots: Vec::new(),
        tsconfig: None,
        write: false,
        answers: Answers::Ask,
        collapse: false,
    };
    let mut args = argv.iter();
    while let Some(arg) = args.next() {
        let mut value = || -> Result<String, String> {
            match args.next() {
                Some(next) if !next.starts_with("--") => Ok(next.clone()),
                _ => Err(format!("{arg} needs a value")),
            }
        };
        match arg.as_str() {
            "--depth" => {
                let given = value()?;
                let parsed = js_number_of(&given)
                    .filter(|one| one.is_finite() && one.fract() == 0.0 && *one >= 0.0)
                    .ok_or_else(|| format!("--depth takes a whole number, not \"{given}\""))?;
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "the value is checked whole, finite and not negative just above, and a depth past usize saturates"
                )]
                let depth = parsed as usize;
                flags.depth = depth;
            }
            "--root" => flags.roots.push(value()?),
            "--tsconfig" => flags.tsconfig = Some(value()?),
            "--write" => flags.write = true,
            "--yes" => flags.answers = Answers::Yes,
            "--exhaustive" => flags.answers = Answers::Exhaustive,
            "--collapse" => flags.collapse = true,
            other if other.starts_with("--") => {
                return Err(format!("unknown flag {other}. Usage: {INFER_USAGE}"));
            }
            other => flags.roots.push(other.to_owned()),
        }
    }
    Ok(flags)
}

fn normalize_root(root: &str) -> String {
    let root = root.strip_prefix("./").unwrap_or(root);
    root.trim_end_matches('/').to_owned()
}

fn is_glob(key: &str) -> bool {
    key.contains(['*', '{', '}', '|', '[', ']'])
}

/// The top-level keys of an existing manifest, as folders: aliases expanded, the trailing slash
/// dropped, and any key that is a pattern left out.
fn roots_of_manifest(manifest: &Manifest) -> Vec<String> {
    let mut aliases: Vec<(&String, &String)> = manifest
        .aliases
        .as_ref()
        .map_or_default(|aliases| aliases.iter().collect());
    aliases.sort_by_key(|(alias, _)| std::cmp::Reverse(alias.encode_utf16().count()));
    let expand = |key: &str| -> String {
        for (alias, target) in &aliases {
            if key == alias.as_str() {
                return (*target).clone();
            }
            if let Some(rest) = key.strip_prefix(alias.as_str())
                && rest.starts_with('/')
            {
                return format!("{target}{rest}");
            }
        }
        key.to_owned()
    };
    manifest
        .tree
        .keys()
        .filter(|key| !is_glob(key))
        .map(|key| normalize_root(&expand(key)))
        .filter(|key| !key.is_empty())
        .collect()
}

/// With no manifest to read them from: `src/` when there is one, otherwise every top-level
/// folder that holds a source file. A folder the walk cannot read fails the command, as Node's
/// `fs` throws, with the `Error:` the TypeScript host's `String(cause)` puts in front.
fn roots_of_repository(
    host: &Host<'_>,
    languages: &[&dyn Language],
) -> Result<Vec<String>, CliFailure> {
    let thrown = |error: WalkError| CliFailure::new(format!("Error: {error}"));
    if host.workspace.exists("src") {
        return Ok(vec!["src".to_owned()]);
    }
    let mut roots = Vec::new();
    for folder in host.workspace.top_level_folders().map_err(thrown)? {
        let files = host
            .workspace
            .source_files(languages, std::slice::from_ref(&folder))
            .map_err(thrown)?;
        if !files.is_empty() {
            roots.push(folder);
        }
    }
    Ok(roots)
}

/// A policy that can resolve the tree and nothing else.
fn bootstrap_manifest(roots: &[String], tsconfig: &str) -> Value {
    let mut options = Object::new();
    options.insert("tsconfig", Value::String(tsconfig.to_owned()));
    let mut scope = Object::new();
    scope.insert("files", Value::String(String::new()));
    scope.insert("language", Value::String("typescript".to_owned()));
    scope.insert("options", Value::Object(options));
    let mut resolve = Object::new();
    resolve.insert("scopes", Value::Array(vec![Value::Object(scope)]));
    resolve.insert("unresolved", Value::String("off".to_owned()));
    let mut tree = Object::new();
    for root in roots {
        let mut imports = Object::new();
        imports.insert("unrestricted", Value::Bool(true));
        let mut node = Object::new();
        node.insert("layout", Value::String("open".to_owned()));
        node.insert("imports", Value::Object(imports));
        node.insert("children", Value::Object(Object::new()));
        tree.insert(format!("{}/", literal_glob(root)), Value::Object(node));
    }
    let mut manifest = Object::new();
    manifest.insert("resolve", Value::Object(resolve));
    manifest.insert("tree", Value::Object(tree));
    Value::Object(manifest)
}

struct Setting<'h> {
    policy: LoadedPolicy<'h>,
    roots: Vec<String>,
    resolve: Value,
    aliases: Option<Object>,
    baseline: String,
}

const DEFAULT_BASELINE: &str = ".architecture-baseline.json";

fn resolve_value(manifest: &Manifest) -> Value {
    serde_json::to_value(&manifest.resolve).map_or(Value::Null, |json| Value::from_serde(&json))
}

fn setting_of<'h>(
    host: &Host<'h>,
    loads: &PolicyLoads<'_, 'h>,
    flags: &InferFlags,
) -> Result<Setting<'h>, CliFailure> {
    let has_manifest =
        host.config.is_some() || !present_manifests(|name| host.workspace.exists(name)).is_empty();
    if has_manifest && flags.tsconfig.is_none() {
        let policy = (loads.from_file)(host.config.as_deref())?;
        let from_manifest = roots_of_manifest(&policy.config);
        let roots = if !flags.roots.is_empty() {
            flags.roots.iter().map(|one| normalize_root(one)).collect()
        } else if !from_manifest.is_empty() {
            from_manifest
        } else {
            roots_of_repository(host, &policy.languages)?
        };
        let aliases = policy.config.aliases.as_ref().map(|aliases| {
            aliases
                .iter()
                .map(|(alias, target)| (alias.clone(), Value::String(target.clone())))
                .collect::<Object>()
        });
        return Ok(Setting {
            resolve: resolve_value(&policy.config),
            aliases,
            baseline: policy
                .config
                .baseline
                .clone()
                .unwrap_or_else(|| DEFAULT_BASELINE.to_owned()),
            roots,
            policy,
        });
    }

    let tsconfig = flags.tsconfig.as_deref().unwrap_or("tsconfig.json");
    if !host.workspace.exists(tsconfig) {
        return Err(CliFailure::new(format!(
            "{tsconfig} does not exist, and the TypeScript resolver needs one to turn a specifier into a file. Name the right one with --tsconfig <path>."
        )));
    }
    let roots: Vec<String> = if flags.roots.is_empty() {
        // No manifest names a language yet, so it is the default the bootstrap one will name.
        roots_of_repository(host, &reached_languages(&[], host.languages))?
    } else {
        flags.roots.iter().map(|one| normalize_root(one)).collect()
    };
    if roots.is_empty() {
        return Err(CliFailure::new(
            "no source files found under any top-level folder. Name the folder to describe with --root <dir>.",
        ));
    }
    let policy = (loads.from_manifest)(&bootstrap_manifest(&roots, tsconfig))
        .map_err(|error| CliFailure::of_load(&error))?;
    let mut resolve = resolve_value(&policy.config);
    if let Value::Object(object) = &mut resolve {
        object.insert("unresolved", Value::String("error".to_owned()));
    }
    Ok(Setting {
        policy,
        roots,
        resolve,
        aliases: None,
        baseline: DEFAULT_BASELINE.to_owned(),
    })
}

fn describe_candidate(candidate: &Candidate) -> String {
    let parent = if candidate.parent.is_empty() {
        "the root".to_owned()
    } else {
        format!("{}/", candidate.parent)
    };
    let shared: Vec<String> = candidate
        .shared_folders
        .iter()
        .map(|one| format!("{one}/"))
        .chain(candidate.shared_stereotypes.iter().cloned())
        .collect();
    let key = if candidate.parent.is_empty() {
        format!("{{{}}}/", candidate.capture)
    } else {
        format!("{}/{{{}}}/", candidate.parent, candidate.capture)
    };
    format!(
        "\n{parent}: {} each have {}.\n  Describe them as one node, {key}?",
        candidate.members.join(", "),
        shared.join(", ")
    )
}

fn describe_reach(candidate: &Candidate) -> String {
    let reach = candidate.cross_reach.as_deref().unwrap_or("");
    let glob = if candidate.parent.is_empty() {
        format!("*/{reach}")
    } else {
        format!("{}/*/{reach}", candidate.parent)
    };
    format!(
        "  All {} imports between them land on {reach}.\n  Restrict what one may reach in another to {glob}?",
        candidate.cross_edges
    )
}

/// The questionnaire: each round recomputes the candidates over the tree as it now stands, so a
/// group accepted at one level can reveal one above it; a declined group is not asked twice.
/// Standard input ending under a question aborts: nothing is accepted and nothing written.
fn decide(
    host: &Host<'_>,
    input: &InferInput<'_>,
    answers: Answers,
) -> Result<Vec<Generalization>, CliFailure> {
    if answers == Answers::Exhaustive {
        return Ok(Vec::new());
    }
    let ask = |question: String| {
        host.terminal.ask(&question).ok_or_else(|| {
            CliFailure::unanswered(
                "standard input ended before the question was answered, so nothing was written.",
            )
        })
    };
    let mut accepted: Vec<Generalization> = Vec::new();
    let mut declined: HashSet<String> = HashSet::new();
    let key_of =
        |candidate: &Candidate| format!("{}:{}", candidate.parent, candidate.members.join(","));
    loop {
        let candidates = candidates_of(input, &accepted, host.collation);
        let Some(next) = candidates
            .into_iter()
            .find(|one| !declined.contains(&key_of(one)))
        else {
            break;
        };
        let yes = answers == Answers::Yes || ask(describe_candidate(&next))?;
        if !yes {
            declined.insert(key_of(&next));
            continue;
        }
        let tighten =
            next.cross_reach.is_some() && (answers == Answers::Yes || ask(describe_reach(&next))?);
        accepted.push(Generalization {
            parent: next.parent,
            members: next.members,
            capture: next.capture,
            cross_reach: if tighten { next.cross_reach } else { None },
        });
    }
    Ok(accepted)
}

fn header(date: &str) -> String {
    format!(
        "# yaml-language-server: $schema=https://dataquail.github.io/goodbones/schema/architecture.schema.json
#
# The as-built architecture of this repository, inferred on {date} by
# `goodbones infer`. Every node says what its folder does today — what it
# imports, and nothing about what it may not. Each `allow` entry is a fact;
# each one you delete is a decision. `unrestricted: true` marks a node nobody
# has reviewed yet, and `limits.unrestricted` counts how many remain: lower it
# as you go, and the policy refuses to drift back.
#
# https://dataquail.github.io/goodbones/architecture-rules/getting-started/infer/

"
    )
}

fn family_name(family: CoverageFamily) -> &'static str {
    match family {
        CoverageFamily::Imports => "imports",
        CoverageFamily::Structure => "structure",
        CoverageFamily::Members => "members",
        CoverageFamily::Surface => "surface",
        CoverageFamily::Graph => "graph",
    }
}

fn total_of(coverage: &Coverage, family: CoverageFamily) -> usize {
    match family {
        CoverageFamily::Imports => coverage.imports.total,
        CoverageFamily::Structure => coverage.structure.total,
        CoverageFamily::Members => coverage.members.total,
        CoverageFamily::Surface => coverage.surface.total,
        CoverageFamily::Graph => coverage.graph.total,
    }
}

/// What `infer` made, and what its summary says.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InferOutcome {
    pub yaml: String,
    pub files: usize,
    pub roots: Vec<String>,
    pub nodes: usize,
    pub unresolved: Vec<String>,
    /// The files that could not be parsed, whose imports are in no allowlist.
    pub unparsed: Vec<String>,
    /// The nodes that state no allowlist, since no pack reads some of the files there.
    pub unstated: Vec<String>,
    pub generalized: usize,
    pub has_cycles: bool,
    /// Whether it was written to `architecture.yaml` rather than left to print.
    pub written: bool,
}

/// The notice when no one is at the terminal to answer.
pub(crate) const NOT_A_TERMINAL: &str = "not a terminal, so no questions: every folder gets a node of its own. Pass --yes to accept every generalization, or run this at a terminal.";

/// What each file's specifiers resolve to, and those that resolve to nothing the policy
/// ignores.
fn targets_of(
    policy: &LoadedPolicy<'_>,
    cache: &FactsCache<'_, '_>,
    files: &[String],
) -> (HashMap<String, Vec<InferredTarget>>, Vec<String>) {
    let mut targets: HashMap<String, Vec<InferredTarget>> = HashMap::new();
    let mut unresolved: Vec<String> = Vec::new();
    for file in files {
        let mut found = Vec::new();
        for specifier in &cache.facts_of(file).specifiers {
            match policy.resolver.resolve(file, specifier) {
                Err(error) => {
                    if !policy
                        .ignore_unresolved
                        .iter()
                        .any(|pattern| pattern.test(specifier))
                    {
                        unresolved.push(format!("{file} → {specifier} ({})", error.detail));
                    }
                }
                Ok(target) => found.push(match target.kind {
                    DependencyKind::Local => InferredTarget::Local { path: target.path },
                    DependencyKind::Builtin => InferredTarget::Builtin { path: target.path },
                    DependencyKind::External => InferredTarget::External {
                        package: target.package.unwrap_or(target.path),
                    },
                }),
            }
        }
        targets.insert(file.clone(), found);
    }
    (targets, unresolved)
}

/// The files that could not be parsed, one walked under two roots named once.
fn unparsed_of(cache: &FactsCache<'_, '_>, files: &[String]) -> Vec<String> {
    let unparsed = files.iter().filter(|file| cache.is_unparsed(file));
    let mut unparsed: Vec<String> = unparsed.cloned().collect();
    unparsed.dedup();
    unparsed
}

/// The questions are asked at the host's terminal, where `decide` writes them. With no one at it,
/// none is asked, and the notice saying so is written where the TypeScript bin writes it: before
/// deciding, so it stands even when the command then fails.
pub(crate) fn infer_use_case<'h>(
    host: &Host<'h>,
    loads: &PolicyLoads<'_, 'h>,
    flags: &InferFlags,
    date: &str,
) -> Result<InferOutcome, CliFailure> {
    let unasked = flags.answers == Answers::Ask && !host.terminal.interactive();
    let answers = if unasked {
        Answers::Exhaustive
    } else {
        flags.answers
    };
    if flags.write {
        let present = present_manifests(|name| host.workspace.exists(name));
        if !present.is_empty() {
            return Err(CliFailure::new(format!(
                "{} already exists. `infer --write` writes a manifest for a repository that has none, and does not overwrite one; leave --write off to print it.",
                present.join(", ")
            )));
        }
    }
    let setting = setting_of(host, loads, flags)?;
    for root in &setting.roots {
        if !host.workspace.is_directory(root) {
            return Err(CliFailure::new(format!(
                "--root {root} is not a folder under {}",
                host.repo_root
            )));
        }
    }

    let policy = &setting.policy;
    let walk_failure = |error: WalkError| CliFailure::new(error.to_string());
    let files = host
        .workspace
        .source_files(&policy.languages, &setting.roots)
        .map_err(walk_failure)?;
    let packages: Vec<InferPackage> = host
        .workspace
        .package_roots(&policy.languages, &setting.roots)
        .map_err(walk_failure)?
        .into_iter()
        .map(|one| InferPackage {
            root: one.root,
            source: one.source,
        })
        .collect();

    let cache = FactsCache::new(policy, host.file_system);
    let (targets, unresolved) = targets_of(policy, &cache, &files);
    let unparsed = unparsed_of(&cache, &files);
    if let Some(failure) = cache.failure() {
        return Err(CliFailure::new(failure));
    }

    let input = InferInput {
        files: &files,
        targets: &targets,
        roots: &setting.roots,
        packages: &packages,
        depth: flags.depth,
    };
    if unasked {
        host.terminal.err(NOT_A_TERMINAL);
    }
    let generalized = decide(host, &input, answers)?;
    let has_cycles = !cycles_in(&build_graph(&files, &policy.resolver, |file| {
        cache.facts_of(file)
    }))
    .is_empty();

    let inferred = infer_manifest(
        &input,
        &InferOptions {
            generalize: &generalized,
            collapse: flags.collapse,
            date,
            resolve: setting.resolve.clone(),
            aliases: setting.aliases.clone(),
            baseline: &setting.baseline,
            has_cycles,
        },
    );

    // The proof: what was written loads, every probe passes, and the floors are the numbers it
    // reaches today.
    let mut manifest = inferred.manifest;
    let (loaded, unstated) = proven(
        host,
        loads,
        &mut manifest,
        &setting.roots,
        &files,
        &unparsed,
    )?;
    let found = coverage_of(loaded.report_policy().rules, &files);
    let mut coverage = Object::new();
    for family in COVERAGE_FAMILIES {
        let fraction = fraction_of(found.covered(family), total_of(&found, family));
        if fraction > 0.0 {
            coverage.insert(
                family_name(family),
                Value::Number((fraction * 100.0).floor() / 100.0),
            );
        }
    }
    if let Value::Object(object) = &mut manifest {
        let mut limits = match object.get("limits") {
            Some(Value::Object(limits)) => limits.clone(),
            _ => Object::new(),
        };
        limits.insert("coverage", Value::Object(coverage));
        object.insert("limits", Value::Object(limits));
    }
    let yaml = format!("{}{}", header(date), format_manifest_yaml(&manifest));

    if flags.write {
        host.writer
            .write(&paths::resolve(&host.repo_root, "architecture.yaml"), &yaml)
            .map_err(CliFailure::new)?;
    }

    Ok(InferOutcome {
        yaml,
        files: files.len(),
        roots: setting.roots.clone(),
        nodes: inferred.nodes,
        unresolved,
        unparsed,
        unstated,
        generalized: generalized.len(),
        has_cycles,
        written: flags.write,
    })
}

/// The policy an inferred manifest states, and the nodes whose allowlist was left out of it.
type Proven<'h> = (LoadedPolicy<'h>, Vec<String>);

/// The policy `manifest` states, which holds no rule over a file that no pack reads: an allowlist
/// says nothing of one, and `check` fails on it. Such files are taken out of it, by ending where no
/// scope's pack reads that one and else each by its name. What that leaves unread costs its node the
/// allowlist, which is said.
fn proven<'h>(
    host: &Host<'h>,
    loads: &PolicyLoads<'_, 'h>,
    manifest: &mut Value,
    roots: &[String],
    files: &[String],
    unparsed: &[String],
) -> Result<Proven<'h>, CliFailure> {
    let load = |manifest: &Value| {
        (loads.from_manifest)(manifest).map_err(|error| {
            CliFailure::new(format!(
                "infer wrote a manifest that does not load — this is a bug: {}",
                CliFailure::of_load(&error).message
            ))
        })
    };
    let loaded = load(manifest)?;
    let unreached = host
        .workspace
        .unreached_files(loaded.walked_for_unread(), roots)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    let unread_in =
        |policy: &LoadedPolicy<'h>| policy.unread_among(files.iter().chain(&unreached), unparsed);
    let unread = unread_in(&loaded);
    if unread.is_empty() {
        return Ok((loaded, Vec::new()));
    }
    settle_in(manifest, &exemptions_of(&unread));
    let loaded = load(manifest)?;
    let left: BTreeSet<String> = unread_in(&loaded).into_iter().map(|one| one.node).collect();
    if left.is_empty() {
        return Ok((loaded, Vec::new()));
    }
    let unstated = left
        .iter()
        .map(|node| (node.clone(), Settling::Unstated))
        .collect();
    settle_in(manifest, &unstated);
    Ok((load(manifest)?, left.into_iter().collect()))
}

/// What is done to a node over files that no pack reads.
enum Settling {
    /// A key beneath it takes them out of its allowlist.
    Exempt(String),
    /// It states no allowlist.
    Unstated,
}

/// The key each node needs, by the keys that lead to the node. None where a file's name does not
/// say it exactly: beneath a captured folder, or where it has a character that a glob reads.
fn exemptions_of(unread: &[UnreadFolder]) -> BTreeMap<String, Settling> {
    let mut endings: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut keys: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for one in unread {
        if one.exempt.is_empty() {
            let exact = one
                .files
                .iter()
                .filter_map(|file| Some(literal_glob(file).strip_prefix(&one.node)?.to_owned()))
                .filter(|name| !name.contains(is_of_a_glob));
            keys.entry(&one.node).or_default().extend(exact);
        } else {
            let of_node = endings.entry(&one.node).or_default();
            of_node.extend(one.exempt.iter().map(String::as_str));
        }
    }
    for (node, endings) in endings {
        let of_node = keys.entry(node).or_default();
        of_node.insert(key_of_endings(endings.iter().copied()));
    }
    keys.into_iter()
        .filter(|(_, of_node)| !of_node.is_empty())
        .map(|(node, of_node)| {
            let key = of_node.into_iter().collect::<Vec<_>>().join("|");
            (node.to_owned(), Settling::Exempt(key))
        })
        .collect()
}

fn is_of_a_glob(one: char) -> bool {
    "*?[](){}|!+@\\".contains(one)
}

/// Does to each node what `settlings` says, and counts the keys it adds in `limits.unrestricted`.
fn settle_in(manifest: &mut Value, settlings: &BTreeMap<String, Settling>) {
    let Value::Object(object) = manifest else {
        return;
    };
    let mut added = 0.0;
    if let Some(Value::Object(tree)) = object.get("tree") {
        let tree = settled(tree, "", settlings, &mut added);
        object.insert("tree", Value::Object(tree));
    }
    if let Some(Value::Object(limits)) = object.get("limits") {
        let mut limits = limits.clone();
        if let Some(Value::Number(stated)) = limits.get("unrestricted") {
            let raised = stated + added;
            limits.insert("unrestricted", Value::Number(raised));
        }
        object.insert("limits", Value::Object(limits));
    }
}

fn settled(
    nodes: &Object,
    above: &str,
    settlings: &BTreeMap<String, Settling>,
    added: &mut f64,
) -> Object {
    let mut out = Object::new();
    for (key, node) in nodes.iter() {
        let Value::Object(node) = node else {
            out.insert(key.clone(), node.clone());
            continue;
        };
        let mut node = node.clone();
        let written = format!("{above}{key}");
        let beneath = format!("{}/", written.trim_end_matches('/'));
        let mut children = match node.get("children") {
            Some(Value::Object(children)) => settled(children, &beneath, settlings, added),
            _ => Object::new(),
        };
        match settlings.get(&written) {
            Some(Settling::Exempt(key)) => {
                let mut imports = Object::new();
                imports.insert("unrestricted", Value::Bool(true));
                let mut child = Object::new();
                child.insert("imports", Value::Object(imports));
                children.insert(key.clone(), Value::Object(child));
                *added += 1.0;
            }
            Some(Settling::Unstated) => {
                if let Some(Value::Object(imports)) = node.get("imports") {
                    let mut imports = imports.clone();
                    imports.remove("allow");
                    imports.remove("external");
                    node.insert("imports", Value::Object(imports));
                }
            }
            None => {}
        }
        node.insert("children", Value::Object(children));
        out.insert(key.clone(), Value::Object(node));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Answers, parse_infer_flags};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|one| (*one).to_owned()).collect()
    }

    #[test]
    fn it_parses_the_flags_as_the_typescript_bin_does() {
        let flags = parse_infer_flags(&args(&[
            "--depth",
            "3",
            "--root",
            "src",
            "lib",
            "--yes",
            "--collapse",
            "--write",
        ]))
        .unwrap();
        assert_eq!(flags.depth, 3);
        assert_eq!(flags.roots, ["src", "lib"]);
        assert_eq!(flags.answers, Answers::Yes);
        assert!(flags.collapse && flags.write);
        assert_eq!(
            parse_infer_flags(&args(&["--depth"])).unwrap_err(),
            "--depth needs a value"
        );
        assert_eq!(
            parse_infer_flags(&args(&["--depth", "1.5"])).unwrap_err(),
            "--depth takes a whole number, not \"1.5\""
        );
        assert_eq!(
            parse_infer_flags(&args(&["--depth", "0x2"])).unwrap().depth,
            2
        );
        assert!(
            parse_infer_flags(&args(&["--frob"]))
                .unwrap_err()
                .starts_with("unknown flag --frob. Usage: infer [--depth N]")
        );
    }
}
