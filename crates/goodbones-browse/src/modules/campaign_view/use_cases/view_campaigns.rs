//! The Campaign Browser's model, from the campaigns as the host evaluated them
//! (`campaignViewOf`).

use goodbones_campaigns::load::campaign_policy::CampaignPolicy;
use goodbones_campaigns::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledObjective, CompiledPerimeter,
};
use goodbones_campaigns::modules::ledgers::domain::sector_record::root::{
    Attestation, SectorRecord,
};
use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::{
    CampaignReport, SectorObjectiveReport, campaign_reports_of,
};
use goodbones_campaigns::modules::ledgers::use_cases::nudge_result::Nudge;
use goodbones_campaigns::modules::ledgers::use_cases::snapshot_campaigns::snapshot_campaigns_use_case;
use goodbones_campaigns::modules::phases::domain::campaign_state::{
    CampaignEvaluation, SectorState,
};
use goodbones_campaigns::modules::sectors::domain::sectors::{LEGACY_SECTOR, is_shared};
use goodbones_core::kernel::clock::iso_instant;
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::ordering::{Collation, compare_utf16};
use goodbones_core::kernel::value::Value;
use goodbones_core::modules::policy::domain::report::{SnapshotCampaign, SnapshotObjective};

use super::campaign_view_result::{
    AttestationCard, CampaignCard, CampaignView, HitCard, NoteCard, ObjectiveCard,
    ObjectiveSectorCard, PhaseCard, RevocationCard, SectorCard,
};
use crate::kernel::position::WrittenManifest;

const DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

pub struct CampaignViewInput<'a> {
    pub family: &'a CampaignPolicy,
    pub evaluations: &'a [CampaignEvaluation<'a>],
    /// The policy's clock.
    pub now: f64,
    pub collation: &'a Collation,
    /// The repository's.
    pub name: &'a str,
    pub manifest: WrittenManifest<'a>,
    /// The manifest as read, for `how`, which lowering does not keep.
    pub written: &'a Value,
    pub nudge: Option<Nudge>,
}

/// One campaign, and all that was said of it.
struct Drawing<'d> {
    input: &'d CampaignViewInput<'d>,
    evaluation: &'d CampaignEvaluation<'d>,
    report: &'d CampaignReport,
    snapshot: &'d SnapshotCampaign,
}

fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = names.collect();
    out.sort_by(|a, b| compare_utf16(a, b));
    out
}

fn attestation_of(one: &Attestation) -> AttestationCard {
    AttestationCard {
        phase: one.phase.clone(),
        reason: one.reason.clone(),
        evidence: one.evidence.clone(),
        at: one.at.clone(),
        by: one.by.clone(),
        revoked: one.revoked.as_ref().map(|two| RevocationCard {
            at: two.at.clone(),
            by: two.by.clone(),
            reason: two.reason.clone(),
        }),
    }
}

fn notes_of(record: Option<&SectorRecord>) -> Vec<NoteCard> {
    record
        .into_iter()
        .flat_map(|one| &one.notes)
        .map(|one| NoteCard {
            at: one.at.clone(),
            by: one.by.clone(),
            phase: one.phase.clone(),
            text: one.text.clone(),
        })
        .collect()
}

/// `campaigns.<id>.how`, off the manifest as it is written.
fn how_of(written: &Value, id: &str) -> Option<String> {
    let campaign = written
        .as_object()?
        .get("campaigns")?
        .as_object()?
        .get(id)?;
    Some(campaign.as_object()?.get("how")?.as_str()?.to_owned())
}

impl<'d> Drawing<'d> {
    fn rule(&self) -> &'d CompiledCampaign {
        self.evaluation.rule
    }

    fn sector_of_objective(
        &self,
        objective: &CompiledObjective,
        one: &SectorObjectiveReport,
    ) -> ObjectiveSectorCard {
        let ledger = self.input.family.ledgers.ledger_of(self.rule(), objective);
        let held = ledger.and_then(|ledger| ledger.sectors.get(&one.sector));
        ObjectiveSectorCard {
            sector: one.sector.clone(),
            count: one.count,
            holdouts: held.map_or_default(|held| held.holdouts.clone()),
            new: one.new.clone(),
            stale: one.stale.clone(),
            drifted: one.drifted,
            unrecorded: one.unrecorded,
            initial: held.map(|held| held.initial),
            cleared: held.map(|held| held.cleared),
            closed: held.map(|held| held.closed),
            last_cleared: held.map(|held| held.last_cleared.clone()),
            measure: one.measure.clone(),
        }
    }

    /// The sectors a prerequisite holds: those standing at the phase that names it.
    fn waiting_on(&self, objective: &CompiledObjective) -> Vec<String> {
        let rule = self.rule();
        let named_at = rule
            .phases
            .iter()
            .position(|phase| phase.objectives.contains(&objective.id));
        let Some(named_at) = named_at.filter(|_| objective.over_shared) else {
            return Vec::new();
        };
        let standing = self.evaluation.sectors.values().filter(|one| {
            one.phase == named_at && one.name != LEGACY_SECTOR && !is_shared(rule, &one.name)
        });
        sorted(standing.map(|one| one.name.clone()))
    }

    fn objective(&self, index: usize, one: &CompiledObjective) -> ObjectiveCard {
        let own = self.report.objectives.get(index);
        let summary: Option<&SnapshotObjective> = self.snapshot.objectives.get(index);
        let number = |of: fn(&SnapshotObjective) -> f64| summary.map_or(0.0, of);
        ObjectiveCard {
            id: one.id.clone(),
            message: one.message.clone(),
            intent: one.intent.clone(),
            holdout: if one.measure.is_some() {
                "measure".to_owned()
            } else {
                one.holdout.clone().unwrap_or_else(|| "match".to_owned())
            },
            phase: summary.and_then(|summary| summary.phase.clone()),
            prerequisite: one.over_shared,
            waiting: self.waiting_on(one),
            position: self.input.manifest.position(&[
                "campaigns".into(),
                self.rule().id.as_str().into(),
                "objectives".into(),
                one.id.as_str().into(),
            ]),
            count: summary.map_or(0, |summary| summary.count),
            initial: number(|summary| summary.initial),
            allowed: number(|summary| summary.allowed),
            cleared: number(|summary| summary.cleared),
            closed: number(|summary| summary.closed),
            progress: summary.and_then(|summary| summary.progress),
            last_cleared: summary.and_then(|summary| summary.last_cleared.clone()),
            concessions: summary.map_or(0, |summary| summary.concessions),
            complete: summary.is_some_and(|summary| summary.complete),
            ledgered: summary.is_some_and(|summary| summary.ledgered),
            measure: own.and_then(|own| own.measure.clone()),
            sectors: own
                .into_iter()
                .flat_map(|own| &own.sectors)
                .map(|sector| self.sector_of_objective(one, sector))
                .collect(),
        }
    }

    fn phases(&self) -> Vec<PhaseCard> {
        let rule = self.rule();
        rule.phases
            .iter()
            .enumerate()
            .map(|(index, phase)| PhaseCard {
                id: phase.id.clone(),
                index,
                defined: phase.is_defined(),
                intent: phase.intent.clone(),
                attested: phase.attested,
                objectives: phase.objectives.clone(),
                on_touch: phase.on_touch.clone(),
                grows: phase.grows.clone().unwrap_or_default(),
                sectors: self.snapshot.phases.get(index).map_or(0, |one| one.sectors),
                concessions: phase.concessions.len(),
                position: self.input.manifest.position(&[
                    "campaigns".into(),
                    rule.id.as_str().into(),
                    "phases".into(),
                    index.into(),
                ]),
            })
            .collect()
    }

    fn hits_in(&self, sector: &str) -> Vec<HitCard> {
        let mut hits: Vec<HitCard> = self
            .evaluation
            .hits
            .iter()
            .filter(|hit| hit.sector == sector)
            .map(|hit| HitCard {
                objective: hit.objective.clone(),
                file: hit.violation.file.clone(),
                subject: hit.violation.subject.clone(),
                line: hit.range.map(|range| range.start.line + 1),
                entry: hit.entry.clone(),
                message: hit.violation.message.clone(),
            })
            .collect();
        let collation = self.input.collation;
        hits.sort_by(|a, b| {
            collation
                .compare(&a.file, &b.file)
                .then_with(|| collation.compare(&a.entry, &b.entry))
        });
        hits
    }

    /// Whether nothing is left for a sector to do. The shared files stand on no phase, so they
    /// are never past them.
    fn is_done(&self, state: &SectorState) -> bool {
        let rule = self.rule();
        if is_shared(rule, &state.name) {
            return false;
        }
        if !rule.phases.is_empty() {
            return state.phase >= rule.phases.len();
        }
        let scalar = |id: &str| {
            rule.objectives
                .iter()
                .any(|one| one.measure.is_some() && one.id == id)
        };
        let owed: f64 = state
            .residue
            .iter()
            .filter(|(id, _)| !scalar(id))
            .map(|(_, count)| *count)
            .sum();
        owed == 0.0
            && !state
                .counts
                .iter()
                .any(|(id, count)| scalar(id) && *count > 0.0)
    }

    fn sector(&self, state: &SectorState) -> SectorCard {
        let rule = self.rule();
        let record = self.input.family.ledgers.record_of(rule, &state.name);
        let summary = self
            .snapshot
            .sectors
            .iter()
            .find(|one| one.name == state.name);
        SectorCard {
            name: state.name.clone(),
            legacy: state.name == LEGACY_SECTOR,
            shared: is_shared(rule, &state.name),
            phase: state.phase,
            phase_id: rule.phases.get(state.phase).map(|one| one.id.clone()),
            // Of a held campaign nobody knows: what stands in the way may be what was not read.
            done: self.is_done(state) && self.report.unparsed.is_empty(),
            reached: record.and_then(|one| one.reached.clone()),
            since: record.map(|one| one.since.clone()),
            roots: state.sector.roots.clone(),
            marker: state.sector.marker.clone(),
            files: sorted(state.sector.files.iter().cloned()),
            residue: state.residue.clone(),
            counts: state.counts.clone(),
            values: state.values.clone(),
            ladder: summary.map_or(0.0, |one| one.position),
            stalled: summary.is_some_and(|one| one.stalled),
            attested: record
                .into_iter()
                .flat_map(|one| &one.attested)
                .map(attestation_of)
                .collect(),
            notes: notes_of(record),
            hits: self.hits_in(&state.name),
        }
    }

    fn card(&self) -> CampaignCard {
        let (rule, report, snapshot) = (self.rule(), self.report, self.snapshot);
        CampaignCard {
            id: rule.id.clone(),
            title: rule.title.clone(),
            why: rule.why.clone(),
            how: how_of(self.input.written, &rule.id),
            owner: rule.owner.clone(),
            scope: rule.scope.iter().map(JsRegex::literal_source).collect(),
            perimeter: rule
                .perimeter
                .as_ref()
                .map(CompiledPerimeter::kind)
                .map(ToOwned::to_owned),
            // `Math.round`.
            stale_after_days: rule.stale_after.map(|within| (within / DAY + 0.5).floor()),
            on_complete: rule.on_complete.clone(),
            position: self
                .input
                .manifest
                .position(&["campaigns".into(), rule.id.as_str().into()]),
            count: snapshot.count,
            progress: snapshot.progress,
            steps: snapshot.steps,
            stalled: report.stalled,
            complete: report.complete,
            ledgered: snapshot.ledgered,
            missing_ledger: report.missing_ledger,
            arithmetic: report.arithmetic,
            phases: self.phases(),
            objectives: rule
                .objectives
                .iter()
                .enumerate()
                .map(|(index, one)| self.objective(index, one))
                .collect(),
            sectors: self
                .evaluation
                .sectors
                .values()
                .map(|state| self.sector(state))
                .collect(),
            legacy: snapshot.legacy.clone(),
            shared: snapshot.shared.clone(),
            drift: report.drift.clone(),
            plan: report.plan.clone(),
            unparsed: report.unparsed.clone(),
        }
    }
}

pub fn view_campaigns_use_case(mut input: CampaignViewInput<'_>) -> CampaignView {
    let nudge = input.nudge.take();
    let family = input.family;
    let reports = campaign_reports_of(&family.ledgers, input.now, input.evaluations);
    let snapshots = snapshot_campaigns_use_case(family, input.now, input.evaluations);
    let campaigns = input
        .evaluations
        .iter()
        .zip(&reports)
        .zip(&snapshots)
        .map(|((evaluation, report), snapshot)| {
            Drawing {
                input: &input,
                evaluation,
                report,
                snapshot,
            }
            .card()
        })
        .collect();
    CampaignView {
        version: 1,
        name: input.name.to_owned(),
        generated_at: iso_instant(input.now),
        installed: true,
        ledger_dir: family.ledger_dir.clone(),
        campaigns,
        nudge,
    }
}
