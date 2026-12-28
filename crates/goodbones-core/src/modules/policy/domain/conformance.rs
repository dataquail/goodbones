//! The four conformance measures (`packages/cli/src/report.ts`): what no family reaches, what no
//! file is under, what nothing imports through, and the fragment entries concentrated at fewer
//! than half the nodes granted them; each a count the policy may hold to a ceiling.

use crate::modules::manifest::domain::manifest::{ConformanceCeilings, LimitsSpec};
use crate::modules::policy::domain::bound::Bound;
use crate::modules::policy::domain::coverage::{
    CoverageInputs, residue_of, vacancy_of, vacant_entries_of, vacant_files_of,
    vacant_graph_rules_of,
};
use crate::modules::policy::domain::edges::ObservedEdge;
use crate::modules::policy::domain::report::{
    ConformanceReport, MeasureCount, Residue, SnapshotConcentration, SnapshotSlack, SnapshotVacancy,
};
use crate::modules::policy::domain::slack::{is_concentrated, slack_of};

/// The conformance measures, in the order every report lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConformanceMeasure {
    Residue,
    Vacant,
    Slack,
    Concentration,
}

pub const CONFORMANCE_MEASURES: [ConformanceMeasure; 4] = [
    ConformanceMeasure::Residue,
    ConformanceMeasure::Vacant,
    ConformanceMeasure::Slack,
    ConformanceMeasure::Concentration,
];

/// What each measure counts, named.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measures {
    pub residue: Residue,
    pub vacant: Vec<SnapshotVacancy>,
    pub slack: Vec<SnapshotSlack>,
    pub concentration: Vec<SnapshotConcentration>,
}

/// The measures over a walk. Residue counts the files the limits count (`counted`); a node is
/// live or vacant by every walked file under it, counted or not, and slack is measured over every
/// walked file and the edges observed.
pub fn measures_of(
    rules: CoverageInputs<'_>,
    edges: &[ObservedEdge],
    files: &[String],
    counted: &[String],
) -> Measures {
    let slack = slack_of(rules.imports, edges, files);
    let mut vacant = vacancy_of(rules.imports, files);
    vacant.extend(vacant_entries_of(rules.structure, files));
    vacant.extend(vacant_files_of(rules, files));
    vacant.extend(vacant_graph_rules_of(rules.graph, files));
    Measures {
        residue: residue_of(rules, counted),
        vacant,
        slack: slack.slack,
        concentration: slack.concentration,
    }
}

fn ceiling_of(ceilings: Option<&ConformanceCeilings>, measure: ConformanceMeasure) -> Option<f64> {
    let ceilings = ceilings?;
    match measure {
        ConformanceMeasure::Residue => ceilings.residue,
        ConformanceMeasure::Vacant => ceilings.vacant,
        ConformanceMeasure::Slack => ceilings.slack,
        ConformanceMeasure::Concentration => ceilings.concentration,
    }
}

/// The counts, each beside the ceiling `limits.conformance` states for it. Concentration counts
/// only the entries used at fewer than half the nodes granted them.
pub fn conformance_report_of(
    limits: Option<&LimitsSpec>,
    measures: &Measures,
) -> ConformanceReport {
    let ceilings = limits.and_then(|one| one.conformance.as_ref());
    let measure = |measure, count| MeasureCount {
        count,
        ceiling: ceiling_of(ceilings, measure),
    };
    ConformanceReport {
        residue: measure(ConformanceMeasure::Residue, measures.residue.files.len()),
        vacant: measure(ConformanceMeasure::Vacant, measures.vacant.len()),
        slack: measure(ConformanceMeasure::Slack, measures.slack.len()),
        concentration: measure(
            ConformanceMeasure::Concentration,
            measures
                .concentration
                .iter()
                .filter(|one| is_concentrated(one))
                .count(),
        ),
    }
}

/// A conformance measure over the ceiling the policy states for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Excess {
    pub measure: ConformanceMeasure,
    pub count: usize,
    pub ceiling: f64,
}

/// `excessesOf`: the measures over their ceiling.
pub fn excesses_of(conformance: &ConformanceReport) -> Vec<Excess> {
    CONFORMANCE_MEASURES
        .iter()
        .filter_map(|measure| {
            let row = conformance.row(*measure);
            let ceiling = row.ceiling?;
            let breached = Bound::ceiling(ceiling).breaches(row.count as f64);
            breached.then_some(Excess {
                measure: *measure,
                count: row.count,
                ceiling,
            })
        })
        .collect()
}

impl ConformanceReport {
    pub fn row(&self, measure: ConformanceMeasure) -> &MeasureCount {
        match measure {
            ConformanceMeasure::Residue => &self.residue,
            ConformanceMeasure::Vacant => &self.vacant,
            ConformanceMeasure::Slack => &self.slack,
            ConformanceMeasure::Concentration => &self.concentration,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::manifest::domain::rules::AllowanceKind;

    #[test]
    fn concentration_counts_only_entries_used_at_under_half_and_ceilings_hold_counts() {
        let concentrated = |used_at, of| SnapshotConcentration {
            fragment: "f".to_owned(),
            kind: AllowanceKind::External,
            entry: "e".to_owned(),
            used_at,
            of,
        };
        let measures = Measures {
            concentration: vec![concentrated(1, 3), concentrated(2, 4), concentrated(1, 4)],
            ..Measures::default()
        };
        let limits = LimitsSpec {
            conformance: Some(ConformanceCeilings {
                concentration: Some(1.0),
                residue: Some(0.0),
                ..ConformanceCeilings::default()
            }),
            ..LimitsSpec::default()
        };
        let report = conformance_report_of(Some(&limits), &measures);
        assert_eq!(report.concentration.count, 2);
        assert_eq!(report.residue.ceiling, Some(0.0));
        assert_eq!(report.slack.ceiling, None);
        let excesses = excesses_of(&report);
        assert_eq!(excesses.len(), 1);
        assert_eq!(excesses[0].measure, ConformanceMeasure::Concentration);
    }
}
