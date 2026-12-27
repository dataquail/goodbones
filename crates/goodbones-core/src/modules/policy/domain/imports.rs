//! The `imports` family, compiled. Evaluation over a walked tree is #166's.

use std::collections::BTreeSet;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{Binding, Pulled};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{
    Allowance, ImportProbe, ImportProbeTarget, ImportRule, PatternList,
};
use crate::modules::policy::domain::patterns::{
    Captures, Pattern, compile_filled, compile_patterns, first_from_match, matches_any,
    target_allowed,
};
use crate::ports::{DependencyKind, ResolvedTarget};

/// A target by its name and no path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedTarget {
    External(String),
    Builtin(String),
}

/// The names a rule judges, by their whole paths.
#[derive(Debug, Clone)]
pub enum JudgedSymbols {
    /// Refuses those one matches, and the glob imports that may bring one in, each with the pattern
    /// that would refuse it.
    Refused {
        names: Vec<Pattern>,
        globs: Vec<(Pattern, String)>,
    },
    /// Refuses all but those one matches.
    LetGo(Vec<Pattern>),
}

/// What a rule refuses of one edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub subject: String,
    /// Why, where the import does not name what the rule is about.
    pub why: Option<String>,
    /// How often the file writes it.
    pub times: usize,
}

#[derive(Debug, Clone)]
pub struct CompiledImportRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    /// The tree node that states it over its own files.
    pub node: Option<String>,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<Pattern>,
    /// Filled from the `from` match.
    pub to: Vec<Pattern>,
    pub to_not: Vec<Pattern>,
    /// The package or the builtin the rule is about, in the place of `to`.
    pub names: Option<NamedTarget>,
    /// The names it judges of what an import pulls; without it, it judges the import.
    pub symbols: Option<JudgedSymbols>,
    pub externals: BTreeSet<String>,
    pub allowances: Vec<Allowance>,
    pub dependency_kind: Option<DependencyKind>,
    pub probe: ImportProbe,
}

fn compile_globs(rule: &ImportRule) -> Result<Vec<(Pattern, String)>, PatternInvalid> {
    let mut out = Vec::new();
    for one in &rule.symbol_globs {
        let list = PatternList::One(one.globs.clone());
        let compiled = compile_filled(&rule.name, "symbols", Some(&list))?;
        out.extend(
            compiled
                .into_iter()
                .map(|globs| (globs, one.symbol.clone())),
        );
    }
    Ok(out)
}

pub fn compile_import_rule(rule: &ImportRule) -> Result<CompiledImportRule, PatternInvalid> {
    let from = compile_patterns(&rule.name, "from", Some(&rule.from))?;
    let from_not = compile_filled(&rule.name, "fromNot", rule.from_not.as_ref())?;
    Ok(CompiledImportRule {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        message: rule.message.clone(),
        from,
        from_not,
        to: compile_filled(&rule.name, "to", rule.to.as_ref())?,
        to_not: compile_filled(&rule.name, "toNot", rule.to_not.as_ref())?,
        names: match (&rule.external, &rule.builtin) {
            (Some(package), _) => Some(NamedTarget::External(package.clone())),
            (None, Some(name)) => Some(NamedTarget::Builtin(name.clone())),
            (None, None) => None,
        },
        symbols: match (&rule.symbols, &rule.symbols_not) {
            (symbols @ Some(_), _) => Some(JudgedSymbols::Refused {
                names: compile_filled(&rule.name, "symbols", symbols.as_ref())?,
                globs: compile_globs(rule)?,
            }),
            (None, let_go @ Some(_)) => Some(JudgedSymbols::LetGo(compile_filled(
                &rule.name,
                "symbolsNot",
                let_go.as_ref(),
            )?)),
            (None, None) => None,
        },
        externals: rule.externals.iter().flatten().cloned().collect(),
        allowances: rule.allowances.clone().unwrap_or_default(),
        dependency_kind: rule.dependency_kind,
        probe: rule.probe.clone(),
    })
}

pub fn compile_import_rules(
    rules: &[ImportRule],
) -> Result<Vec<CompiledImportRule>, PatternInvalid> {
    rules.iter().map(compile_import_rule).collect()
}

/// Whether the rule is an allowlist: it names no target, and reports one that none of its `toNot`
/// matches. Only an allowlist bounds a file; any other rule is a prohibition.
pub fn is_allowlist(rule: &CompiledImportRule) -> bool {
    rule.to.is_empty() && rule.names.is_none() && !rule.to_not.is_empty()
}

/// Whether the rule names the targets it refuses.
pub fn is_prohibition(rule: &CompiledImportRule) -> bool {
    !rule.to.is_empty() || rule.names.is_some()
}

/// Whether the rule is about this target, given the importer's captures: all there is to say of one
/// that judges no names.
pub fn reports(
    rule: &CompiledImportRule,
    captures: &[Option<String>],
    target: &ResolvedTarget,
) -> bool {
    if rule.dependency_kind.is_some_and(|kind| kind != target.kind) {
        return false;
    }
    if target.kind == DependencyKind::External
        && target
            .package
            .as_ref()
            .is_some_and(|package| rule.externals.contains(package))
    {
        return false;
    }
    match (&rule.names, target.kind) {
        (None, _) => target_allowed(&rule.to, &rule.to_not, captures, &target.path),
        (Some(NamedTarget::External(name)), DependencyKind::External) => {
            target.package.as_ref() == Some(name)
        }
        (Some(NamedTarget::Builtin(name)), DependencyKind::Builtin) => target.path == *name,
        (Some(_), _) => false,
    }
}

impl JudgedSymbols {
    /// Whether a name is refused, by its whole path.
    fn refuses(&self, captures: &[Option<String>], path: &str) -> bool {
        match self {
            Self::Refused { names, globs } => {
                matches_any(names, captures, path)
                    || globs.iter().any(|(one, _)| one.matches(captures, path))
            }
            Self::LetGo(patterns) => !matches_any(patterns, captures, path),
        }
    }

    /// Whether what a binding pulls is refused. The target's own namespace says none of the names
    /// used below it: where the pack reads each of those by itself `symbols` lets it go.
    fn refuses_binding(
        &self,
        captures: &[Option<String>],
        binding: &Binding,
        reads_paths: bool,
        is_whole: bool,
    ) -> bool {
        if is_whole && !binding.is_namespace() {
            // One that is listed by its name is let go.
            return match self {
                Self::Refused { .. } => true,
                Self::LetGo(_) => self.refuses(captures, &binding.whole_path()),
            };
        }
        if binding.is_namespace() {
            return match self {
                Self::Refused { .. } => !reads_paths,
                Self::LetGo(_) => true,
            };
        }
        self.refuses(captures, &binding.whole_path())
    }

    /// Why a refused binding is, where it does not name what the rule is about.
    fn why(
        &self,
        captures: &[Option<String>],
        binding: &Binding,
        is_whole: bool,
    ) -> Option<String> {
        let is_named = matches!(self, Self::Refused { names, .. }
            if matches_any(names, captures, &binding.whole_path()));
        if binding.is_namespace() || is_whole && !is_named {
            return Some(
                "The import takes the whole module, and does not say which of its names it is for: \
                 import them by name."
                    .to_owned(),
            );
        }
        if !binding.glob {
            return None;
        }
        let path = binding.whole_path();
        match self {
            Self::Refused { names, .. } if matches_any(names, captures, &path) => None,
            Self::Refused { globs, .. } => {
                let (_, symbol) = globs.iter().find(|(one, _)| one.matches(captures, &path))?;
                Some(format!(
                    "The glob import may bring in what `{symbol}` refuses: import what you use by name."
                ))
            }
            Self::LetGo(_) => Some(
                "The glob import does not say which names it brings in: import what you use by name."
                    .to_owned(),
            ),
        }
    }
}

/// Whether a binding takes a package or a builtin whole by its default export, which may carry every
/// name of it, as `fs.readFile` of `import fs from "node:fs"`, however the rule names the target. One
/// of a file is a name like another.
fn is_whole_default(target: &ResolvedTarget, binding: &Binding, reads_paths: bool) -> bool {
    target.kind != DependencyKind::Local && !reads_paths && binding.symbol == "default"
}

/// The target of an edge as a finding of the rule names it: a package by its name, wherever it is
/// installed, where the rule is about one.
fn subject_of(rule: &CompiledImportRule, target: &ResolvedTarget) -> String {
    match &rule.names {
        Some(NamedTarget::External(name) | NamedTarget::Builtin(name)) => name.clone(),
        None => target.path.clone(),
    }
}

/// What the rule refuses of an edge: the edge itself, or each name it refuses of what is pulled
/// across, once for each, in the order first written. An import that pulls no name at all, as
/// `import "x"`, is refused by a rule over names, which cannot see what it is for. A declaration of
/// a module, `mod x;`, is no import of a name.
pub fn refused_of(
    rule: &CompiledImportRule,
    captures: &[Option<String>],
    target: &ResolvedTarget,
    pulled: Pulled<'_>,
) -> Vec<Refused> {
    if !reports(rule, captures, target) {
        return Vec::new();
    }
    let subject = subject_of(rule, target);
    let Some(symbols) = &rule.symbols else {
        return vec![Refused {
            subject,
            why: None,
            times: pulled.times,
        }];
    };
    let mut out: Vec<Refused> = Vec::new();
    if pulled.bare > 0 {
        out.push(Refused {
            subject: format!("{subject}#"),
            why: Some(
                "The import names nothing it takes, so the rule cannot see what it is for."
                    .to_owned(),
            ),
            times: pulled.bare,
        });
    }
    for binding in pulled.bindings.iter().filter(|one| !one.declares) {
        let is_whole = is_whole_default(target, binding, pulled.reads_paths);
        if !symbols.refuses_binding(captures, binding, pulled.reads_paths, is_whole) {
            continue;
        }
        let subject = format!("{subject}#{}", binding.whole_path());
        match out.iter_mut().find(|one| one.subject == subject) {
            Some(found) => found.times += 1,
            None => out.push(Refused {
                subject,
                why: symbols.why(captures, binding, is_whole),
                times: 1,
            }),
        }
    }
    out
}

/// Whether a finding with this subject may be the rule's.
pub fn names_subject(
    rule: &CompiledImportRule,
    captures: &[Option<String>],
    subject: &str,
) -> bool {
    let (target, name) = match &rule.symbols {
        None => (subject, None),
        Some(symbols) => match subject.rsplit_once('#') {
            Some((target, name)) => (target, Some((symbols, name))),
            None => return false,
        },
    };
    let is_target = match &rule.names {
        Some(NamedTarget::External(named) | NamedTarget::Builtin(named)) => named == target,
        None => target_allowed(&rule.to, &rule.to_not, captures, target),
    };
    // No name, and the target's own namespace, are refused by what they are.
    is_target
        && name.is_none_or(|(symbols, name)| {
            matches!(name, "" | "*")
                || name == "default" && rule.names.is_some()
                || symbols.refuses(captures, name)
        })
}

pub fn probe_target_of(to: &ImportProbeTarget) -> ResolvedTarget {
    match to {
        ImportProbeTarget::Local(path) => ResolvedTarget {
            path: path.clone(),
            kind: DependencyKind::Local,
            package: None,
        },
        ImportProbeTarget::External { external } => ResolvedTarget {
            path: external.clone(),
            kind: DependencyKind::External,
            package: Some(external.clone()),
        },
        ImportProbeTarget::Builtin { builtin } => ResolvedTarget {
            path: builtin.clone(),
            kind: DependencyKind::Builtin,
            package: None,
        },
    }
}

/// Every rule must report its own probe.
pub fn rules_failing_their_probe(rules: &[CompiledImportRule]) -> Vec<&CompiledImportRule> {
    rules
        .iter()
        .filter(
            |rule| match first_from_match(&rule.from, &rule.from_not, &rule.probe.from) {
                None => true,
                Some(captures) => {
                    let pulled = rule.probe.symbol.as_deref().map(Binding::at);
                    let pulled = Pulled {
                        bindings: pulled.as_slice(),
                        times: 1,
                        bare: 0,
                        reads_paths: true,
                    };
                    refused_of(rule, &captures, &probe_target_of(&rule.probe.to), pulled).is_empty()
                }
            },
        )
        .collect()
}

/// The rules whose `from` side selects this file, with the importer's captures.
pub fn rules_selecting<'r>(
    rules: &'r [CompiledImportRule],
    importer: &str,
) -> Vec<(&'r CompiledImportRule, Captures)> {
    rules
        .iter()
        .filter_map(|rule| {
            first_from_match(&rule.from, &rule.from_not, importer).map(|captures| (rule, captures))
        })
        .collect()
}
