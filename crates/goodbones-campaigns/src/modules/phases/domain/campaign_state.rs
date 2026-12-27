//! One campaign over the files in its scope (`core/campaign-state.ts`): its sectors discovered,
//! every objective evaluated — per file, or over a sector's files — every hit placed in its
//! sector and keyed relative to the sector's root, and each sector's phase derived from what
//! fired. The host supplies the file reading; nothing here touches one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::ports::syntax_matcher::{Range, SyntaxTree};
use goodbones_core::ports::{FileSystem, ModuleResolver};
use indexmap::IndexMap;

use crate::kernel::record::Record;
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledMeasure, CompiledObjective, CompiledPerimeter, CompiledSectorTerm,
    Unit,
};
use crate::modules::detectors::domain::evaluate::{
    CampaignInput, EvaluationError, MeasureParts, candidates_of, distance_to_target,
    evaluate_objective, measure_file, value_of_parts,
};
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::phases::domain::phases::{
    LEGACY_PHASE, RecordedPosition, Residue, SectorPosition, derive_phase, done_phase_of,
    objectives_in_window, position_of_record, shared_window,
};
use crate::modules::sectors::domain::sectors::{
    LEGACY_SECTOR, Project, SECTOR_HOLDOUT, SHARED_SECTOR, Sector, SectorDiscovery, SectorError,
    SectorIndex, discover_sectors, entry_of, entry_of_required, is_shared, root_of, sector_named,
    under,
};
use crate::ports::{CampaignFunctions, ReportSource};

/// A hit, placed: the sector it is in, and its ledger entry, relative to the sector's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectiveHit {
    pub violation: Violation,
    pub campaign: String,
    pub objective: String,
    pub range: Option<Range>,
    pub sector: String,
    pub entry: String,
    /// The file that asks, where the hit is on what a required file says.
    pub asker: Option<String>,
}

/// `SectorState`.
#[derive(Debug, Clone)]
pub struct SectorState {
    pub name: String,
    pub sector: Sector,
    /// The derived phase, as an index; the number of phases when done.
    pub phase: usize,
    pub position: SectorPosition,
    /// The objectives in window, as indices into the campaign's.
    pub in_window: Vec<usize>,
    /// Every objective's hits in the sector, in window or not; for a scalar objective, its
    /// distance to its target.
    pub counts: Residue,
    /// Every scalar objective's value in the sector, in window or not. `NaN` where a source did
    /// not answer with a number.
    pub values: Residue,
    /// One dimension per objective in window.
    pub residue: Residue,
}

/// `CampaignEvaluation`.
#[derive(Debug, Clone)]
pub struct CampaignEvaluation<'r> {
    pub rule: &'r CompiledCampaign,
    pub index: SectorIndex,
    /// Every hit, whether or not its objective is in window for its sector.
    pub hits: Vec<ObjectiveHit>,
    pub sectors: IndexMap<String, SectorState>,
    /// The files that the sectors' end states require, there or not, each with the sectors whose
    /// files ask for it. One may be outside of the sector, or be no file that a campaign sees.
    pub required: BTreeMap<String, BTreeSet<String>>,
    /// The files that hold the campaign (ADR 6): it needs what files say, and these were not all
    /// parsed. Not only their own holdouts are in doubt. An import of another file may lead elsewhere
    /// through them, a sector whose holdouts were not seen may stand at a later phase, and one that a
    /// `match` births may not be there at all.
    pub unparsed: Vec<String>,
    /// What a ledger carries of those files that are only unsure, and is not found in them: why each
    /// of those is in `unparsed`. A file that may be valid holds nothing by itself.
    pub missed: Vec<Missed>,
}

/// An entry of a ledger that is not found where a script was refused that may be the file's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missed {
    pub objective: String,
    pub sector: String,
    pub entry: String,
    pub file: String,
}

impl CampaignEvaluation<'_> {
    /// The files that hold it whatever a ledger carries: all but the unsure ones.
    pub fn refused(&self) -> Vec<&str> {
        let is_missed = |file: &&String| self.missed.iter().any(|one| one.file == **file);
        let refused = self.unparsed.iter().filter(|file| !is_missed(file));
        refused.map(String::as_str).collect()
    }
}

/// One file as the detectors read it.
pub struct FileReading {
    pub text: Rc<str>,
    /// The text as it stands, which `text` and what was read of it may be behind.
    pub as_is: Rc<str>,
    pub facts: Rc<SourceFacts>,
    pub syntax: Option<Box<dyn SyntaxTree>>,
}

/// What a detector reads beside the file.
#[derive(Clone, Copy)]
pub struct Surroundings<'s> {
    pub resolver: &'s dyn ModuleResolver,
    pub file_system: &'s dyn FileSystem,
    pub reports: &'s dyn ReportSource,
    pub functions: &'s dyn CampaignFunctions,
    pub collation: &'s Collation,
}

impl<'s> Surroundings<'s> {
    pub fn input<'i>(&'i self, file: &'i str, reading: &'i FileReading) -> CampaignInput<'i>
    where
        's: 'i,
    {
        CampaignInput {
            file,
            text: &reading.text,
            as_is: &reading.as_is,
            facts: &reading.facts,
            resolver: self.resolver,
            file_system: self.file_system,
            syntax: reading.syntax.as_deref(),
            reports: self.reports,
            functions: self.functions,
            collation: self.collation,
        }
    }
}

/// For an `endState` objective: the violations of one family against the tree lowered for this
/// sector.
pub type EndStateOfSector<'e> =
    dyn Fn(&SectorIndex, &Sector, &PhaseRule, &str) -> Result<Vec<Violation>, SectorError> + 'e;

/// `CampaignEvaluationInput`.
pub struct CampaignEvaluationInput<'e> {
    /// The files in the campaign's scope.
    pub files: &'e [String],
    pub read: &'e dyn Fn(&str) -> Rc<FileReading>,
    pub read_text: &'e dyn Fn(&str) -> Option<String>,
    pub surroundings: Surroundings<'e>,
    pub projects: &'e [Project],
    pub record_of: &'e dyn Fn(&str) -> Option<RecordedPosition>,
    pub end_state_of: &'e EndStateOfSector<'e>,
    /// For a `command` measure: the number its command prints, read once.
    pub command_value_of: &'e dyn Fn(&CompiledMeasure) -> f64,
}

impl CampaignEvaluationInput<'_> {
    fn with<T>(&self, file: &str, ask: impl FnOnce(&CampaignInput<'_>) -> T) -> T {
        let reading = (self.read)(file);
        ask(&self.surroundings.input(file, &reading))
    }
}

fn sector_hit(objective: &CompiledObjective, sector: &Sector) -> ObjectiveHit {
    ObjectiveHit {
        violation: Violation {
            kind: ViolationKind::Campaign,
            rule_name: objective.name.clone(),
            message: objective.message.clone(),
            file: sector
                .files
                .first()
                .or(sector.roots.first())
                .cloned()
                .unwrap_or_default(),
            subject: None,
        },
        campaign: objective.campaign.clone(),
        objective: objective.id.clone(),
        range: None,
        sector: sector.name.clone(),
        entry: SECTOR_HOLDOUT.to_owned(),
        asker: None,
    }
}

/// Whether a sector-level term holds over the sector's files.
fn term_holds(
    term: &CompiledSectorTerm,
    sector: &Sector,
    input: &CampaignEvaluationInput<'_>,
) -> Result<bool, EvaluationError> {
    Ok(match term {
        CompiledSectorTerm::Has(detect) => {
            for file in &sector.files {
                if !input
                    .with(file, |one| candidates_of(detect, Unit::File, one))?
                    .is_empty()
                {
                    return Ok(true);
                }
            }
            false
        }
        CompiledSectorTerm::OneRoot => sector
            .roots
            .first()
            .is_some_and(|root| sector.files.iter().all(|file| under(root, file))),
        CompiledSectorTerm::OneHost(hosts) => sector
            .files
            .iter()
            .all(|file| hosts.iter().any(|host| host.test(file))),
    })
}

/// The hits of the objectives read file by file, each placed in its sector.
fn per_file_hits(
    rule: &CompiledCampaign,
    index: &SectorIndex,
    input: &CampaignEvaluationInput<'_>,
) -> Result<Vec<ObjectiveHit>, EvaluationError> {
    let mut hits = Vec::new();
    let per_file: Vec<&CompiledObjective> = rule
        .objectives
        .iter()
        .filter(|one| one.detect.is_some())
        .collect();
    if per_file.is_empty() {
        return Ok(hits);
    }
    for file in input.files {
        if index.sector_of(file).is_none() {
            continue;
        }
        let reading = (input.read)(file);
        let read = input.surroundings.input(file, &reading);
        for objective in &per_file {
            for hit in evaluate_objective(objective, &read)? {
                let Some(sector) = index.sector_of_hit(file, hit.violation.subject.as_deref())
                else {
                    continue;
                };
                // An objective is read over the shared files or over the sectors, never both: a
                // hit on the other side is not one.
                if is_shared(rule, &sector) != objective.over_shared {
                    continue;
                }
                // The legacy and the shared files are rooted at the repository.
                let root = index
                    .sectors
                    .get(&sector)
                    .filter(|_| sector != LEGACY_SECTOR)
                    .map_or("", |own| root_of(own, file));
                hits.push(ObjectiveHit {
                    entry: entry_of(&hit.violation, root),
                    violation: hit.violation,
                    campaign: hit.campaign,
                    objective: hit.objective,
                    range: hit.range,
                    sector,
                    asker: None,
                });
            }
        }
    }
    Ok(hits)
}

/// Every scalar's parts, per sector and objective: a file counts for the sector it belongs to.
fn parts_of(
    rule: &CompiledCampaign,
    index: &SectorIndex,
    input: &CampaignEvaluationInput<'_>,
) -> Result<HashMap<(String, String), MeasureParts>, EvaluationError> {
    let measured: Vec<(&CompiledObjective, &CompiledMeasure)> = rule
        .objectives
        .iter()
        .filter_map(|one| one.measure.as_ref().map(|measure| (one, measure)))
        .filter(|(_, measure)| !matches!(measure, CompiledMeasure::Command { .. }))
        .collect();
    let mut parts: HashMap<(String, String), MeasureParts> = HashMap::new();
    if measured.is_empty() {
        return Ok(parts);
    }
    for file in input.files {
        let Some(sector) = index.sector_of(file) else {
            continue;
        };
        let reading = (input.read)(file);
        let read = input.surroundings.input(file, &reading);
        for (objective, measure) in &measured {
            let one = measure_file(measure, &read)?;
            let held = parts
                .entry((sector.clone(), objective.id.clone()))
                .or_default();
            *held = held.plus(one);
        }
    }
    Ok(parts)
}

/// What one sector counts over its own files.
struct Tally {
    counts: Residue,
    values: Residue,
}

/// What the sector-level objectives find: a `sector` term that does not hold, and what a
/// sector's `endState` reports at its phase.
fn sector_hits(
    rule: &CompiledCampaign,
    index: &SectorIndex,
    named: &[(String, Sector)],
    input: &CampaignEvaluationInput<'_>,
) -> Result<Vec<ObjectiveHit>, SectorError> {
    let mut hits = Vec::new();
    for (name, sector) in named {
        for objective in &rule.objectives {
            if is_shared(rule, name) != objective.over_shared {
                continue;
            }
            if let Some(term) = &objective.sector {
                if !term_holds(term, sector, input)? {
                    hits.push(sector_hit(objective, sector));
                }
                continue;
            }
            let Some(end_state) = &objective.end_state else {
                continue;
            };
            let [root] = sector.roots.as_slice() else {
                continue;
            };
            if name == LEGACY_SECTOR || is_shared(rule, name) {
                continue;
            }
            let Some(phase) = rule.phases.iter().find(|one| one.id == end_state.phase) else {
                continue;
            };
            for violation in (input.end_state_of)(index, sector, phase, &end_state.family)? {
                let entry = if violation.asker().is_some() {
                    entry_of_required(&violation, root)
                } else {
                    entry_of(&violation, root)
                };
                hits.push(ObjectiveHit {
                    asker: violation.asker().map(ToOwned::to_owned),
                    violation: Violation {
                        kind: ViolationKind::Campaign,
                        rule_name: objective.name.clone(),
                        ..violation
                    },
                    campaign: rule.id.clone(),
                    objective: objective.id.clone(),
                    range: None,
                    sector: name.clone(),
                    entry,
                });
            }
        }
    }
    Ok(hits)
}

/// What one sector counts: each objective's hits, and each scalar's value and its distance to
/// the target.
fn tally_of(
    rule: &CompiledCampaign,
    name: &str,
    fired: &HashMap<(&str, &str), f64>,
    parts: &HashMap<(String, String), MeasureParts>,
    input: &CampaignEvaluationInput<'_>,
) -> Tally {
    let mut counts: Residue = rule
        .objectives
        .iter()
        .map(|one| {
            let fired = fired.get(&(name, one.id.as_str())).copied();
            (one.id.clone(), fired.unwrap_or(0.0))
        })
        .collect();
    let mut values: Residue = Record::new();
    for objective in &rule.objectives {
        let Some(measure) = &objective.measure else {
            continue;
        };
        let value = if matches!(measure, CompiledMeasure::Command { .. }) {
            (input.command_value_of)(measure)
        } else {
            value_of_parts(
                measure,
                parts
                    .get(&(name.to_owned(), objective.id.clone()))
                    .copied()
                    .unwrap_or_default(),
            )
        };
        values.insert(objective.id.as_str(), value);
        counts.insert(objective.id.as_str(), distance_to_target(objective, value));
    }
    Tally { counts, values }
}

/// `evaluateCampaign`.
pub fn evaluate_campaign<'r>(
    rule: &'r CompiledCampaign,
    input: &CampaignEvaluationInput<'_>,
) -> Result<CampaignEvaluation<'r>, SectorError> {
    let matches_in = |file: &str| -> Result<Vec<String>, EvaluationError> {
        let Some(CompiledPerimeter::Match { detect, unit, .. }) = &rule.perimeter else {
            return Ok(Vec::new());
        };
        Ok(input
            .with(file, |one| candidates_of(detect, *unit, one))?
            .into_iter()
            .map(|one| one.key.split('#').next().unwrap_or(&one.key).to_owned())
            .collect())
    };
    let by_match = matches!(rule.perimeter, Some(CompiledPerimeter::Match { .. }));
    let index = discover_sectors(
        rule,
        &SectorDiscovery {
            files: input.files,
            read_text: input.read_text,
            perimeter_matches: if by_match { Some(&matches_in) } else { None },
            projects: input.projects,
        },
    )?;

    let mut hits = per_file_hits(rule, &index, input)?;
    let parts = parts_of(rule, &index, input)?;

    // The shared files are there whenever the campaign declares them, files or not: a
    // prerequisite over shared files nothing is in yet is not met.
    let mut names: Vec<String> = index.sectors.keys().cloned().collect();
    if !index.legacy.is_empty() {
        names.push(LEGACY_SECTOR.to_owned());
    }
    if rule.shared.is_some() {
        names.push(SHARED_SECTOR.to_owned());
    }
    let named: Vec<(String, Sector)> = names
        .into_iter()
        .filter_map(|name| sector_named(&index, &name).map(|sector| (name, sector)))
        .collect();

    hits.extend(sector_hits(rule, &index, &named, input)?);

    let mut fired: HashMap<(&str, &str), f64> = HashMap::new();
    for hit in &hits {
        *fired.entry((&hit.sector, &hit.objective)).or_default() += 1.0;
    }
    let tally = |name: &str| tally_of(rule, name, &fired, &parts, input);
    let residue_of = |in_window: &[usize], counts: &Residue| -> Residue {
        in_window
            .iter()
            .filter_map(|at| rule.objectives.get(*at))
            .map(|one| {
                let count = counts.get(&one.id).copied().unwrap_or(0.0);
                (one.id.clone(), count)
            })
            .collect()
    };

    let shared = rule.shared.as_ref().map(|_| tally(SHARED_SECTOR));
    let mut sectors = IndexMap::new();
    for (name, sector) in named {
        if let Some(shared) = shared.as_ref().filter(|_| is_shared(rule, &name)) {
            // On no phase: its window is what is read over it, wherever the sectors stand.
            let in_window = shared_window(rule);
            sectors.insert(
                name.clone(),
                SectorState {
                    name,
                    sector,
                    phase: done_phase_of(rule),
                    position: SectorPosition::default(),
                    residue: residue_of(&in_window, &shared.counts),
                    in_window,
                    counts: shared.counts.clone(),
                    values: shared.values.clone(),
                },
            );
            continue;
        }
        let Tally {
            mut counts,
            mut values,
        } = tally(&name);

        // A prerequisite is the shared files' to meet, and every sector's to wait on.
        if let Some(shared) = &shared {
            for objective in rule.objectives.iter().filter(|one| one.over_shared) {
                counts.insert(
                    objective.id.as_str(),
                    shared.counts.get(&objective.id).copied().unwrap_or(0.0),
                );
                if let Some(value) = shared.values.get(&objective.id) {
                    values.insert(objective.id.as_str(), *value);
                }
            }
        }

        let position = position_of_record(rule, (input.record_of)(&name).as_ref());
        let phase = if name == LEGACY_SECTOR {
            LEGACY_PHASE
        } else {
            derive_phase(rule, |id| counts.get(id).copied().unwrap_or(0.0), &position)
        };
        let in_window = objectives_in_window(rule, phase, &position);
        sectors.insert(
            name.clone(),
            SectorState {
                name,
                sector,
                phase,
                position,
                residue: residue_of(&in_window, &counts),
                in_window,
                counts,
                values,
            },
        );
    }

    Ok(CampaignEvaluation {
        rule,
        index,
        hits,
        sectors,
        required: BTreeMap::new(),
        unparsed: Vec::new(),
        missed: Vec::new(),
    })
}

impl SectorState {
    /// The residue toward the sector's next phase (`towardNextOf`): the current phase's objectives
    /// that still have holdouts — what must reach zero to leave it.
    pub fn toward_next(&self, rule: &CompiledCampaign) -> Residue {
        rule.phases
            .get(self.phase)
            .into_iter()
            .flat_map(|phase| &phase.objectives)
            .filter_map(|id| self.counts.get(id).map(|count| (id.clone(), *count)))
            .filter(|(_, count)| *count > 0.0)
            .collect()
    }

    /// Whether the objective is in window here.
    pub fn counts_for(&self, rule: &CompiledCampaign, objective: &str) -> bool {
        self.in_window
            .iter()
            .filter_map(|at| rule.objectives.get(*at))
            .any(|one| one.id == objective)
    }
}

impl CampaignEvaluation<'_> {
    /// The hits that count: those whose objective is in window for their sector.
    pub fn hits_in_window(&self) -> Vec<&ObjectiveHit> {
        self.hits
            .iter()
            .filter(|hit| {
                self.sectors
                    .get(&hit.sector)
                    .is_some_and(|state| state.counts_for(self.rule, &hit.objective))
            })
            .collect()
    }
}
