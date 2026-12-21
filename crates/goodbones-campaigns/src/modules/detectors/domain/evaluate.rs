//! One objective on one file (the second half of `core/campaigns.ts`). Evaluation is in two
//! passes: the leaves are evaluated in order of cost, an `all` stopping at the first file-level
//! term that fails; then every candidate the leaves produced is judged against the whole
//! detector.

use std::collections::HashSet;

use goodbones_core::kernel::facts::{ExportSite, MemberSite, MemberSubject, SourceFacts};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::js_text::is_js_whitespace;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::value::json_quote;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::policy::domain::structure::siblings_of;
use goodbones_core::ports::syntax_matcher::{
    Position, Range, SyntaxMatch, SyntaxRuleInvalid, SyntaxTree,
};
use goodbones_core::ports::{DependencyKind, FileSystem, ModuleResolver, ResolvedTarget};
use indexmap::IndexMap;
use thiserror::Error;

use crate::kernel::digest::{fnv1a_units, match_key_of};
use crate::modules::detectors::domain::compile::{
    CompiledBinding, CompiledDetector, CompiledMeasure, CompiledMeasureSource, CompiledNarrowing,
    CompiledObjective, LEAF_ORDER, Target, Unit,
};
use crate::modules::detectors::domain::report::js_number_of;
use crate::ports::{
    CampaignFunctions, FunctionAnswer, FunctionInput, ReportSource, ReportUnavailable,
};

/// What the evaluator is given for one file. `syntax` is the file parsed by the scope's
/// matcher, or `None` when there is none — a `syntax` term then matches nothing.
pub struct CampaignInput<'i> {
    pub file: &'i str,
    pub text: &'i str,
    pub facts: &'i SourceFacts,
    pub resolver: &'i dyn ModuleResolver,
    pub file_system: &'i dyn FileSystem,
    pub syntax: Option<&'i dyn SyntaxTree>,
    pub reports: &'i dyn ReportSource,
    pub functions: &'i dyn CampaignFunctions,
    /// The order the candidates are listed in: the process locale's, as `localeCompare` reads it.
    pub collation: &'i Collation,
}

/// What an evaluation cannot answer, which the oracle throws: a rule the syntax engine cannot
/// read, a report that cannot be had, a function that threw.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EvaluationError {
    #[error("{0}")]
    Syntax(#[from] SyntaxRuleInvalid),
    #[error("{0}")]
    Report(#[from] ReportUnavailable),
    #[error("the `fn` term {} failed on {file}: {detail}", json_quote(name))]
    Function {
        name: String,
        file: String,
        detail: String,
    },
}

/// A hit: a violation, the campaign and objective it belongs to, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignHit {
    pub violation: Violation,
    pub campaign: String,
    pub objective: String,
    pub range: Option<Range>,
}

/// A candidate the leaves produced: a declaration by name, or a match by its anchor and a hash
/// of its text. The key is the violation's subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub key: String,
    pub anchor: Option<String>,
    pub range: Option<Range>,
}

enum LeafAnswer {
    File(bool),
    Declaration {
        names: HashSet<String>,
        candidates: Vec<Candidate>,
    },
    Match {
        anchors: HashSet<String>,
        candidates: Vec<Candidate>,
    },
}

impl LeafAnswer {
    fn candidates(&self) -> &[Candidate] {
        match self {
            LeafAnswer::File(_) => &[],
            LeafAnswer::Declaration { candidates, .. } | LeafAnswer::Match { candidates, .. } => {
                candidates
            }
        }
    }

    /// In a `file` campaign every term is existential.
    fn holds_at_all(&self) -> bool {
        match self {
            LeafAnswer::File(holds) => *holds,
            other @ (LeafAnswer::Declaration { .. } | LeafAnswer::Match { .. }) => {
                !other.candidates().is_empty()
            }
        }
    }

    /// Whether the answer holds for one candidate.
    fn holds_for(&self, candidate: &Candidate, unit: Unit) -> bool {
        match self {
            LeafAnswer::File(holds) => *holds,
            LeafAnswer::Declaration { names, .. } => {
                if unit == Unit::Match {
                    candidate
                        .anchor
                        .as_ref()
                        .is_some_and(|anchor| names.contains(anchor))
                } else {
                    names.contains(&candidate.key)
                }
            }
            LeafAnswer::Match {
                anchors,
                candidates,
            } => {
                if unit == Unit::Declaration {
                    anchors.contains(&candidate.key)
                } else {
                    candidates.iter().any(|one| one.key == candidate.key)
                }
            }
        }
    }
}

/// Two matches with the same key are two entries: the second is `key~2`, the third `key~3`.
#[derive(Default)]
struct UniqueKeys {
    seen: IndexMap<String, usize>,
}

impl UniqueKeys {
    fn next(&mut self, key: String) -> String {
        let count = self.seen.get(&key).copied().unwrap_or(0) + 1;
        self.seen.insert(key.clone(), count);
        if count == 1 {
            key
        } else {
            format!("{key}~{count}")
        }
    }
}

fn any_matches(patterns: &[JsRegex], value: &str) -> bool {
    patterns.iter().any(|pattern| pattern.test(value))
}

fn target_matches(target: &Target, resolved: &ResolvedTarget) -> bool {
    match target {
        Target::Path(pattern) => pattern.test(&resolved.path),
        Target::External(name) => {
            resolved.kind == DependencyKind::External && resolved.package.as_deref() == Some(name)
        }
        Target::Builtin(name) => resolved.kind == DependencyKind::Builtin && resolved.path == *name,
    }
}

fn export_governed(term: &CompiledDetector, site: &ExportSite) -> bool {
    let CompiledDetector::Exports {
        name,
        kinds,
        declares,
        reexport,
    } = term
    else {
        return false;
    };
    if kinds.as_ref().is_some_and(|one| !one.contains(&site.kind)) {
        return false;
    }
    if declares
        .as_ref()
        .is_some_and(|one| !one.contains(&site.declares))
    {
        return false;
    }
    if reexport.is_some_and(|one| one != site.reexport) {
        return false;
    }
    name.is_empty() || any_matches(name, &site.name)
}

fn member_governed(term: &CompiledDetector, site: &MemberSite) -> bool {
    let CompiledDetector::Members {
        subject,
        name,
        inside,
        declares,
    } = term
    else {
        return false;
    };
    if *subject != site.subject {
        return false;
    }
    if !inside.is_empty()
        && !site
            .in_
            .as_ref()
            .is_some_and(|one| any_matches(inside, one))
    {
        return false;
    }
    if let Some(declares) = declares
        && !site.declares.is_some_and(|one| declares.contains(&one))
    {
        return false;
    }
    name.is_empty() || any_matches(name, &site.name)
}

fn is_identifier_start(one: char) -> bool {
    one.is_ascii_alphabetic() || one == '_' || one == '$'
}

fn is_identifier_part(one: char) -> bool {
    one.is_ascii_alphanumeric() || one == '_' || one == '$'
}

/// `/^[A-Za-z_$][\w$]*/`: the root identifier of a captured expression.
fn identifier_at_start(text: &str) -> Option<&str> {
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    if !is_identifier_start(first) {
        return None;
    }
    let end = chars
        .find(|(_, one)| !is_identifier_part(*one))
        .map_or(text.len(), |(at, _)| at);
    text.get(..end)
}

/// `/^\s*\.\s*([A-Za-z_$][\w$]*)/`: the member accessed right after the root.
fn accessed_member(rest: &str) -> Option<&str> {
    let after = rest.trim_start_matches(is_js_whitespace);
    let after = after.strip_prefix('.')?;
    identifier_at_start(after.trim_start_matches(is_js_whitespace))
}

/// A capture narrowed by what its root identifier is bound to.
fn binding_admits(narrowing: &CompiledBinding, captured: &str, input: &CampaignInput<'_>) -> bool {
    let Some(root) = identifier_at_start(captured) else {
        return false;
    };
    for specifier in &input.facts.specifiers {
        for binding in input.facts.bindings.get(specifier).into_iter().flatten() {
            if binding.local.as_deref() != Some(root) {
                continue;
            }
            let Ok(resolved) = input.resolver.resolve(input.file, specifier) else {
                return false;
            };
            if !target_matches(&narrowing.resolves, &resolved) {
                return false;
            }
            let Some(member) = &narrowing.member else {
                return true;
            };
            let accessed = if binding.kind == goodbones_core::kernel::facts::BindingKind::Named {
                Some(binding.symbol.as_str())
            } else {
                captured.get(root.len()..).and_then(accessed_member)
            };
            return accessed.is_some_and(|one| member.iter().any(|wanted| wanted == one));
        }
    }
    false
}

fn narrowed(
    narrowings: &[CompiledNarrowing],
    found: &SyntaxMatch,
    input: &CampaignInput<'_>,
) -> bool {
    narrowings.iter().all(|one| {
        let Some(captured) = found.captures.get(&one.capture) else {
            return false;
        };
        if one
            .regex
            .as_ref()
            .is_some_and(|regex| !regex.test(captured))
        {
            return false;
        }
        if one
            .binding
            .as_ref()
            .is_some_and(|binding| !binding_admits(binding, captured, input))
        {
            return false;
        }
        true
    })
}

fn declarations_of(names: impl IntoIterator<Item = String>) -> LeafAnswer {
    let mut ordered: Vec<String> = Vec::new();
    let mut set = HashSet::new();
    for name in names {
        if set.insert(name.clone()) {
            ordered.push(name);
        }
    }
    LeafAnswer::Declaration {
        names: set,
        candidates: ordered
            .into_iter()
            .map(|name| Candidate {
                key: name.clone(),
                anchor: Some(name),
                range: None,
            })
            .collect(),
    }
}

fn matches_of(candidates: Vec<Candidate>) -> LeafAnswer {
    LeafAnswer::Match {
        anchors: candidates
            .iter()
            .filter_map(|one| one.anchor.clone())
            .collect(),
        candidates,
    }
}

/// A diagnostic's position, as the matcher's zero-based integers. One before the file (a report's
/// line 0) stays negative, so it anchors on nothing; a fractional one is taken down to the
/// integer below it.
fn position_of(line: f64, column: f64) -> Position {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "`as` saturates, and a diagnostic's numbers are finite"
    )]
    let at = |value: f64| value.floor() as i64;
    Position {
        line: at(line),
        column: at(column),
    }
}

fn function_failed(name: &str, file: &str, detail: String) -> EvaluationError {
    EvaluationError::Function {
        name: name.to_owned(),
        file: file.to_owned(),
        detail,
    }
}

/// What the host's function answers for the file; `None` when it loaded no such function.
fn function_answer(
    name: &str,
    input: &CampaignInput<'_>,
) -> Result<Option<FunctionAnswer>, EvaluationError> {
    let asked = FunctionInput {
        file: input.file,
        text: input.text,
        facts: input.facts,
        syntax: input.syntax,
    };
    input
        .functions
        .call(name, &asked)
        .transpose()
        .map_err(|error| function_failed(name, input.file, error.0))
}

#[expect(
    clippy::too_many_lines,
    reason = "one match over every leaf term of a detector: each arm is short, and there are many"
)]
fn evaluate_leaf(
    term: &CompiledDetector,
    input: &CampaignInput<'_>,
) -> Result<LeafAnswer, EvaluationError> {
    Ok(match term {
        CompiledDetector::Path {
            file,
            file_not,
            subject,
            convention,
        } => {
            if any_matches(file_not, input.file) {
                return Ok(LeafAnswer::File(false));
            }
            for pattern in file {
                let Some(found) = pattern.exec(input.file) else {
                    continue;
                };
                let (Some(convention), Some(subject)) = (convention, subject) else {
                    return Ok(LeafAnswer::File(true));
                };
                let group = (subject.fract() == 0.0 && *subject >= 0.0)
                    .then(|| {
                        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "the subject is checked whole and not negative just above, and a group past usize saturates and finds nothing")]
                        let index = *subject as usize;
                        found.get(index).cloned().flatten()
                    })
                    .flatten();
                return Ok(LeafAnswer::File(
                    group.is_some_and(|one| convention.test(&one)),
                ));
            }
            LeafAnswer::File(false)
        }
        CompiledDetector::Imports { resolves, symbols } => {
            for specifier in &input.facts.specifiers {
                if let Some(wanted) = symbols {
                    let bound = input.facts.bindings.get(specifier);
                    if !bound
                        .into_iter()
                        .flatten()
                        .any(|binding| wanted.contains(&binding.symbol))
                    {
                        continue;
                    }
                }
                let Ok(resolved) = input.resolver.resolve(input.file, specifier) else {
                    continue;
                };
                if target_matches(resolves, &resolved) {
                    return Ok(LeafAnswer::File(true));
                }
            }
            LeafAnswer::File(false)
        }
        CompiledDetector::Exports { .. } => declarations_of(
            input
                .facts
                .export_sites
                .iter()
                .filter(|site| export_governed(term, site))
                .map(|site| site.name.clone()),
        ),
        CompiledDetector::Members { subject, .. } => {
            let sites: Vec<&MemberSite> = input
                .facts
                .member_sites
                .iter()
                .filter(|site| member_governed(term, site))
                .collect();
            // A called name sits in no declaration the facts know, so a `calls` term is a
            // statement about the file.
            if *subject == MemberSubject::Calls {
                return Ok(LeafAnswer::File(!sites.is_empty()));
            }
            declarations_of(sites.iter().filter_map(|site| site.in_.clone()))
        }
        CompiledDetector::Requires(templates) => LeafAnswer::File(
            siblings_of(templates, input.file)
                .iter()
                .all(|sibling| input.file_system.exists(sibling)),
        ),
        CompiledDetector::Content(regex) => LeafAnswer::File(regex.test(input.text)),
        CompiledDetector::Syntax { rule, narrowings } => {
            let Some(syntax) = input.syntax else {
                return Ok(matches_of(Vec::new()));
            };
            let mut unique = UniqueKeys::default();
            let mut candidates = Vec::new();
            for found in syntax.find_all(rule)? {
                if !narrowed(narrowings, &found, input) {
                    continue;
                }
                candidates.push(Candidate {
                    key: unique.next(match_key_of(found.anchor.as_deref(), &found.text)),
                    anchor: found.anchor.clone(),
                    range: Some(found.range),
                });
            }
            matches_of(candidates)
        }
        CompiledDetector::Report(report) => {
            // Each diagnostic is a match: anchored on the declaration at its position, keyed
            // by its code and a hash of its message.
            let mut unique = UniqueKeys::default();
            let mut candidates = Vec::new();
            for diagnostic in input.reports.diagnostics_of(&report.spec, input.file)? {
                if report
                    .codes
                    .as_ref()
                    .is_some_and(|codes| !codes.contains(&diagnostic.code))
                {
                    continue;
                }
                if report.codes_not.contains(&diagnostic.code) {
                    continue;
                }
                let position = position_of(diagnostic.line, diagnostic.column);
                let anchor = input.syntax.and_then(|syntax| syntax.anchor_at(position));
                let code = if diagnostic.code.is_empty() {
                    String::new()
                } else {
                    format!("{}#", diagnostic.code)
                };
                candidates.push(Candidate {
                    key: unique.next(format!(
                        "{}#{code}{}",
                        anchor.as_deref().unwrap_or(""),
                        fnv1a_units(&diagnostic.message)
                    )),
                    anchor,
                    range: Some(Range {
                        start: position,
                        end: position,
                    }),
                });
            }
            matches_of(candidates)
        }
        CompiledDetector::Fn(name) => {
            let answered = match function_answer(name, input)? {
                // The loader refuses a manifest naming a function the host did not load.
                None => return Ok(LeafAnswer::File(false)),
                Some(FunctionAnswer::Verdict(holds)) => return Ok(LeafAnswer::File(holds)),
                Some(FunctionAnswer::Subjects(found)) => {
                    return Ok(matches_of(
                        found
                            .into_iter()
                            .map(|one| Candidate {
                                key: one.subject.clone(),
                                anchor: Some(one.subject),
                                range: one.range,
                            })
                            .collect(),
                    ));
                }
                Some(FunctionAnswer::Number(_)) => "a number".to_owned(),
                Some(FunctionAnswer::Other(described)) => described,
            };
            return Err(function_failed(
                name,
                input.file,
                format!(
                    "it answered {answered}. A predicate answers a boolean, or a list of `{{ subject, range? }}` whose `subject` is a string"
                ),
            ));
        }
        CompiledDetector::All(_) | CompiledDetector::Any(_) | CompiledDetector::Not(_) => {
            LeafAnswer::File(false)
        }
    })
}

/// Whether every leaf under a node answers about the file.
fn is_file_level(term: &CompiledDetector, unit: Unit) -> bool {
    unit == Unit::File
        || term
            .leaf_terms()
            .iter()
            .all(|leaf| !matches!(*leaf, "exports" | "members" | "syntax" | "report" | "fn"))
}

fn cost_of(detector: &CompiledDetector) -> usize {
    match detector {
        CompiledDetector::All(terms) | CompiledDetector::Any(terms) => {
            terms.iter().map(cost_of).max().unwrap_or(0)
        }
        CompiledDetector::Not(term) => cost_of(term),
        leaf @ (CompiledDetector::Path { .. }
        | CompiledDetector::Imports { .. }
        | CompiledDetector::Exports { .. }
        | CompiledDetector::Members { .. }
        | CompiledDetector::Requires(_)
        | CompiledDetector::Content(_)
        | CompiledDetector::Syntax { .. }
        | CompiledDetector::Report(_)
        | CompiledDetector::Fn(_)) => LEAF_ORDER
            .iter()
            .position(|one| *one == leaf.kind())
            .unwrap_or(0),
    }
}

fn by_cost(terms: &[CompiledDetector]) -> Vec<&CompiledDetector> {
    let mut sorted: Vec<&CompiledDetector> = terms.iter().collect();
    sorted.sort_by_key(|one| cost_of(one));
    sorted
}

/// The leaves answered so far, by identity, in the order first asked.
struct Evaluation<'d, 'i, 'x> {
    input: &'x CampaignInput<'i>,
    answers: Vec<(&'d CompiledDetector, LeafAnswer)>,
}

impl<'d, 'i, 'x> Evaluation<'d, 'i, 'x> {
    fn new(input: &'x CampaignInput<'i>) -> Self {
        Self {
            input,
            answers: Vec::new(),
        }
    }

    fn leaf(&mut self, term: &'d CompiledDetector) -> Result<&LeafAnswer, EvaluationError> {
        let at = match self
            .answers
            .iter()
            .position(|(one, _)| std::ptr::eq(*one, term))
        {
            Some(at) => at,
            None => {
                let answer = evaluate_leaf(term, self.input)?;
                self.answers.push((term, answer));
                self.answers.len() - 1
            }
        };
        self.answers
            .get(at)
            .map(|(_, answer)| answer)
            .ok_or_else(|| {
                EvaluationError::Syntax(SyntaxRuleInvalid {
                    detail: "an answer went missing".to_owned(),
                })
            })
    }

    fn judge(
        &mut self,
        term: &'d CompiledDetector,
        candidate: Option<&Candidate>,
        unit: Unit,
    ) -> Result<bool, EvaluationError> {
        match term {
            CompiledDetector::All(terms) => {
                for one in terms {
                    if !self.judge(one, candidate, unit)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            CompiledDetector::Any(terms) => {
                for one in terms {
                    if self.judge(one, candidate, unit)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            CompiledDetector::Not(inner) => Ok(!self.judge(inner, candidate, unit)?),
            leaf @ (CompiledDetector::Path { .. }
            | CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_)
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Report(_)
            | CompiledDetector::Fn(_)) => {
                let answer = self.leaf(leaf)?;
                Ok(match candidate {
                    None => answer.holds_at_all(),
                    Some(candidate) => answer.holds_for(candidate, unit),
                })
            }
        }
    }

    /// The first pass: the leaves that decide anything, cheapest first.
    fn prepare(
        &mut self,
        term: &'d CompiledDetector,
        unit: Unit,
    ) -> Result<Option<bool>, EvaluationError> {
        match term {
            CompiledDetector::All(terms) => {
                for child in by_cost(terms) {
                    if self.prepare(child, unit)? == Some(false) {
                        return Ok(Some(false));
                    }
                }
                Ok(None)
            }
            CompiledDetector::Any(terms) => {
                for child in by_cost(terms) {
                    if self.prepare(child, unit)? == Some(true) && unit == Unit::File {
                        return Ok(Some(true));
                    }
                }
                Ok(None)
            }
            CompiledDetector::Not(inner) => Ok(self.prepare(inner, unit)?.map(|verdict| !verdict)),
            leaf @ (CompiledDetector::Path { .. }
            | CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_)
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Report(_)
            | CompiledDetector::Fn(_)) => {
                if !is_file_level(leaf, unit) {
                    self.leaf(leaf)?;
                    return Ok(None);
                }
                Ok(Some(self.leaf(leaf)?.holds_at_all()))
            }
        }
    }

    /// Every candidate the leaves produced, by key, sorted as `localeCompare` sorts.
    fn universe(&self, unit: Unit) -> Vec<Candidate> {
        let mut by_key: IndexMap<String, Candidate> = IndexMap::new();
        for (_, answer) in &self.answers {
            match answer {
                LeafAnswer::File(_) => {}
                LeafAnswer::Match { candidates, .. } if unit == Unit::Declaration => {
                    // A match sources the declaration it sits in; one at the top level sits in
                    // none and sources nothing.
                    for one in candidates {
                        let Some(anchor) = &one.anchor else {
                            continue;
                        };
                        if by_key.contains_key(anchor) {
                            continue;
                        }
                        by_key.insert(
                            anchor.clone(),
                            Candidate {
                                key: anchor.clone(),
                                anchor: Some(anchor.clone()),
                                range: one.range,
                            },
                        );
                    }
                }
                LeafAnswer::Declaration { .. } if unit == Unit::Match => {}
                other @ (LeafAnswer::Declaration { .. } | LeafAnswer::Match { .. }) => {
                    for one in other.candidates() {
                        if !by_key.contains_key(&one.key) {
                            by_key.insert(one.key.clone(), one.clone());
                        }
                    }
                }
            }
        }
        let mut all: Vec<Candidate> = by_key.into_values().collect();
        all.sort_by(|left, right| self.input.collation.compare(&left.key, &right.key));
        all
    }
}

/// `candidatesOf`: the candidates a detector produces on one file at a unit, as the perimeter
/// and the sector terms ask it.
pub fn candidates_of(
    detect: &CompiledDetector,
    unit: Unit,
    input: &CampaignInput<'_>,
) -> Result<Vec<Candidate>, EvaluationError> {
    let mut evaluation = Evaluation::new(input);
    let verdict = evaluation.prepare(detect, unit)?;
    if unit == Unit::File {
        let holds = match verdict {
            Some(one) => one,
            None => evaluation.judge(detect, None, Unit::File)?,
        };
        return Ok(if holds {
            vec![Candidate {
                key: String::new(),
                anchor: None,
                range: None,
            }]
        } else {
            Vec::new()
        });
    }
    if verdict == Some(false) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for candidate in evaluation.universe(unit) {
        if evaluation.judge(detect, Some(&candidate), unit)? {
            out.push(candidate);
        }
    }
    Ok(out)
}

fn hit_of(rule: &CompiledObjective, file: &str, candidate: Candidate) -> CampaignHit {
    CampaignHit {
        violation: Violation {
            kind: ViolationKind::Campaign,
            rule_name: rule.name.clone(),
            message: rule.message.clone(),
            file: file.to_owned(),
            subject: (rule.unit != Unit::File).then_some(candidate.key),
        },
        campaign: rule.campaign.clone(),
        objective: rule.id.clone(),
        range: candidate.range,
    }
}

/// `evaluateObjective`: one objective on one file. One with no per-file detector answers
/// nothing here.
pub fn evaluate_objective(
    rule: &CompiledObjective,
    input: &CampaignInput<'_>,
) -> Result<Vec<CampaignHit>, EvaluationError> {
    let Some(detect) = &rule.detect else {
        return Ok(Vec::new());
    };
    Ok(candidates_of(detect, rule.unit, input)?
        .into_iter()
        .map(|candidate| hit_of(rule, input.file, candidate))
        .collect())
}

/// `evaluateObjectives`.
pub fn evaluate_objectives(
    selected: &[&CompiledObjective],
    input: &CampaignInput<'_>,
) -> Result<Vec<CampaignHit>, EvaluationError> {
    let mut out = Vec::new();
    for rule in selected {
        out.extend(evaluate_objective(rule, input)?);
    }
    Ok(out)
}

/// `needsSyntax`: whether any detector reads the syntax tree — the parse a host skips when none
/// does.
pub fn needs_syntax(detectors: &[&CompiledDetector]) -> bool {
    detectors.iter().any(|detect| {
        detect
            .leaf_terms()
            .iter()
            .any(|leaf| matches!(*leaf, "syntax" | "report" | "fn"))
    })
}

// ---------------------------------------------------------------------------------------------
// Scalar objectives: a number per file, summed per sector.

/// `Math.round(value * 1e6) / 1e6`: six decimals, rounding half up.
pub fn round_measure(value: f64) -> f64 {
    (value * 1e6 + 0.5).floor() / 1e6
}

fn measure_source(
    source: &CompiledMeasureSource,
    input: &CampaignInput<'_>,
) -> Result<f64, EvaluationError> {
    Ok(match source {
        CompiledMeasureSource::Lines => {
            let lines = input
                .text
                .split('\n')
                .filter(|line| line.chars().any(|one| !is_js_whitespace(one)))
                .count();
            #[expect(
                clippy::cast_precision_loss,
                reason = "a line count is a measure's JavaScript number, and no file has 2^53 lines"
            )]
            let lines = lines as f64;
            lines
        }
        CompiledMeasureSource::Files => 1.0,
        CompiledMeasureSource::Report(detect) => {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a match count is a measure's JavaScript number, far below 2^53"
            )]
            let count = candidates_of(detect, Unit::Match, input)?.len() as f64;
            count
        }
        // Anything but a finite number of zero or more is `NaN`, which `check` refuses.
        CompiledMeasureSource::Fn(CompiledDetector::Fn(name)) => {
            match function_answer(name, input)? {
                Some(FunctionAnswer::Number(number)) if number.is_finite() && number >= 0.0 => {
                    number
                }
                _ => f64::NAN,
            }
        }
        CompiledMeasureSource::Fn(_) => f64::NAN,
    })
}

/// What one file contributes: to the sum, or to a ratio's two sums.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeasureParts {
    pub of: f64,
    pub per: f64,
}

impl MeasureParts {
    pub fn plus(self, other: MeasureParts) -> MeasureParts {
        MeasureParts {
            of: self.of + other.of,
            per: self.per + other.per,
        }
    }
}

/// `measureFile`.
pub fn measure_file(
    measure: &CompiledMeasure,
    input: &CampaignInput<'_>,
) -> Result<MeasureParts, EvaluationError> {
    Ok(match measure {
        CompiledMeasure::Ratio { of, per, .. } => MeasureParts {
            of: measure_source(of, input)?,
            per: measure_source(per, input)?,
        },
        CompiledMeasure::Sum(of) => MeasureParts {
            of: measure_source(of, input)?,
            per: 0.0,
        },
        CompiledMeasure::Command { .. } => MeasureParts::default(),
    })
}

/// `valueOfParts`: the sum, or `scale × Σof / Σper` (0 where the denominator is).
pub fn value_of_parts(measure: &CompiledMeasure, parts: MeasureParts) -> f64 {
    let CompiledMeasure::Ratio { scale, .. } = measure else {
        return round_measure(parts.of);
    };
    if parts.per == 0.0 {
        return if parts.of.is_nan() { f64::NAN } else { 0.0 };
    }
    round_measure(scale * parts.of / parts.per)
}

/// `numberFromOutput`: a command's output as a number, `NaN` when it reads as none.
pub fn number_from_output(measure: &CompiledMeasure, output: &str) -> f64 {
    let CompiledMeasure::Command { pattern, .. } = measure else {
        return f64::NAN;
    };
    let text: Option<String> = match pattern {
        None => Some(output.trim_matches(is_js_whitespace).to_owned()),
        Some(pattern) => pattern.exec_named(output).and_then(|groups| {
            groups
                .into_iter()
                .find(|(name, _)| name == "value")
                .and_then(|(_, value)| value)
        }),
    };
    let Some(text) = text else {
        return f64::NAN;
    };
    let trimmed = text.trim_matches(is_js_whitespace);
    if trimmed.is_empty() {
        return f64::NAN;
    }
    let value = js_number_of(trimmed);
    if value.is_finite() {
        round_measure(value)
    } else {
        f64::NAN
    }
}

/// `distanceToTarget`: how far a scalar is from being met, 0 once there.
pub fn distance_to_target(objective: &CompiledObjective, value: f64) -> f64 {
    let Some(target) = objective.target else {
        return 0.0;
    };
    if value.is_nan() {
        return 1.0;
    }
    let distance = if objective.direction == "down" {
        value - target
    } else {
        target - value
    };
    round_measure(distance).max(0.0)
}

// ---------------------------------------------------------------------------------------------
// Explaining a detector: one line per leaf term, every leaf evaluated.

/// One leaf term: how it reads, and what it answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermAnswer {
    pub term: String,
    pub answer: bool,
    /// For a declaration- or match-level term: how many candidates it found.
    pub count: Option<usize>,
}

/// `RegExp.prototype.source`: the pattern as a regular-expression literal would write it.
pub fn regex_source(regex: &JsRegex) -> String {
    let source = regex.source();
    if source.is_empty() {
        return "(?:)".to_owned();
    }
    let mut out = String::new();
    let mut escaped = false;
    let mut in_class = false;
    for one in source.chars() {
        if escaped {
            out.push(one);
            escaped = false;
            continue;
        }
        match one {
            '\\' => {
                out.push(one);
                escaped = true;
            }
            '[' => {
                in_class = true;
                out.push(one);
            }
            ']' => {
                in_class = false;
                out.push(one);
            }
            '/' if !in_class => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other => out.push(other),
        }
    }
    out
}

fn slashed(patterns: &[JsRegex]) -> String {
    patterns
        .iter()
        .map(|one| format!("/{}/", regex_source(one)))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn describe_target(target: &Target) -> String {
    match target {
        Target::Path(pattern) => format!("/{}/", regex_source(pattern)),
        Target::External(name) => format!("external {name}"),
        Target::Builtin(name) => format!("builtin {name}"),
    }
}

/// `describeTerm`.
pub fn describe_term(term: &CompiledDetector) -> String {
    match term {
        CompiledDetector::Path { file, .. } => format!("path {}", slashed(file)),
        CompiledDetector::Imports { resolves, symbols } => format!(
            "imports {}{}",
            describe_target(resolves),
            symbols
                .as_ref()
                .map_or(String::new(), |one| format!(" {{ {} }}", one.join(", ")))
        ),
        CompiledDetector::Exports { name, kinds, .. } => format!(
            "exports{}{}",
            if name.is_empty() {
                String::new()
            } else {
                format!(" {}", slashed(name))
            },
            kinds.as_ref().map_or(String::new(), |one| format!(
                " [{}]",
                one.iter()
                    .map(|kind| kind.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        ),
        CompiledDetector::Members { subject, name, .. } => format!(
            "members ({}){}",
            subject.as_str(),
            if name.is_empty() {
                String::new()
            } else {
                format!(" {}", slashed(name))
            }
        ),
        CompiledDetector::Requires(templates) => format!("requires {}", templates.join(", ")),
        CompiledDetector::Content(regex) => format!("content /{}/", regex_source(regex)),
        CompiledDetector::Syntax { rule, .. } => format!("syntax {rule}"),
        CompiledDetector::Report(report) => format!(
            "report {} {}{}",
            report.spec.format,
            match &report.spec.command {
                None => format!(
                    "file {}",
                    report.spec.file.as_deref().unwrap_or(&[]).join(", ")
                ),
                Some(commands) => commands
                    .iter()
                    .map(|one| format!("`{one}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
            },
            report
                .codes_listed
                .as_ref()
                .map_or(String::new(), |one| format!(" [{}]", one.join(", ")))
        ),
        CompiledDetector::Fn(name) => format!("fn {name}"),
        other
        @ (CompiledDetector::All(_) | CompiledDetector::Any(_) | CompiledDetector::Not(_)) => {
            other.kind().to_owned()
        }
    }
}

/// `explainDetector`: one line per leaf term, with no short-circuit.
pub fn explain_detector(
    detect: Option<&CompiledDetector>,
    input: &CampaignInput<'_>,
) -> Result<Vec<TermAnswer>, EvaluationError> {
    fn walk<'d>(
        term: &'d CompiledDetector,
        negated: bool,
        evaluation: &mut Evaluation<'d, '_, '_>,
        lines: &mut Vec<TermAnswer>,
    ) -> Result<(), EvaluationError> {
        match term {
            CompiledDetector::All(terms) | CompiledDetector::Any(terms) => {
                for one in terms {
                    walk(one, negated, evaluation, lines)?;
                }
            }
            CompiledDetector::Not(inner) => walk(inner, !negated, evaluation, lines)?,
            leaf @ (CompiledDetector::Path { .. }
            | CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_)
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Report(_)
            | CompiledDetector::Fn(_)) => {
                let answer = evaluation.leaf(leaf)?;
                lines.push(TermAnswer {
                    term: format!(
                        "{}{}",
                        if negated { "not " } else { "" },
                        describe_term(leaf)
                    ),
                    answer: answer.holds_at_all(),
                    count: match answer {
                        LeafAnswer::File(_) => None,
                        other @ (LeafAnswer::Declaration { .. } | LeafAnswer::Match { .. }) => {
                            Some(other.candidates().len())
                        }
                    },
                });
            }
        }
        Ok(())
    }
    let Some(detect) = detect else {
        return Ok(Vec::new());
    };
    let mut evaluation = Evaluation::new(input);
    let mut lines = Vec::new();
    walk(detect, false, &mut evaluation, &mut lines)?;
    Ok(lines)
}
