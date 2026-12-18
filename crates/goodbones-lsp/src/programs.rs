//! What the campaigns ask other programs: a `report` term's command or file, and a `command`
//! measure. A command can take as long as a type check, so none is run by an evaluation, which
//! follows every keystroke. The server runs them all together on a thread of their own — when the
//! policy first names them, when a document is saved and when a ledger moves — and an evaluation
//! reads what they last answered.

use std::cell::RefCell;
use std::collections::HashMap;

use goodbones_campaigns::infrastructure::report_source_live::ReportSourceLive;
use goodbones_campaigns::modules::detectors::domain::compile::{CompiledCampaign, CompiledMeasure};
use goodbones_campaigns::modules::detectors::domain::report::Diagnostic;
use goodbones_campaigns::modules::ledgers::domain::ports::clients::MeasureCommandsClient;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::measure_commands_live::MeasureCommandsLive;
use goodbones_campaigns::ports::{ReportSource, ReportSpec, ReportUnavailable};

/// The programs campaigns name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// Each `report` term's, a command's and a file's.
    reports: Vec<ReportSpec>,
    /// Each `command` measure's.
    measures: Vec<String>,
}

impl Asked {
    pub fn by(rules: &[CompiledCampaign]) -> Self {
        let mut out = Self::default();
        for rule in rules {
            for spec in rule
                .detectors()
                .iter()
                .flat_map(|detect| detect.report_specs())
            {
                if !out.reports.contains(spec) {
                    out.reports.push(spec.clone());
                }
            }
            for objective in &rule.objectives {
                if let Some(CompiledMeasure::Command { command, .. }) = &objective.measure
                    && !out.measures.contains(command)
                {
                    out.measures.push(command.clone());
                }
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.reports.is_empty() && self.measures.is_empty()
    }

    fn command_reports(&self) -> impl Iterator<Item = &ReportSpec> {
        self.reports.iter().filter(|one| one.file.is_none())
    }

    /// Whether any of them has to be run.
    pub fn runs(&self) -> bool {
        !self.measures.is_empty() || self.command_reports().next().is_some()
    }

    /// Every command, as it is shown.
    pub fn commands(&self) -> Vec<&str> {
        self.command_reports()
            .flat_map(|one| one.sources())
            .chain(&self.measures)
            .map(String::as_str)
            .collect()
    }

    /// The report files an earlier step writes, as the manifest names them.
    pub fn files(&self) -> impl Iterator<Item = &String> {
        self.reports
            .iter()
            .flat_map(|one| one.file.iter().flatten())
    }
}

/// One run of every command, to hand to a thread.
pub struct Run {
    pub repo_root: String,
    pub asked: Asked,
}

/// What a run answered.
pub struct Answers {
    asked: Asked,
    /// It has been asked each report once, and holds what each answered.
    reports: ReportSourceLive,
    measures: HashMap<String, Option<String>>,
}

impl Run {
    pub fn answer(self) -> Answers {
        let reports = ReportSourceLive::new(&self.repo_root);
        for spec in self.asked.command_reports() {
            // A failure is held as an answer is, and said by the evaluation that reads it.
            let _ = reports.diagnostics_of(spec, "");
        }
        let commands = MeasureCommandsLive::new(&self.repo_root);
        let measures = self
            .asked
            .measures
            .iter()
            .map(|command| (command.clone(), commands.output_of(command)))
            .collect();
        Answers {
            asked: self.asked,
            reports,
            measures,
        }
    }
}

/// The last answers, as the family reads them.
pub struct Programs {
    repo_root: String,
    answers: RefCell<Option<Answers>>,
    files: RefCell<ReportSourceLive>,
}

impl Programs {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            answers: RefCell::new(None),
            files: RefCell::new(ReportSourceLive::new(repo_root)),
        }
    }

    pub fn hold(&self, answers: Answers) {
        *self.answers.borrow_mut() = Some(answers);
    }

    /// Whether the last run answered everything asked.
    pub fn answers(&self, asked: &Asked) -> bool {
        self.answers.borrow().as_ref().map_or_else(
            || !asked.runs(),
            |held| {
                asked
                    .command_reports()
                    .all(|one| held.asked.reports.contains(one))
                    && asked
                        .measures
                        .iter()
                        .all(|one| held.measures.contains_key(one))
            },
        )
    }

    /// Forgets what the report files said: they are read again when next asked.
    pub fn reread(&self) {
        *self.files.borrow_mut() = ReportSourceLive::new(&self.repo_root);
    }
}

impl ReportSource for Programs {
    fn diagnostics_of(
        &self,
        spec: &ReportSpec,
        file: &str,
    ) -> Result<Vec<Diagnostic>, ReportUnavailable> {
        if spec.file.is_some() {
            return self.files.borrow().diagnostics_of(spec, file);
        }
        match self.answers.borrow().as_ref() {
            Some(held) if held.asked.reports.contains(spec) => {
                held.reports.diagnostics_of(spec, file)
            }
            // Never run from here: an evaluation would wait for it.
            _ => Err(ReportUnavailable::Command {
                command: spec.sources().join(" && "),
                detail: "it has not been run yet".to_owned(),
            }),
        }
    }
}

impl MeasureCommandsClient for Programs {
    fn output_of(&self, command: &str) -> Option<String> {
        self.answers
            .borrow()
            .as_ref()
            .and_then(|held| held.measures.get(command).cloned())
            .flatten()
    }
}
