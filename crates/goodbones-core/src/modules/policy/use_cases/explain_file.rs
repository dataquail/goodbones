//! `goodbones explain <file>`: which rules govern a file (`explain.command.ts`). A flat config
//! you grep; a tree you have to walk.

use crate::kernel::js_regex::JsRegex;
use crate::kernel::paths;
use crate::kernel::walked::Standing;
use crate::modules::policy::domain::exports::export_rules_selecting;
use crate::modules::policy::domain::imports::{
    CompiledImportRule, is_allowlist, is_prohibition, rules_selecting,
};
use crate::modules::policy::domain::members::member_rules_selecting;
use crate::modules::policy::domain::structure::{
    CompiledStructure, FileKind, keys_of, owes, required_siblings_of,
};
use crate::modules::policy::domain::surface::surface_rules_selecting;
use crate::modules::policy::load::LoadedPolicy;
use crate::ports::ModuleResolver;

/// A rule as `explain` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub message: String,
}

/// An import allowlist selecting the file: what it admits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowlist {
    pub name: String,
    pub patterns: Vec<String>,
    pub externals: Vec<String>,
}

/// A path that the file owes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owed {
    pub path: String,
    /// The regular expression that its text must match, as it is written.
    pub holding: Option<String>,
    /// The entry that asks for it; `None` where a string of the file's own key does.
    pub entry: Option<Named>,
}

/// What a strict folder has to do with a file, whatever its ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Strictness {
    /// It holds the file, and a key names it.
    Admitted(Named),
    /// It holds the file, and no key names it.
    Refused(Named),
    /// It is the nearest folder above with a rule: no key names the file's own folder.
    Stray(Named),
    /// It is in `folder`, which no walk enters: one finding of the rule, unless a key allows it.
    Unentered {
        folder: String,
        rule: Named,
        allowed: bool,
    },
    /// The rule would judge it, but it is in `folder`, which no walk enters and no strict rule is about.
    Unreached { folder: String, rule: Named },
    /// A `.gitignore` names it, and the walk for source does not take it in: the rule never judges it.
    Ignored(Named),
    /// The folder would be one of its own, and `key` takes it for itself.
    TakenOut { strict: String, key: String },
}

/// Some text that other files ask a file for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub entry: Named,
    /// The regular expression, as it is written.
    pub holding: String,
    /// The files that ask, in the order they were walked.
    pub by: Vec<String>,
}

impl Asked {
    /// Who asks: the first, and how many more.
    pub fn askers(&self) -> String {
        match self.by.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} and {} more", rest.len()),
        }
    }
}

/// What governs one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    /// The file, repo-relative.
    pub file: String,
    /// Why no pack reads it, for a source file: the rules below on what it says judge nothing.
    pub unread: Option<String>,
    pub allowlists: Vec<Allowlist>,
    pub prohibitions: Vec<Named>,
    /// The folder rules governing the file's folder, by name.
    pub lives_in: Vec<String>,
    pub strictness: Option<Strictness>,
    /// The naming rules, each with what it names the file by.
    pub named_by: Vec<(String, String)>,
    pub owes: Vec<Owed>,
    /// What its own text is asked for, by each rule and expression.
    pub asked: Vec<Asked>,
    /// The most lines it may have, by each rule that says so.
    pub lines: Vec<(Named, usize)>,
    pub exports: Vec<Named>,
    /// Each with the file that has to list the names it is about, where it asks that of one.
    pub members: Vec<(Named, Option<String>)>,
    pub surface: Vec<Named>,
    /// The graph rules, each with its kind: `cycles`, `orphans` or `reach`. Of an orphans rule it says
    /// too that the file is an entry of it as a build target.
    pub graph: Vec<(Named, &'static str)>,
}

fn matches(patterns: &[JsRegex], text: &str) -> bool {
    patterns.iter().any(|pattern| pattern.test(text))
}

fn scoped(within: &[JsRegex], within_not: &[JsRegex], file: &str) -> bool {
    matches(within, file) && !matches(within_not, file)
}

fn named(name: &str, message: &str) -> Named {
    Named {
        name: name.to_owned(),
        message: message.to_owned(),
    }
}

/// Entries that share an `id` are one rule, and are listed once.
fn once(rules: impl Iterator<Item = Named>) -> Vec<Named> {
    let mut out = Vec::new();
    for one in rules {
        if !out.contains(&one) {
            out.push(one);
        }
    }
    out
}

/// What each rule says the file owes, a path that entries of one `id` share once.
fn owed_by(structure: &CompiledStructure, file: &str) -> Vec<Owed> {
    let mut out = Vec::new();
    for rule in &structure.parity {
        if !owes(rule, file) {
            continue;
        }
        let entry = rule.from_root.then(|| named(&rule.name, &rule.message));
        for path in required_siblings_of(rule, file) {
            let owed = Owed {
                path,
                holding: rule.content.as_ref().map(ToString::to_string),
                entry: entry.clone(),
            };
            if entry.is_none() || !out.contains(&owed) {
                out.push(owed);
            }
        }
    }
    out
}

/// What the walks of `check` make of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whereabouts {
    /// What the walk for strict folders does.
    pub standing: Standing,
    /// Whether the walk for source takes it in, which it does though git ignores it.
    pub is_source: bool,
}

fn strictness_of(policy: &LoadedPolicy<'_>, found: &Whereabouts, file: &str) -> Option<Strictness> {
    let structure = &policy.structure;
    let kind = if found.is_source {
        FileKind::Source
    } else {
        match &found.standing {
            Standing::Entry(entry) if entry.unentered => {
                let Some(placed) = structure.placed_entry(entry) else {
                    let placed = structure.placed(file, FileKind::Other)?;
                    return Some(Strictness::Unreached {
                        folder: entry.path.clone(),
                        rule: named(placed.rule, placed.message),
                    });
                };
                return Some(Strictness::Unentered {
                    folder: entry.path.clone(),
                    rule: named(placed.rule, placed.message),
                    allowed: placed.admitted,
                });
            }
            Standing::Entry(_) => FileKind::Other,
            Standing::Ignored => {
                let placed = structure.placed(file, FileKind::Other);
                return placed.map(|one| Strictness::Ignored(named(one.rule, one.message)));
            }
            Standing::Outside => return None,
        }
    };
    let placed = structure.placed(file, kind);
    if let Some(placed) = placed.filter(|one| one.strict) {
        let rule = named(placed.rule, placed.message);
        return Some(if placed.stray {
            Strictness::Stray(rule)
        } else if placed.admitted {
            Strictness::Admitted(rule)
        } else {
            Strictness::Refused(rule)
        });
    }
    let (strict, taker) = structure.strict_but_for_a_key(file)?;
    Some(Strictness::TakenOut {
        strict: strict.to_owned(),
        key: keys_of(&policy.config, taker),
    })
}

/// What the files ask of the text of one, by the entries that state a `content`.
fn asked_of(structure: &CompiledStructure, files: &[String], file: &str) -> Vec<Asked> {
    let mut out: Vec<Asked> = Vec::new();
    for rule in &structure.parity {
        let Some(content) = &rule.content else {
            continue;
        };
        let asks = |one: &&String| {
            owes(rule, one)
                && required_siblings_of(rule, one)
                    .iter()
                    .any(|path| path == file)
        };
        let by: Vec<String> = files.iter().filter(asks).cloned().collect();
        let one = Asked {
            entry: named(&rule.name, &rule.message),
            holding: content.to_string(),
            by,
        };
        if !one.by.is_empty() && !out.contains(&one) {
            out.push(one);
        }
    }
    out
}

/// The externals an allowlist admits, in the order the manifest wrote them.
fn externals_of(policy: &LoadedPolicy<'_>, rule: &CompiledImportRule) -> Vec<String> {
    let mut rules = policy.import_rules.iter();
    let index = rules.position(|one| std::ptr::eq(one, rule));
    let lowered = index.and_then(|at| policy.lowered.imports.get(at));
    let stated = lowered.and_then(|one| one.externals.as_ref());
    let mut out: Vec<String> = Vec::new();
    for name in stated.into_iter().flatten() {
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

/// `walked` are the files that may ask something of this one, and `found` is where the walks have it.
pub fn explain_file_use_case(
    policy: &LoadedPolicy<'_>,
    walked: &[String],
    found: &Whereabouts,
    file: &str,
) -> Explanation {
    let relative = paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, file));
    let selected = rules_selecting(&policy.import_rules, &relative);

    let allowlists = selected
        .iter()
        .filter(|(rule, _)| is_allowlist(rule))
        .map(|(rule, _)| Allowlist {
            name: rule.name.clone(),
            patterns: rule
                .to_not
                .iter()
                .map(|one| one.source().to_owned())
                .collect(),
            externals: externals_of(policy, rule),
        })
        .collect();
    let prohibitions = selected
        .iter()
        .filter(|(rule, _)| is_prohibition(rule))
        .map(|(rule, _)| named(&rule.name, &rule.message));

    let structure = &policy.structure;
    let owes = owed_by(structure, &relative);
    let asked = asked_of(structure, walked, &relative);
    // One that no pack reads is not measured.
    let is_judged = policy.is_judged(&relative);
    let ceilings = structure
        .lines
        .iter()
        .filter(|one| is_judged && one.selects(&relative));
    let mut lines: Vec<(Named, usize)> = Vec::new();
    for rule in ceilings {
        let one = (named(&rule.name, &rule.message), rule.max);
        if !lines.contains(&one) {
            lines.push(one);
        }
    }
    let folder = paths::dirname(&relative);
    let lives_in = structure
        .folders
        .iter()
        .filter(|rule| matches(&rule.folder, &folder))
        .map(|rule| rule.name.clone())
        .collect();
    let named_by = structure
        .naming
        .iter()
        .filter(|rule| scoped(&rule.file, &rule.file_not, &relative))
        .map(|rule| {
            let by = if rule.same_as.is_some() {
                "its folder's own name".to_owned()
            } else {
                let shape = rule.convention.as_ref().map_or("", |one| one.source());
                if rule.whole {
                    format!("{shape}, up to the last dot")
                } else {
                    shape.to_owned()
                }
            };
            (rule.name.clone(), by)
        })
        .collect();

    let exports = export_rules_selecting(&policy.export_rules, &relative)
        .into_iter()
        .map(|(rule, _)| named(&rule.name, &rule.message))
        .collect();
    let mut members = Vec::new();
    for (rule, captures) in member_rules_selecting(&policy.member_rules, &relative) {
        let list = rule.listed_in.as_ref().map(|one| one.file(&captures));
        let one = (named(&rule.name, &rule.message), list);
        if !members.contains(&one) {
            members.push(one);
        }
    }
    let surface = surface_rules_selecting(&policy.surface_rules, &relative)
        .into_iter()
        .map(|(rule, _)| named(&rule.name, &rule.message));

    let graph_rules = &policy.graph;
    let mut graph: Vec<(Named, &'static str)> = Vec::new();
    for rule in &graph_rules.cycles {
        if scoped(&rule.within, &rule.within_not, &relative) {
            graph.push((named(&rule.name, &rule.message), "cycles"));
        }
    }
    for rule in &graph_rules.orphans {
        if scoped(&rule.within, &rule.within_not, &relative) {
            let is_target = rule.build_targets && policy.resolver.is_build_target(&relative);
            let kind = if is_target {
                "orphans, and a build target is an entry"
            } else {
                "orphans"
            };
            graph.push((named(&rule.name, &rule.message), kind));
        }
    }
    for rule in &graph_rules.reach {
        if scoped(&rule.from, &rule.from_not, &relative) {
            graph.push((named(&rule.name, &rule.message), "reach"));
        }
    }

    let unread = policy.why_unread(&relative);

    Explanation {
        strictness: strictness_of(policy, found, &relative),
        file: relative,
        unread,
        allowlists,
        prohibitions: once(prohibitions),
        lives_in,
        named_by,
        owes,
        asked,
        lines,
        exports,
        members,
        surface: once(surface),
        graph,
    }
}
