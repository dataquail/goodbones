//! The lowered vocabulary of the family (`domain/config.ts`): what the manifest's `campaigns`
//! map becomes once its globs are resolved, and what the evaluators compile. Each type prints as
//! the TypeScript engine's lowered rule does (`to_value`), which is what a phase's definition is
//! hashed over and what the differential corpus compares.

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::rules::ImportProbeTarget;

use crate::kernel::value::{object, string, strings};

pub fn target_value(target: &ImportProbeTarget) -> Value {
    match target {
        ImportProbeTarget::Local(path) => string(path),
        ImportProbeTarget::External { external } => {
            object(vec![("external", Some(string(external)))])
        }
        ImportProbeTarget::Builtin { builtin } => object(vec![("builtin", Some(string(builtin)))]),
    }
}

/// How a metavariable of a syntax rule is narrowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Narrowing {
    pub regex: Option<String>,
    pub binding: Option<BindingNarrowing>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingNarrowing {
    pub resolves: ImportProbeTarget,
    pub member: Option<Vec<String>>,
}

/// A `report` term, its sources as lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportTerm {
    pub command: Option<Vec<String>>,
    pub file: Option<Vec<String>>,
    pub format: String,
    pub pattern: Option<String>,
    pub codes: Option<Vec<String>>,
    pub codes_not: Option<Vec<String>>,
}

impl ReportTerm {
    pub fn to_value(&self) -> Value {
        object(vec![
            ("command", self.command.as_deref().map(strings)),
            ("file", self.file.as_deref().map(strings)),
            ("format", Some(string(&self.format))),
            ("pattern", self.pattern.as_deref().map(string)),
            ("codes", self.codes.as_deref().map(strings)),
            ("codesNot", self.codes_not.as_deref().map(strings)),
        ])
    }
}

/// The detector's algebra and leaf terms, each pattern a regular-expression source.
#[derive(Debug, Clone, PartialEq)]
pub enum Detector {
    All(Vec<Detector>),
    Any(Vec<Detector>),
    Not(Box<Detector>),
    Path {
        file: Vec<String>,
        file_not: Option<Vec<String>>,
        subject: Option<f64>,
        convention: Option<String>,
    },
    Imports {
        resolves: ImportProbeTarget,
        symbols: Option<Vec<String>>,
    },
    Exports {
        name: Option<Vec<String>>,
        kinds: Option<Vec<BindingKind>>,
        declares: Option<Vec<DeclarationKind>>,
        reexport: Option<bool>,
    },
    Members {
        subject: String,
        name: Option<Vec<String>>,
        inside: Option<Vec<String>>,
        declares: Option<Vec<DeclarationKind>>,
    },
    Requires(Vec<String>),
    Content(String),
    Syntax {
        /// The engine's rule object, carried opaquely.
        rule: Value,
        /// Each capture, in the order written.
        narrowings: Option<Vec<(String, Narrowing)>>,
    },
    Report(ReportTerm),
    Fn(String),
}

fn kinds_value<K: Copy>(kinds: &[K], name: impl Fn(K) -> &'static str) -> Value {
    Value::Array(kinds.iter().map(|one| string(name(*one))).collect())
}

impl Detector {
    pub fn to_value(&self) -> Value {
        match self {
            Detector::All(terms) => object(vec![(
                "all",
                Some(Value::Array(terms.iter().map(Detector::to_value).collect())),
            )]),
            Detector::Any(terms) => object(vec![(
                "any",
                Some(Value::Array(terms.iter().map(Detector::to_value).collect())),
            )]),
            Detector::Not(term) => object(vec![("not", Some(term.to_value()))]),
            Detector::Path {
                file,
                file_not,
                subject,
                convention,
            } => object(vec![(
                "path",
                Some(object(vec![
                    ("file", Some(strings(file))),
                    ("fileNot", file_not.as_deref().map(strings)),
                    ("subject", subject.map(Value::Number)),
                    ("convention", convention.as_deref().map(string)),
                ])),
            )]),
            Detector::Imports { resolves, symbols } => object(vec![(
                "imports",
                Some(object(vec![
                    ("resolves", Some(target_value(resolves))),
                    ("symbols", symbols.as_deref().map(strings)),
                ])),
            )]),
            Detector::Exports {
                name,
                kinds,
                declares,
                reexport,
            } => object(vec![(
                "exports",
                Some(object(vec![
                    ("name", name.as_deref().map(strings)),
                    (
                        "kinds",
                        kinds
                            .as_deref()
                            .map(|one| kinds_value(one, BindingKind::as_str)),
                    ),
                    (
                        "declares",
                        declares
                            .as_deref()
                            .map(|one| kinds_value(one, DeclarationKind::as_str)),
                    ),
                    ("reexport", reexport.map(Value::Bool)),
                ])),
            )]),
            Detector::Members {
                subject,
                name,
                inside,
                declares,
            } => object(vec![(
                "members",
                Some(object(vec![
                    ("subject", Some(string(subject))),
                    ("name", name.as_deref().map(strings)),
                    ("in", inside.as_deref().map(strings)),
                    (
                        "declares",
                        declares
                            .as_deref()
                            .map(|one| kinds_value(one, DeclarationKind::as_str)),
                    ),
                ])),
            )]),
            Detector::Requires(templates) => object(vec![("requires", Some(strings(templates)))]),
            Detector::Content(regex) => object(vec![(
                "content",
                Some(object(vec![("regex", Some(string(regex)))])),
            )]),
            Detector::Syntax { rule, narrowings } => object(vec![(
                "syntax",
                Some(object(vec![
                    ("rule", Some(rule.clone())),
                    (
                        "where",
                        narrowings.as_ref().map(|all| {
                            let mut out = Object::new();
                            for (capture, narrowing) in all {
                                out.insert(
                                    capture.clone(),
                                    object(vec![
                                        ("regex", narrowing.regex.as_deref().map(string)),
                                        (
                                            "binding",
                                            narrowing.binding.as_ref().map(|binding| {
                                                object(vec![
                                                    (
                                                        "resolves",
                                                        Some(target_value(&binding.resolves)),
                                                    ),
                                                    (
                                                        "member",
                                                        binding.member.as_deref().map(strings),
                                                    ),
                                                ])
                                            }),
                                        ),
                                    ]),
                                );
                            }
                            Value::Object(out)
                        }),
                    ),
                ])),
            )]),
            Detector::Report(term) => object(vec![("report", Some(term.to_value()))]),
            Detector::Fn(name) => object(vec![("fn", Some(string(name)))]),
        }
    }
}

/// A term quantified over a sector's files.
#[derive(Debug, Clone, PartialEq)]
pub enum SectorTerm {
    Has(Detector),
    OneRoot,
    OneHost(Vec<String>),
}

impl SectorTerm {
    pub fn to_value(&self) -> Value {
        match self {
            SectorTerm::Has(detect) => object(vec![("has", Some(detect.to_value()))]),
            SectorTerm::OneRoot => object(vec![("oneRoot", Some(Value::Bool(true)))]),
            SectorTerm::OneHost(hosts) => object(vec![("oneHost", Some(strings(hosts)))]),
        }
    }
}

/// Where a scalar objective's number comes from, per file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeasureSource {
    Lines,
    Files,
    Report(ReportTerm),
    Fn(String),
}

impl MeasureSource {
    pub fn to_value(&self) -> Value {
        match self {
            MeasureSource::Lines => object(vec![("lines", Some(Value::Bool(true)))]),
            MeasureSource::Files => object(vec![("files", Some(Value::Bool(true)))]),
            MeasureSource::Report(term) => object(vec![("report", Some(term.to_value()))]),
            MeasureSource::Fn(name) => object(vec![("fn", Some(string(name)))]),
        }
    }
}

/// A scalar objective's number.
#[derive(Debug, Clone, PartialEq)]
pub enum Measure {
    Sum(MeasureSource),
    Ratio {
        of: MeasureSource,
        per: MeasureSource,
        scale: f64,
    },
    Command {
        command: String,
        pattern: Option<String>,
    },
}

impl Measure {
    pub fn to_value(&self) -> Value {
        match self {
            Measure::Sum(source) => source.to_value(),
            Measure::Ratio { of, per, scale } => object(vec![(
                "ratio",
                Some(object(vec![
                    ("of", Some(of.to_value())),
                    ("per", Some(per.to_value())),
                    ("scale", Some(Value::Number(*scale))),
                ])),
            )]),
            Measure::Command { command, pattern } => object(vec![
                ("command", Some(string(command))),
                ("pattern", pattern.as_deref().map(string)),
            ]),
        }
    }
}

/// A probe as written: the manifest's value, kept whole (`CampaignProbe`).
pub type Probe = Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probes {
    pub fires: Vec<Probe>,
    pub ignores: Vec<Probe>,
}

impl Probes {
    pub fn to_value(&self) -> Value {
        object(vec![
            ("fires", Some(Value::Array(self.fires.clone()))),
            ("ignores", Some(Value::Array(self.ignores.clone()))),
        ])
    }
}

/// The family an end state's synthetic objective reads, and the phase that wrote the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndStateOf {
    pub phase: String,
    pub family: String,
}

/// `ObjectiveRule`.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectiveRule {
    pub name: String,
    pub id: String,
    pub campaign: String,
    pub message: String,
    pub intent: Option<String>,
    pub holdout: Option<String>,
    pub detect: Option<Detector>,
    pub sector: Option<SectorTerm>,
    pub measure: Option<Measure>,
    pub direction: Option<String>,
    pub tolerance: Option<f64>,
    pub target: Option<f64>,
    pub end_state: Option<EndStateOf>,
    pub until: Option<String>,
    pub over: Option<String>,
    pub on_ahead: Option<String>,
    pub probes: Probes,
}

impl ObjectiveRule {
    pub fn to_value(&self) -> Value {
        object(vec![
            ("name", Some(string(&self.name))),
            ("id", Some(string(&self.id))),
            ("campaign", Some(string(&self.campaign))),
            ("message", Some(string(&self.message))),
            ("intent", self.intent.as_deref().map(string)),
            ("holdout", self.holdout.as_deref().map(string)),
            ("until", self.until.as_deref().map(string)),
            ("over", self.over.as_deref().map(string)),
            ("onAhead", self.on_ahead.as_deref().map(string)),
            ("measure", self.measure.as_ref().map(Measure::to_value)),
            ("direction", self.direction.as_deref().map(string)),
            ("tolerance", self.tolerance.map(Value::Number)),
            ("target", self.target.map(Value::Number)),
            ("match", self.detect.as_ref().map(Detector::to_value)),
            ("sector", self.sector.as_ref().map(SectorTerm::to_value)),
            (
                "endState",
                self.end_state.as_ref().map(|one| {
                    object(vec![
                        ("phase", Some(string(&one.phase))),
                        ("family", Some(string(&one.family))),
                    ])
                }),
            ),
            ("probes", Some(self.probes.to_value())),
        ])
    }
}

/// How a sector is recognized.
#[derive(Debug, Clone, PartialEq)]
pub enum PerimeterRule {
    File,
    Nx,
    Glob(Vec<String>),
    Marker {
        marker: Vec<String>,
        probes: Option<(Vec<String>, Vec<String>)>,
    },
    Match {
        detect: Detector,
        unit: String,
        probes: Probes,
    },
}

impl PerimeterRule {
    pub fn to_value(&self) -> Value {
        match self {
            PerimeterRule::File => object(vec![("kind", Some(string("file")))]),
            PerimeterRule::Nx => object(vec![("kind", Some(string("nx")))]),
            PerimeterRule::Glob(glob) => object(vec![
                ("kind", Some(string("glob"))),
                ("glob", Some(strings(glob))),
            ]),
            PerimeterRule::Marker { marker, probes } => object(vec![
                ("kind", Some(string("marker"))),
                ("marker", Some(strings(marker))),
                (
                    "probes",
                    probes.as_ref().map(|(fires, ignores)| {
                        object(vec![
                            ("fires", Some(strings(fires))),
                            ("ignores", Some(strings(ignores))),
                        ])
                    }),
                ),
            ]),
            PerimeterRule::Match {
                detect,
                unit,
                probes,
            } => object(vec![
                ("kind", Some(string("match"))),
                ("match", Some(detect.to_value())),
                ("unit", Some(string(unit))),
                ("probes", Some(probes.to_value())),
            ]),
        }
    }
}

/// A dated receipt for a change to a defined phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseConcession {
    pub reason: String,
    pub at: String,
    pub by: Option<String>,
}

impl PhaseConcession {
    pub fn to_value(&self) -> Value {
        object(vec![
            ("reason", Some(string(&self.reason))),
            ("at", Some(string(&self.at))),
            ("by", self.by.as_deref().map(string)),
        ])
    }
}

/// `PhaseRule`.
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseRule {
    pub id: String,
    pub intent: Option<String>,
    pub objectives: Vec<String>,
    pub attested: bool,
    pub on_touch: Option<String>,
    pub on_ahead: Option<String>,
    pub grows: Option<Vec<String>>,
    /// The sector-relative node tree, as written.
    pub end_state: Option<Value>,
    pub concessions: Vec<PhaseConcession>,
    /// What the phase asks, which `hash` digests.
    pub definition: Value,
    pub hash: String,
}

impl PhaseRule {
    pub fn to_value(&self) -> Value {
        object(vec![
            ("id", Some(string(&self.id))),
            ("intent", self.intent.as_deref().map(string)),
            ("objectives", Some(strings(&self.objectives))),
            ("attested", Some(Value::Bool(self.attested))),
            ("onTouch", self.on_touch.as_deref().map(string)),
            ("onAhead", self.on_ahead.as_deref().map(string)),
            ("grows", self.grows.as_deref().map(strings)),
            ("endState", self.end_state.clone()),
            (
                "concessions",
                Some(Value::Array(
                    self.concessions
                        .iter()
                        .map(PhaseConcession::to_value)
                        .collect(),
                )),
            ),
            ("definition", Some(self.definition.clone())),
            ("hash", Some(string(&self.hash))),
        ])
    }

    /// A phase is defined when it names an objective or is attested; open otherwise.
    pub fn is_defined(&self) -> bool {
        !self.objectives.is_empty() || self.attested
    }
}

/// `CampaignRule`.
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignRule {
    pub name: String,
    pub id: String,
    pub title: Option<String>,
    pub why: Option<String>,
    pub owner: Option<String>,
    pub scope: Vec<String>,
    pub extensions: Vec<String>,
    pub legacy: Option<Vec<String>>,
    pub shared: Option<Vec<String>>,
    pub perimeter: Option<PerimeterRule>,
    pub on_touch: Option<String>,
    pub on_ahead: Option<String>,
    pub phases: Vec<PhaseRule>,
    pub objectives: Vec<ObjectiveRule>,
    pub stale_after: Option<f64>,
    pub on_complete: String,
}

impl CampaignRule {
    pub fn to_value(&self) -> Value {
        object(vec![
            ("name", Some(string(&self.name))),
            ("id", Some(string(&self.id))),
            ("title", self.title.as_deref().map(string)),
            ("why", self.why.as_deref().map(string)),
            ("owner", self.owner.as_deref().map(string)),
            ("scope", Some(strings(&self.scope))),
            ("extensions", Some(strings(&self.extensions))),
            ("legacy", self.legacy.as_deref().map(strings)),
            ("shared", self.shared.as_deref().map(strings)),
            (
                "perimeter",
                self.perimeter.as_ref().map(PerimeterRule::to_value),
            ),
            ("onTouch", self.on_touch.as_deref().map(string)),
            ("onAhead", self.on_ahead.as_deref().map(string)),
            (
                "phases",
                Some(Value::Array(
                    self.phases.iter().map(PhaseRule::to_value).collect(),
                )),
            ),
            (
                "objectives",
                Some(Value::Array(
                    self.objectives
                        .iter()
                        .map(ObjectiveRule::to_value)
                        .collect(),
                )),
            ),
            ("staleAfter", self.stale_after.map(Value::Number)),
            ("onComplete", Some(string(&self.on_complete))),
        ])
    }
}
