//! What the campaigns ask other programs: a `report` term's command or file, and a `command`
//! measure. A command can take as long as a type check, so none is run by an evaluation, which
//! follows every keystroke: the server runs them one at a time on a thread of their own, as the
//! table in `jobs.rs` says they are due, and an evaluation reads what each last answered.

use std::cell::RefCell;
use std::collections::HashMap;

use goodbones_campaigns::infrastructure::report_source_live::{
    self, Indexed, ReportSourceLive, report_of,
};
use goodbones_campaigns::infrastructure::shell::{Leash, printed_on};
use goodbones_campaigns::modules::detectors::domain::compile::{CompiledCampaign, CompiledMeasure};
use goodbones_campaigns::modules::detectors::domain::report::Diagnostic;
use goodbones_campaigns::modules::ledgers::domain::ports::clients::MeasureCommandsClient;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::measure_commands_live;
use goodbones_campaigns::ports::{ReportSource, ReportSpec, ReportUnavailable};
use goodbones_core::kernel::js_text::decode_text;

use crate::jobs::{Job, Jobs};

/// One command, as the campaigns name it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Program {
    Report(String),
    Measure(String),
}

/// What it printed, or why it could not be run.
pub(crate) type Printed = Result<String, String>;

impl Program {
    pub(crate) fn command(&self) -> &str {
        match self {
            Self::Report(command) | Self::Measure(command) => command,
        }
    }

    /// Runs it to its end, or until the leash is cut.
    pub(crate) fn run(&self, repo_root: &str, leash: &Leash) -> Printed {
        let limits = match self {
            Self::Report(_) => report_source_live::LIMITS,
            Self::Measure(_) => measure_commands_live::LIMITS,
        };
        printed_on(leash, repo_root, self.command(), limits)
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| error.to_string())
    }
}

/// The programs campaigns name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The commands, in the order `check` runs them: the reports first.
    commands: Vec<Program>,
    /// The report files an earlier step writes, as the manifest names them.
    files: Vec<String>,
}

fn add<T: PartialEq>(to: &mut Vec<T>, one: T) {
    if !to.contains(&one) {
        to.push(one);
    }
}

impl Asked {
    pub(crate) fn by(rules: &[CompiledCampaign]) -> Self {
        let mut out = Self::default();
        for rule in rules {
            for spec in rule
                .detectors()
                .iter()
                .flat_map(|detect| detect.report_specs())
            {
                for source in spec.sources() {
                    if spec.file.is_some() {
                        add(&mut out.files, source.clone());
                    } else {
                        add(&mut out.commands, Program::Report(source.clone()));
                    }
                }
            }
        }
        for objective in rules.iter().flat_map(|rule| &rule.objectives) {
            if let Some(CompiledMeasure::Command { command, .. }) = &objective.measure {
                add(&mut out.commands, Program::Measure(command.clone()));
            }
        }
        out
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.files.is_empty()
    }

    pub(crate) fn commands(&self) -> &[Program] {
        &self.commands
    }

    pub(crate) fn files(&self) -> &[String] {
        &self.files
    }
}

/// A report as read from its commands' answers, and which answers those were.
type Parsed = (Vec<u64>, Result<Indexed, ReportUnavailable>);

/// The table of what runs and what was answered, as the family reads it.
pub(crate) struct Programs {
    repo_root: String,
    pub jobs: RefCell<Jobs<Program, Printed>>,
    parsed: RefCell<HashMap<String, Parsed>>,
    files: RefCell<ReportSourceLive>,
}

impl Programs {
    pub(crate) fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            jobs: RefCell::new(Jobs::new()),
            parsed: RefCell::new(HashMap::new()),
            files: RefCell::new(ReportSourceLive::new(repo_root)),
        }
    }

    pub(crate) fn next(&self) -> Option<Job<Program>> {
        self.jobs.borrow_mut().next()
    }

    /// Which answer each command last gave; `None` while one has given none.
    pub(crate) fn serials(&self, asked: &Asked) -> Option<Vec<u64>> {
        let jobs = self.jobs.borrow();
        asked
            .commands
            .iter()
            .map(|one| jobs.answer(one).map(|answer| answer.serial))
            .collect()
    }

    /// The commands with no answer yet.
    pub(crate) fn awaited(&self, asked: &Asked) -> Vec<String> {
        let jobs = self.jobs.borrow();
        asked
            .commands
            .iter()
            .filter(|one| jobs.answer(one).is_none())
            .map(|one| one.command().to_owned())
            .collect()
    }

    /// Whether every answer is about the sources as they are saved now.
    pub(crate) fn read_what_is_saved(&self, asked: &Asked) -> bool {
        let jobs = self.jobs.borrow();
        asked
            .commands
            .iter()
            .all(|one| jobs.reads_what_is_saved(one))
    }

    /// Forgets what the report files said: they are read again when next asked.
    pub(crate) fn reread(&self) {
        *self.files.borrow_mut() = ReportSourceLive::new(&self.repo_root);
    }

    /// What a report's commands printed, each with its answer's number.
    fn report(&self, spec: &ReportSpec) -> Parsed {
        let jobs = self.jobs.borrow();
        let mut serials = Vec::new();
        let mut texts = Vec::new();
        for command in spec.sources() {
            let unavailable = |detail: String| ReportUnavailable::Command {
                command: command.clone(),
                detail,
            };
            // Never run from here: an evaluation would wait for it.
            let Some(answer) = jobs.answer(&Program::Report(command.clone())) else {
                let detail = "it has not been run yet".to_owned();
                return (Vec::new(), Err(unavailable(detail)));
            };
            serials.push(answer.serial);
            match &answer.said {
                Ok(text) => texts.push(text.as_str()),
                Err(detail) => return (serials, Err(unavailable(detail.clone()))),
            }
        }
        let parsed = self.parsed.borrow_mut().remove(&spec.key());
        match parsed {
            Some(held) if held.0 == serials => held,
            _ => (serials, report_of(spec, &texts, &self.repo_root)),
        }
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
        let held = self.report(spec);
        let found = held
            .1
            .as_ref()
            .map(|indexed| indexed.get(file).cloned().unwrap_or_default())
            .map_err(Clone::clone);
        self.parsed.borrow_mut().insert(spec.key(), held);
        found
    }
}

impl MeasureCommandsClient for Programs {
    fn output_of(&self, command: &str) -> Option<String> {
        self.jobs
            .borrow()
            .answer(&Program::Measure(command.to_owned()))
            .and_then(|one| one.said.clone().ok())
    }
}
