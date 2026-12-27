//! A lowered campaign compiled for evaluation (the first half of `core/campaigns.ts`): every
//! pattern a `RegExp`, in the order the oracle compiles them, so the first uncompilable one is
//! the one refused.

use std::collections::HashSet;

use goodbones_core::kernel::errors::PatternInvalid;
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind, MemberSubject};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::modules::manifest::domain::glob::{ended, parted};
use goodbones_core::modules::manifest::domain::rules::{ImportProbeTarget, PatternList};
use goodbones_core::modules::policy::domain::patterns::{compile_pattern, compile_patterns};

use crate::modules::manifest::domain::rules::{
    CampaignRule, Detector, EndStateOf, Measure, MeasureSource, ObjectiveRule, PerimeterRule,
    PhaseRule, Probes, ReportTerm, SectorTerm,
};
use crate::ports::ReportSpec;

/// What an `imports` term or a binding narrowing resolves to.
#[derive(Debug, Clone)]
pub enum Target {
    Path(JsRegex),
    External(String),
    Builtin(String),
}

#[derive(Debug, Clone)]
pub struct CompiledBinding {
    pub resolves: Target,
    pub member: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct CompiledNarrowing {
    pub capture: String,
    pub regex: Option<JsRegex>,
    pub binding: Option<CompiledBinding>,
}

#[derive(Debug, Clone)]
pub struct CompiledReport {
    pub spec: ReportSpec,
    pub codes: Option<HashSet<String>>,
    /// In the order written, for `explain`.
    pub codes_listed: Option<Vec<String>>,
    pub codes_not: HashSet<String>,
}

/// `CompiledDetector`.
#[derive(Debug, Clone)]
pub enum CompiledDetector {
    All(Vec<CompiledDetector>),
    Any(Vec<CompiledDetector>),
    Not(Box<CompiledDetector>),
    Path {
        file: Vec<JsRegex>,
        file_not: Vec<JsRegex>,
        subject: Option<f64>,
        convention: Option<JsRegex>,
    },
    Imports {
        resolves: Target,
        symbols: Option<Vec<String>>,
    },
    Exports {
        name: Vec<JsRegex>,
        kinds: Option<Vec<BindingKind>>,
        declares: Option<Vec<DeclarationKind>>,
        reexport: Option<bool>,
    },
    Members {
        subject: MemberSubject,
        name: Vec<JsRegex>,
        inside: Vec<JsRegex>,
        declares: Option<Vec<DeclarationKind>>,
    },
    Requires(Vec<String>),
    Content(JsRegex),
    Syntax {
        rule: serde_json::Value,
        narrowings: Vec<CompiledNarrowing>,
    },
    Report(CompiledReport),
    Fn(String),
}

/// The leaf kinds, in the order the evaluator ranks them by cost.
pub const LEAF_ORDER: [&str; 9] = [
    "path", "imports", "exports", "members", "requires", "content", "syntax", "report", "fn",
];

impl CompiledDetector {
    /// The leaf's kind, or the node's.
    pub fn kind(&self) -> &'static str {
        match self {
            CompiledDetector::All(_) => "all",
            CompiledDetector::Any(_) => "any",
            CompiledDetector::Not(_) => "not",
            CompiledDetector::Path { .. } => "path",
            CompiledDetector::Imports { .. } => "imports",
            CompiledDetector::Exports { .. } => "exports",
            CompiledDetector::Members { .. } => "members",
            CompiledDetector::Requires(_) => "requires",
            CompiledDetector::Content(_) => "content",
            CompiledDetector::Syntax { .. } => "syntax",
            CompiledDetector::Report(_) => "report",
            CompiledDetector::Fn(_) => "fn",
        }
    }

    /// `leafTermsOf`: the leaf kinds the detector holds, in order.
    pub fn leaf_terms(&self) -> Vec<&'static str> {
        match self {
            CompiledDetector::All(terms) | CompiledDetector::Any(terms) => terms
                .iter()
                .flat_map(CompiledDetector::leaf_terms)
                .collect(),
            CompiledDetector::Not(term) => term.leaf_terms(),
            leaf @ (CompiledDetector::Path { .. }
            | CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_)
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Report(_)
            | CompiledDetector::Fn(_)) => vec![leaf.kind()],
        }
    }

    /// `reportSpecsOf`: what each `report` term asks its source for.
    pub fn report_specs(&self) -> Vec<&ReportSpec> {
        match self {
            CompiledDetector::All(terms) | CompiledDetector::Any(terms) => {
                terms.iter().flat_map(Self::report_specs).collect()
            }
            CompiledDetector::Not(term) => term.report_specs(),
            CompiledDetector::Report(report) => vec![&report.spec],
            CompiledDetector::Path { .. }
            | CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_)
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Fn(_) => Vec::new(),
        }
    }

    /// Whether a file its pack cannot parse may be answered otherwise than it would be parsed.
    ///
    /// `imports`, `exports` and `members` read the facts. A `fn` is handed them. `syntax` reads
    /// another parser's tree, which recovers from an error in its own way and may lose or move a
    /// match. So may the declaration that a diagnostic of a `report` is anchored on, which a file
    /// as a whole does not ask. `path`, `requires` and `content` read no tree at all.
    pub fn reads_a_parse(&self, unit: Unit) -> bool {
        match self {
            CompiledDetector::All(terms) | CompiledDetector::Any(terms) => {
                terms.iter().any(|term| term.reads_a_parse(unit))
            }
            CompiledDetector::Not(term) => term.reads_a_parse(unit),
            CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Fn(_) => true,
            CompiledDetector::Report(_) => unit != Unit::File,
            CompiledDetector::Path { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_) => false,
        }
    }

    /// Each `fn` term's name, in order.
    pub fn referenced_functions(&self) -> Vec<String> {
        match self {
            CompiledDetector::All(terms) | CompiledDetector::Any(terms) => terms
                .iter()
                .flat_map(CompiledDetector::referenced_functions)
                .collect(),
            CompiledDetector::Not(term) => term.referenced_functions(),
            CompiledDetector::Fn(name) => vec![name.clone()],
            CompiledDetector::Path { .. }
            | CompiledDetector::Imports { .. }
            | CompiledDetector::Exports { .. }
            | CompiledDetector::Members { .. }
            | CompiledDetector::Requires(_)
            | CompiledDetector::Content(_)
            | CompiledDetector::Syntax { .. }
            | CompiledDetector::Report(_) => Vec::new(),
        }
    }
}

/// `CompiledSectorTerm`.
#[expect(
    clippy::large_enum_variant,
    reason = "compiled once per load, so a variant's size costs nothing worth a box"
)]
#[derive(Debug, Clone)]
pub enum CompiledSectorTerm {
    Has(CompiledDetector),
    OneRoot,
    OneHost(Vec<JsRegex>),
}

#[derive(Debug, Clone)]
pub enum CompiledMeasureSource {
    Lines,
    Files,
    /// The report term compiled as a detector, counted at `match`.
    Report(CompiledDetector),
    /// An `fn` detector read as a number.
    Fn(CompiledDetector),
}

#[expect(
    clippy::large_enum_variant,
    reason = "compiled once per load, so a variant's size costs nothing worth a box"
)]
#[derive(Debug, Clone)]
pub enum CompiledMeasure {
    Sum(CompiledMeasureSource),
    Ratio {
        of: CompiledMeasureSource,
        per: CompiledMeasureSource,
        scale: f64,
    },
    Command {
        command: String,
        pattern: Option<JsRegex>,
    },
}

impl CompiledMeasure {
    pub fn sources(&self) -> Vec<&CompiledMeasureSource> {
        match self {
            CompiledMeasure::Sum(of) => vec![of],
            CompiledMeasure::Ratio { of, per, .. } => vec![of, per],
            CompiledMeasure::Command { .. } => Vec::new(),
        }
    }
}

/// The unit a per-file detector answers at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    File,
    Declaration,
    Match,
}

impl Unit {
    pub fn of(holdout: &str) -> Unit {
        match holdout {
            "file" => Unit::File,
            "match" => Unit::Match,
            _ => Unit::Declaration,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Unit::File => "file",
            Unit::Declaration => "declaration",
            Unit::Match => "match",
        }
    }
}

/// `CompiledObjective`.
#[derive(Debug, Clone)]
pub struct CompiledObjective {
    pub name: String,
    pub id: String,
    pub campaign: String,
    pub message: String,
    pub intent: Option<String>,
    pub holdout: Option<String>,
    pub unit: Unit,
    pub detect: Option<CompiledDetector>,
    pub sector: Option<CompiledSectorTerm>,
    pub end_state: Option<EndStateOf>,
    pub measure: Option<CompiledMeasure>,
    pub direction: String,
    pub tolerance: f64,
    pub target: Option<f64>,
    pub until: Option<String>,
    pub over_shared: bool,
    pub on_ahead: Option<String>,
    pub probes: Probes,
}

impl CompiledObjective {
    /// `detectorOf`: its own detector, or the one its `has` term quantifies.
    pub fn detector(&self) -> Option<&CompiledDetector> {
        self.detect.as_ref().or(match &self.sector {
            Some(CompiledSectorTerm::Has(detect)) => Some(detect),
            _ => None,
        })
    }

    /// `measureDetectorsOf`: the detectors a scalar objective reads a file through.
    pub fn measure_detectors(&self) -> Vec<&CompiledDetector> {
        self.measure.as_ref().map_or_default(|measure| {
            measure
                .sources()
                .into_iter()
                .filter_map(|source| match source {
                    CompiledMeasureSource::Report(detect) | CompiledMeasureSource::Fn(detect) => {
                        Some(detect)
                    }
                    CompiledMeasureSource::Lines | CompiledMeasureSource::Files => None,
                })
                .collect()
        })
    }

    /// Whether what it finds may be another where a file is not parsed.
    pub fn reads_a_parse(&self) -> bool {
        // A measure counts a report's diagnostics, wherever each is anchored.
        let measured = self.measure_detectors();
        let in_sector = match &self.sector {
            Some(CompiledSectorTerm::Has(detect)) => detect.reads_a_parse(Unit::File),
            Some(CompiledSectorTerm::OneRoot | CompiledSectorTerm::OneHost(_)) | None => false,
        };
        in_sector
            || self
                .detect
                .as_ref()
                .is_some_and(|one| one.reads_a_parse(self.unit))
            || measured.iter().any(|one| one.reads_a_parse(Unit::File))
            // Where files stand and what stands beside them is all that `structure` asks.
            || self
                .end_state
                .as_ref()
                .is_some_and(|one| one.family != "structure")
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "compiled once per load, so a variant's size costs nothing worth a box"
)]
#[derive(Debug, Clone)]
pub enum CompiledPerimeter {
    File,
    Nx,
    Glob(Vec<JsRegex>),
    Marker {
        marker: Vec<JsRegex>,
        probes: Option<(Vec<String>, Vec<String>)>,
    },
    Match {
        detect: CompiledDetector,
        unit: Unit,
        probes: Probes,
    },
}

impl CompiledPerimeter {
    pub fn kind(&self) -> &'static str {
        match self {
            CompiledPerimeter::File => "file",
            CompiledPerimeter::Nx => "nx",
            CompiledPerimeter::Glob(_) => "glob",
            CompiledPerimeter::Marker { .. } => "marker",
            CompiledPerimeter::Match { .. } => "match",
        }
    }
}

/// `CompiledCampaign`.
#[derive(Debug, Clone)]
pub struct CompiledCampaign {
    pub name: String,
    pub id: String,
    pub title: Option<String>,
    pub why: Option<String>,
    pub owner: Option<String>,
    pub scope: Vec<JsRegex>,
    pub extensions: Vec<String>,
    pub legacy: Option<Vec<JsRegex>>,
    pub shared: Option<Vec<JsRegex>>,
    pub perimeter: Option<CompiledPerimeter>,
    pub on_touch: Option<String>,
    pub on_ahead: Option<String>,
    pub phases: Vec<PhaseRule>,
    pub objectives: Vec<CompiledObjective>,
    pub stale_after: Option<f64>,
    pub on_complete: String,
}

impl CompiledCampaign {
    /// `detectorsOf`: every detector it holds — its objectives' (a `has` term's and a measure's
    /// included) and its perimeter's.
    pub fn detectors(&self) -> Vec<&CompiledDetector> {
        let mut out: Vec<&CompiledDetector> = Vec::new();
        for objective in &self.objectives {
            out.extend(objective.detector());
            out.extend(objective.measure_detectors());
        }
        if let Some(CompiledPerimeter::Match { detect, .. }) = &self.perimeter {
            out.push(detect);
        }
        out
    }

    /// Whether a file that is not parsed holds the campaign (ADR 6): some objective, or what
    /// births its sectors, may find something else in it.
    pub fn reads_a_parse(&self) -> bool {
        self.births_by_a_parse() || self.objectives.iter().any(CompiledObjective::reads_a_parse)
    }

    /// Whether its sectors are born by what a file says.
    pub fn births_by_a_parse(&self) -> bool {
        match &self.perimeter {
            Some(CompiledPerimeter::Match { detect, unit, .. }) => detect.reads_a_parse(*unit),
            Some(
                CompiledPerimeter::File
                | CompiledPerimeter::Nx
                | CompiledPerimeter::Glob(_)
                | CompiledPerimeter::Marker { .. },
            )
            | None => false,
        }
    }
}

fn list(sources: &[String]) -> PatternList {
    PatternList::Many(sources.to_vec())
}

fn patterns(
    name: &str,
    field: &str,
    sources: Option<&[String]>,
) -> Result<Vec<JsRegex>, PatternInvalid> {
    compile_patterns(name, field, sources.map(list).as_ref())
}

/// A lowered pattern over paths, whose alias for the root left a `/` where it begins, and no path of
/// the repository has one there. As with the end of a pattern, the rule keeps the form that is hashed.
fn from_root(pattern: &str) -> String {
    if let Some(rest) = pattern.strip_prefix("^(/.*)?") {
        return format!("^.*{rest}");
    }
    pattern
        .strip_prefix("^/")
        .map_or_else(|| pattern.to_owned(), |rest| format!("^{rest}"))
}

/// Patterns over paths, each held to a whole path, or to a folder and what is beneath it.
///
/// The lowered rule keeps the open form: a phase's hash is of what it asks as lowered, and the
/// ledgers of 0.4.0 hold the hashes of that form.
fn path_patterns(
    name: &str,
    field: &str,
    sources: Option<&[String]>,
) -> Result<Vec<JsRegex>, PatternInvalid> {
    let ended: Option<Vec<String>> =
        sources.map(|all| all.iter().map(|one| ended(&from_root(one))).collect());
    patterns(name, field, ended.as_deref())
}

fn target_of(
    name: &str,
    field: &str,
    resolves: &ImportProbeTarget,
) -> Result<Target, PatternInvalid> {
    match resolves {
        ImportProbeTarget::Local(pattern) => {
            compile_pattern(name, field, &ended(&from_root(pattern))).map(Target::Path)
        }
        ImportProbeTarget::External { external } => Ok(Target::External(external.clone())),
        ImportProbeTarget::Builtin { builtin } => Ok(Target::Builtin(builtin.clone())),
    }
}

fn report_spec(term: &ReportTerm) -> ReportSpec {
    ReportSpec {
        command: term.command.clone(),
        file: term.file.clone(),
        format: term.format.clone(),
        pattern: term.pattern.clone(),
    }
}

fn compile_report(name: &str, term: &ReportTerm) -> Result<CompiledDetector, PatternInvalid> {
    if let Some(pattern) = &term.pattern {
        compile_pattern(name, "report.pattern", pattern)?;
    }
    Ok(CompiledDetector::Report(CompiledReport {
        spec: report_spec(term),
        codes: term.codes.as_ref().map(|one| one.iter().cloned().collect()),
        codes_listed: term.codes.as_ref().map(|one| {
            let mut unique: Vec<String> = Vec::new();
            for code in one {
                if !unique.contains(code) {
                    unique.push(code.clone());
                }
            }
            unique
        }),
        codes_not: term.codes_not.iter().flatten().cloned().collect(),
    }))
}

/// `compileDetector`.
pub fn compile_detector(
    name: &str,
    detector: &Detector,
) -> Result<CompiledDetector, PatternInvalid> {
    let all = |terms: &[Detector]| -> Result<Vec<CompiledDetector>, PatternInvalid> {
        terms
            .iter()
            .map(|one| compile_detector(name, one))
            .collect()
    };
    Ok(match detector {
        Detector::All(terms) => CompiledDetector::All(all(terms)?),
        Detector::Any(terms) => CompiledDetector::Any(all(terms)?),
        Detector::Not(term) => CompiledDetector::Not(Box::new(compile_detector(name, term)?)),
        Detector::Path {
            file,
            file_not,
            subject,
            convention,
        } => {
            let file = patterns(name, "path.file", Some(file))?;
            let file_not = patterns(name, "path.fileNot", file_not.as_deref())?;
            let convention = match convention {
                Some(source) => Some(compile_pattern(name, "path.convention", source)?),
                None => None,
            };
            CompiledDetector::Path {
                file,
                file_not,
                subject: *subject,
                convention,
            }
        }
        Detector::Imports { resolves, symbols } => CompiledDetector::Imports {
            resolves: target_of(name, "imports.resolves", resolves)?,
            symbols: symbols.clone(),
        },
        Detector::Exports {
            name: named,
            kinds,
            declares,
            reexport,
        } => CompiledDetector::Exports {
            name: patterns(name, "exports.name", named.as_deref())?,
            kinds: kinds.clone(),
            declares: declares.clone(),
            reexport: *reexport,
        },
        Detector::Members {
            subject,
            name: named,
            inside,
            declares,
        } => {
            let named = patterns(name, "members.name", named.as_deref())?;
            let inside = patterns(name, "members.in", inside.as_deref())?;
            CompiledDetector::Members {
                subject: if subject == "calls" {
                    MemberSubject::Calls
                } else {
                    MemberSubject::Members
                },
                name: named,
                inside,
                declares: declares.clone(),
            }
        }
        Detector::Requires(templates) => CompiledDetector::Requires(templates.clone()),
        Detector::Content(source) => {
            CompiledDetector::Content(JsRegex::with_flags(source, "m").map_err(|error| {
                PatternInvalid {
                    rule_name: name.to_owned(),
                    field: "content.regex".to_owned(),
                    pattern: source.clone(),
                    detail: format!("SyntaxError: {error}"),
                }
            })?)
        }
        Detector::Syntax { rule, narrowings } => {
            let mut compiled = Vec::new();
            for (capture, narrowing) in narrowings.iter().flatten() {
                let regex = match &narrowing.regex {
                    Some(source) => Some(compile_pattern(
                        name,
                        &format!("syntax.where.{capture}.regex"),
                        source,
                    )?),
                    None => None,
                };
                let binding = match &narrowing.binding {
                    Some(binding) => Some(CompiledBinding {
                        resolves: target_of(
                            name,
                            &format!("syntax.where.{capture}.binding.resolves"),
                            &binding.resolves,
                        )?,
                        member: binding.member.clone(),
                    }),
                    None => None,
                };
                compiled.push(CompiledNarrowing {
                    capture: capture.clone(),
                    regex,
                    binding,
                });
            }
            CompiledDetector::Syntax {
                rule: rule.to_serde(),
                narrowings: compiled,
            }
        }
        Detector::Report(term) => compile_report(name, term)?,
        Detector::Fn(function) => CompiledDetector::Fn(function.clone()),
    })
}

fn compile_measure_source(
    name: &str,
    source: &MeasureSource,
) -> Result<CompiledMeasureSource, PatternInvalid> {
    Ok(match source {
        MeasureSource::Lines => CompiledMeasureSource::Lines,
        MeasureSource::Files => CompiledMeasureSource::Files,
        MeasureSource::Fn(function) => {
            CompiledMeasureSource::Fn(CompiledDetector::Fn(function.clone()))
        }
        MeasureSource::Report(term) => CompiledMeasureSource::Report(compile_report(name, term)?),
    })
}

fn compile_measure(name: &str, measure: &Measure) -> Result<CompiledMeasure, PatternInvalid> {
    Ok(match measure {
        Measure::Command { command, pattern } => CompiledMeasure::Command {
            command: command.clone(),
            pattern: match pattern {
                Some(source) => Some(compile_pattern(name, "measure.pattern", source)?),
                None => None,
            },
        },
        Measure::Ratio { of, per, scale } => {
            let of = compile_measure_source(name, of)?;
            let per = compile_measure_source(name, per)?;
            CompiledMeasure::Ratio {
                of,
                per,
                scale: *scale,
            }
        }
        Measure::Sum(of) => CompiledMeasure::Sum(compile_measure_source(name, of)?),
    })
}

/// `compileObjective`.
pub fn compile_objective(rule: &ObjectiveRule) -> Result<CompiledObjective, PatternInvalid> {
    let detect = match &rule.detect {
        Some(detector) => Some(compile_detector(&rule.name, detector)?),
        None => None,
    };
    let sector = match &rule.sector {
        Some(SectorTerm::Has(detector)) => Some(CompiledSectorTerm::Has(compile_detector(
            &rule.name, detector,
        )?)),
        Some(SectorTerm::OneRoot) => Some(CompiledSectorTerm::OneRoot),
        Some(SectorTerm::OneHost(hosts)) => Some(CompiledSectorTerm::OneHost(path_patterns(
            &rule.name,
            "sector.oneHost",
            Some(hosts),
        )?)),
        None => None,
    };
    let measure = match &rule.measure {
        Some(measure) => Some(compile_measure(&rule.name, measure)?),
        None => None,
    };
    let unit = match rule.holdout.as_deref() {
        None | Some("sector") => Unit::Declaration,
        Some(holdout) => Unit::of(holdout),
    };
    Ok(CompiledObjective {
        name: rule.name.clone(),
        id: rule.id.clone(),
        campaign: rule.campaign.clone(),
        message: rule.message.clone(),
        intent: rule.intent.clone(),
        holdout: rule.holdout.clone(),
        unit,
        detect,
        sector,
        end_state: rule.end_state.clone(),
        measure,
        direction: rule.direction.clone().unwrap_or_else(|| "down".to_owned()),
        tolerance: rule.tolerance.unwrap_or(0.0),
        target: rule.target,
        until: rule.until.clone(),
        over_shared: rule.over.as_deref() == Some("shared"),
        on_ahead: rule.on_ahead.clone(),
        probes: rule.probes.clone(),
    })
}

fn compile_perimeter(
    name: &str,
    perimeter: &PerimeterRule,
) -> Result<CompiledPerimeter, PatternInvalid> {
    Ok(match perimeter {
        PerimeterRule::File => CompiledPerimeter::File,
        PerimeterRule::Nx => CompiledPerimeter::Nx,
        PerimeterRule::Glob(glob) => {
            // The text a glob matches is the name of its sector, so it stops where a name does, and
            // takes nothing beneath.
            let parted: Vec<String> = glob.iter().map(|one| parted(&from_root(one))).collect();
            CompiledPerimeter::Glob(patterns(name, "perimeter.glob", Some(&parted))?)
        }
        PerimeterRule::Marker { marker, probes } => CompiledPerimeter::Marker {
            marker: {
                let marker: Vec<String> = marker.iter().map(|one| from_root(one)).collect();
                patterns(name, "perimeter.marker", Some(&marker))?
            },
            probes: probes.clone(),
        },
        PerimeterRule::Match {
            detect,
            unit,
            probes,
        } => CompiledPerimeter::Match {
            detect: compile_detector(&format!("{name}/perimeter"), detect)?,
            unit: Unit::of(unit),
            probes: probes.clone(),
        },
    })
}

/// `compileCampaignRule`.
pub fn compile_campaign(rule: &CampaignRule) -> Result<CompiledCampaign, PatternInvalid> {
    let scope = path_patterns(&rule.name, "scope", Some(&rule.scope))?;
    let legacy = path_patterns(&rule.name, "legacy", rule.legacy.as_deref())?;
    let shared = path_patterns(&rule.name, "shared", rule.shared.as_deref())?;
    let perimeter = match &rule.perimeter {
        Some(one) => Some(compile_perimeter(&rule.name, one)?),
        None => None,
    };
    let objectives = rule
        .objectives
        .iter()
        .map(compile_objective)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CompiledCampaign {
        name: rule.name.clone(),
        id: rule.id.clone(),
        title: rule.title.clone(),
        why: rule.why.clone(),
        owner: rule.owner.clone(),
        scope,
        extensions: rule.extensions.clone(),
        legacy: rule.legacy.as_ref().map(|_| legacy),
        shared: rule.shared.as_ref().map(|_| shared),
        perimeter,
        on_touch: rule.on_touch.clone(),
        on_ahead: rule.on_ahead.clone(),
        phases: rule.phases.clone(),
        objectives,
        stale_after: rule.stale_after,
        on_complete: rule.on_complete.clone(),
    })
}

/// `compileCampaignRules`.
pub fn compile_campaigns(rules: &[CampaignRule]) -> Result<Vec<CompiledCampaign>, PatternInvalid> {
    rules.iter().map(compile_campaign).collect()
}
