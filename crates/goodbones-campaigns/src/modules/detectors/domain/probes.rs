//! Every objective fires on each of its `fires` probes and stays silent on each of its
//! `ignores` (`campaignsFailingTheirProbe`). A probe stands in for a file: its edges answer the
//! resolver, its files the file system, its source the extractor and the matcher, its report
//! the report source.

use std::collections::HashSet;

use goodbones_core::kernel::errors::ImportUnresolved;
use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::value::{Value, js_number};
use goodbones_core::modules::policy::domain::imports::probe_target_of;
use goodbones_core::ports::syntax_matcher::{SyntaxMatcher, SyntaxTree};
use goodbones_core::ports::{FactExtractor, FileSystem, ModuleResolver, ReadError, ResolvedTarget};

use crate::kernel::value::{field, number_of, text_of};
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledDetector, CompiledPerimeter, CompiledSectorTerm, Unit,
};
use crate::modules::detectors::domain::evaluate::{
    CampaignInput, EvaluationError, candidates_of, explain_detector, measure_file, round_measure,
    value_of_parts,
};
use crate::modules::detectors::domain::report::Diagnostic;
use crate::modules::manifest::domain::lower::{parse_target_value, probe_edges};
use crate::ports::{CampaignFunctions, ReportSource, ReportSpec, ReportUnavailable};

struct ProbeResolver {
    edges: Vec<(String, Value)>,
}

impl ModuleResolver for ProbeResolver {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, ImportUnresolved> {
        match self.edges.iter().find(|(one, _)| one == specifier) {
            Some((_, target)) => Ok(probe_target_of(&parse_target_value(target))),
            None => Err(ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "not among the probe's edges".to_owned(),
            }),
        }
    }
}

struct ProbeFileSystem {
    files: HashSet<String>,
}

impl FileSystem for ProbeFileSystem {
    fn exists(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    fn is_file(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    fn read_text(&self, _path: &str) -> Result<String, ReadError> {
        Err(ReadError::NotFound)
    }

    fn list(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
}

struct ProbeReports {
    path: String,
    reported: Vec<Diagnostic>,
}

impl ReportSource for ProbeReports {
    fn diagnostics_of(
        &self,
        _spec: &ReportSpec,
        file: &str,
    ) -> Result<Vec<Diagnostic>, ReportUnavailable> {
        Ok(if file == self.path {
            self.reported.clone()
        } else {
            Vec::new()
        })
    }
}

/// What a probe stands in for, owned, so an input can borrow it.
pub struct ProbeWorld {
    pub path: String,
    pub text: String,
    pub facts: SourceFacts,
    resolver: ProbeResolver,
    file_system: ProbeFileSystem,
    reports: ProbeReports,
    /// The root's: a probe asks whether anything is found, never in what order.
    collation: Collation,
    pub syntax: Option<Box<dyn SyntaxTree>>,
}

impl ProbeWorld {
    /// `probeInputOf`.
    pub fn of(
        probe: &Value,
        extractor: &dyn FactExtractor,
        matcher: Option<&dyn SyntaxMatcher>,
    ) -> Self {
        let path = text_of(probe, "path").unwrap_or("").to_owned();
        let source = text_of(probe, "source");
        let text = source.unwrap_or("").to_owned();
        let reported = field(probe, "report")
            .and_then(Value::as_array)
            .map_or_default(|all| {
                all.iter()
                    .map(|one| Diagnostic {
                        file: path.clone(),
                        line: (number_of(one, "line").unwrap_or(f64::NAN) - 1.0).max(0.0),
                        column: (number_of(one, "column").unwrap_or(1.0) - 1.0).max(0.0),
                        code: text_of(one, "code").unwrap_or("").to_owned(),
                        message: text_of(one, "message")
                            .unwrap_or("")
                            .encode_utf16()
                            .collect(),
                    })
                    .collect()
            });
        let files = field(probe, "files")
            .and_then(Value::as_array)
            .map_or_default(|all| {
                all.iter()
                    .filter_map(|one| one.as_str().map(ToOwned::to_owned))
                    .collect()
            });
        Self {
            facts: source.map_or_else(SourceFacts::default, |source| {
                extractor.facts_of(&path, source)
            }),
            syntax: match (source, matcher) {
                (Some(_), Some(matcher)) => matcher.parse(&path, &text),
                _ => None,
            },
            resolver: ProbeResolver {
                edges: probe_edges(probe),
            },
            collation: Collation::root(),
            file_system: ProbeFileSystem { files },
            reports: ProbeReports {
                path: path.clone(),
                reported,
            },
            path,
            text,
        }
    }

    pub fn input<'i>(&'i self, functions: &'i dyn CampaignFunctions) -> CampaignInput<'i> {
        CampaignInput {
            file: &self.path,
            text: &self.text,
            as_is: &self.text,
            facts: &self.facts,
            resolver: &self.resolver,
            file_system: &self.file_system,
            syntax: self.syntax.as_deref(),
            reports: &self.reports,
            functions,
            collation: &self.collation,
        }
    }
}

/// Why a probe failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expected {
    Fires,
    Ignores,
    EndShape,
}

/// `FailedProbe`.
#[derive(Debug, Clone, PartialEq)]
pub struct FailedProbe {
    pub name: String,
    pub probe: Value,
    pub expected: Expected,
    /// For an `ignores` probe that fired: the first leaf term that held.
    pub admitted_by: Option<String>,
    pub out_of_scope: bool,
    /// For a scalar objective's probe: what the file measured.
    pub measured: Option<f64>,
}

impl FailedProbe {
    fn new(name: &str, probe: &Value, expected: Expected) -> Self {
        Self {
            name: name.to_owned(),
            probe: probe.clone(),
            expected,
            admitted_by: None,
            out_of_scope: false,
            measured: None,
        }
    }

    /// The line the loader's vacuity refusal lists for it.
    pub fn sentence(&self) -> String {
        let path = text_of(&self.probe, "path").unwrap_or("");
        let expected = match self.expected {
            Expected::Fires => "fires",
            Expected::Ignores => "ignores",
            Expected::EndShape => "end-shape",
        };
        if self.out_of_scope {
            return format!(
                "{} (its probe {path} is outside the campaign's own scope)",
                self.name
            );
        }
        if let Some(measured) = self.measured {
            let wanted = if self.expected == Expected::Ignores {
                "not 0".to_owned()
            } else {
                match number_of(&self.probe, "value") {
                    None => "not above 0".to_owned(),
                    Some(value) => format!("not {}", js_number(value)),
                }
            };
            return format!(
                "{} ({expected} probe {path} measured {}, {wanted})",
                self.name,
                js_number(measured)
            );
        }
        match self.expected {
            Expected::Fires => format!("{} (fires probe {path} did not fire)", self.name),
            Expected::EndShape => format!(
                "{} (no fires probe is a sector in its end shape — one that no objective fires on — so the perimeter would un-birth the sector the moment its first phase was met)",
                self.name
            ),
            Expected::Ignores => match &self.admitted_by {
                None => format!("{} (ignores probe {path} fired)", self.name),
                Some(term) => format!(
                    "{} (ignores probe {path} fired, admitted by `{term}`)",
                    self.name
                ),
            },
        }
    }
}

fn any_matches(patterns: &[goodbones_core::kernel::js_regex::JsRegex], value: &str) -> bool {
    patterns.iter().any(|pattern| pattern.test(value))
}

/// Whether a scalar objective's probe measures what it states: nothing where it is ignored, the
/// stated value where it fires with one, and something where it fires without.
#[expect(
    clippy::float_cmp,
    reason = "JavaScript's `===` between the measure and the value rounded as a measure is, which is exact"
)]
fn measure_holds(measured: f64, probe: &Value, expected: Expected) -> bool {
    if expected == Expected::Ignores {
        measured == 0.0
    } else {
        match number_of(probe, "value") {
            None => measured > 0.0,
            Some(value) => measured == round_measure(value),
        }
    }
}

/// Whether any objective of the campaign fires on a probe's world.
fn any_objective_fires(
    rule: &CompiledCampaign,
    world: &ProbeWorld,
    functions: &dyn CampaignFunctions,
) -> Result<bool, EvaluationError> {
    for objective in &rule.objectives {
        if let Some(own) = &objective.detect
            && !candidates_of(own, objective.unit, &world.input(functions))?.is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `campaignsFailingTheirProbe`.
pub fn campaigns_failing_their_probe<'m>(
    rules: &[CompiledCampaign],
    extractor: &dyn FactExtractor,
    matcher_for: &dyn Fn(&str) -> Option<&'m dyn SyntaxMatcher>,
    functions: &dyn CampaignFunctions,
) -> Result<Vec<FailedProbe>, EvaluationError> {
    let mut failed: Vec<FailedProbe> = Vec::new();
    for rule in rules {
        let world_of = |probe: &Value| -> ProbeWorld {
            let path = text_of(probe, "path").unwrap_or("");
            ProbeWorld::of(probe, extractor, matcher_for(path))
        };
        let in_scope =
            |probe: &Value| any_matches(&rule.scope, text_of(probe, "path").unwrap_or(""));
        let check = |failed: &mut Vec<FailedProbe>,
                     name: &str,
                     detect: &CompiledDetector,
                     unit: Unit,
                     probe: &Value,
                     expected: Expected|
         -> Result<Option<ProbeWorld>, EvaluationError> {
            if !in_scope(probe) {
                failed.push(FailedProbe {
                    out_of_scope: true,
                    ..FailedProbe::new(name, probe, expected)
                });
                return Ok(None);
            }
            let world = world_of(probe);
            let hits = candidates_of(detect, unit, &world.input(functions))?;
            if expected == Expected::Fires && hits.is_empty() {
                failed.push(FailedProbe::new(name, probe, expected));
            } else if expected == Expected::Ignores && !hits.is_empty() {
                let admitting = explain_detector(Some(detect), &world.input(functions))?
                    .into_iter()
                    .find(|line| line.answer);
                failed.push(FailedProbe {
                    admitted_by: admitting.map(|line| line.term),
                    ..FailedProbe::new(name, probe, expected)
                });
            }
            Ok(Some(world))
        };

        for objective in &rule.objectives {
            if let Some(measure) = &objective.measure {
                let mut prove = |probe: &Value,
                                 expected: Expected|
                 -> Result<(), EvaluationError> {
                    if !in_scope(probe) {
                        failed.push(FailedProbe {
                            out_of_scope: true,
                            ..FailedProbe::new(&objective.name, probe, expected)
                        });
                        return Ok(());
                    }
                    let world = world_of(probe);
                    let measured =
                        value_of_parts(measure, measure_file(measure, &world.input(functions))?);
                    if !measure_holds(measured, probe, expected) {
                        failed.push(FailedProbe {
                            measured: Some(measured),
                            ..FailedProbe::new(&objective.name, probe, expected)
                        });
                    }
                    Ok(())
                };
                let fires = objective
                    .probes
                    .fires
                    .iter()
                    .map(|one| (one, Expected::Fires));
                let ignores = objective
                    .probes
                    .ignores
                    .iter()
                    .map(|one| (one, Expected::Ignores));
                for (probe, expected) in fires.chain(ignores) {
                    prove(probe, expected)?;
                }
                continue;
            }
            let Some(detect) = objective.detector() else {
                continue;
            };
            let unit = if matches!(objective.sector, Some(CompiledSectorTerm::Has(_))) {
                Unit::File
            } else {
                objective.unit
            };
            for (probes, expected) in [
                (&objective.probes.fires, Expected::Fires),
                (&objective.probes.ignores, Expected::Ignores),
            ] {
                for probe in probes {
                    check(&mut failed, &objective.name, detect, unit, probe, expected)?;
                }
            }
        }

        if let Some(CompiledPerimeter::Match {
            detect,
            unit,
            probes,
        }) = &rule.perimeter
        {
            let name = format!("{}/perimeter", rule.name);
            let mut reaches_end_state = false;
            for probe in &probes.fires {
                let Some(world) = check(&mut failed, &name, detect, *unit, probe, Expected::Fires)?
                else {
                    continue;
                };
                if !any_objective_fires(rule, &world, functions)? {
                    reaches_end_state = true;
                }
            }
            for probe in &probes.ignores {
                check(&mut failed, &name, detect, *unit, probe, Expected::Ignores)?;
            }
            if let Some(first) = probes.fires.first()
                && !reaches_end_state
            {
                failed.push(FailedProbe::new(&name, first, Expected::EndShape));
            }
        }
    }
    Ok(failed)
}
