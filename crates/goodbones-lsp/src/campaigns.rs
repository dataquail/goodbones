//! The campaigns family in this host: composed with the programs and the matcher of this server's
//! life, and split by what a campaign reads.
//!
//! A campaign answered by the files alone is judged over the text as it is typed, as every other
//! family is. One that also asks another program — a `report`, a `command` — is judged over the
//! files as saved, because that is the tree the program read: a report of line 12 says nothing
//! about a line 12 typed since, and would hold a holdout to the wrong declaration.
//!
//! One that names a `fn` term is judged as it is typed too, but on its own: its function may take
//! seconds to answer, and no other campaign waits for it.

use std::rc::Rc;

use goodbones_campaigns::load::campaign_policy::CampaignPolicy;
use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_campaigns::modules::detectors::domain::compile::CompiledCampaign;
use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::campaign_failures_of;
use goodbones_campaigns::modules::ledgers::use_cases::report_campaigns::ReportedCampaigns;
use goodbones_campaigns::presentation::campaign_reports::{PresentedHit, render_campaign_reports};
use goodbones_core::kernel::value::Value;

use crate::matcher::RememberingMatcher;
use crate::programs::{Asked, Programs};
use crate::scripts::Scripts;

/// The family's manifest key.
pub(crate) const CAMPAIGNS: &str = "campaigns";

/// What this host composes the family with, for as long as the server lives.
pub(crate) struct CampaignsHost {
    pub programs: Rc<Programs>,
    pub scripts: Rc<Scripts>,
    matcher: Rc<
        RememberingMatcher<
            goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher,
        >,
    >,
    /// Whether the commands a manifest names may be run.
    pub runs_commands: bool,
}

impl CampaignsHost {
    pub(crate) fn new(repo_root: &str, runs_commands: bool, scripts: Scripts) -> Self {
        Self {
            programs: Rc::new(Programs::new(repo_root)),
            scripts: Rc::new(scripts),
            matcher: Rc::new(RememberingMatcher::typescript()),
            runs_commands,
        }
    }

    /// The family as a policy is loaded with it. Each load composes it again over the same
    /// programs, scripts and matcher, which hold what they know across loads.
    pub(crate) fn extension(&self) -> CampaignsExtension {
        CampaignsExtension::new()
            .with_reports(Rc::clone(&self.programs) as Rc<_>)
            .with_commands(Rc::clone(&self.programs) as Rc<_>)
            .with_functions(self.scripts.functions())
            .with_matcher("typescript", Rc::clone(&self.matcher) as Rc<_>)
    }
}

/// A policy's campaigns, by when they can be judged.
pub(crate) struct Split {
    /// At every evaluation, over the text as typed: the files alone answer these.
    pub typed: CampaignPolicy,
    /// Each on its own: what it asks may not have answered yet.
    pub apart: Vec<Apart>,
    /// What all of those ask.
    pub asked: Asked,
    /// Never: they name a command, and this server was told to run none.
    pub withheld: Vec<String>,
}

/// One campaign that asks other programs, or a function the repository writes.
pub(crate) struct Apart {
    pub id: String,
    /// The family, with this campaign alone.
    pub policy: CampaignPolicy,
    /// What it asks of other programs: nothing, when all it has is a `fn` term.
    pub asked: Asked,
}

impl Apart {
    /// Whether it is judged over the files as saved, which is what the programs it asks read.
    pub(crate) fn reads_what_is_saved(&self) -> bool {
        !self.asked.is_empty()
    }
}

fn part(family: &CampaignPolicy, keep: impl Fn(&CompiledCampaign) -> bool) -> CampaignPolicy {
    let campaign_rules: Vec<CompiledCampaign> = family
        .campaign_rules
        .iter()
        .filter(|rule| keep(rule))
        .cloned()
        .collect();
    CampaignPolicy {
        lowered: family
            .lowered
            .iter()
            .filter(|one| campaign_rules.iter().any(|rule| rule.id == one.id))
            .cloned()
            .collect(),
        campaign_rules,
        ledger_dir: family.ledger_dir.clone(),
        ledgers: family.ledgers.clone(),
        reports: family.reports.clone(),
        commands: family.commands.clone(),
        functions: Rc::clone(&family.functions),
        matchers: family.matchers.clone(),
    }
}

impl Split {
    pub(crate) fn of(family: &CampaignPolicy, runs_commands: bool) -> Self {
        let asked_by = |rule: &CompiledCampaign| Asked::by(std::slice::from_ref(rule));
        let is_withheld =
            |rule: &CompiledCampaign| !runs_commands && !asked_by(rule).commands().is_empty();
        let is_apart = |rule: &CompiledCampaign| {
            !asked_by(rule).is_empty()
                || rule
                    .detectors()
                    .iter()
                    .any(|detect| !detect.referenced_functions().is_empty())
        };
        let apart: Vec<CompiledCampaign> = family
            .campaign_rules
            .iter()
            .filter(|rule| is_apart(rule) && !is_withheld(rule))
            .cloned()
            .collect();
        Self {
            typed: part(family, |rule| !is_apart(rule)),
            asked: Asked::by(&apart),
            apart: apart
                .iter()
                .map(|rule| Apart {
                    id: rule.id.clone(),
                    policy: part(family, |one| one.id == rule.id),
                    asked: asked_by(rule),
                })
                .collect(),
            withheld: family
                .campaign_rules
                .iter()
                .filter(|rule| is_withheld(rule))
                .map(|rule| rule.id.clone())
                .collect(),
        }
    }

    /// The campaigns that are judged, whenever each is.
    pub(crate) fn judged(&self) -> impl Iterator<Item = &CampaignPolicy> {
        std::iter::once(&self.typed).chain(self.apart.iter().map(|one| &one.policy))
    }
}

/// Where the ledgers of a manifest's campaigns are, repo-relative, read off the manifest's value
/// so that it is known while a ledger is what keeps the policy from loading.
pub(crate) fn ledger_dir_of(manifest: &Value) -> Option<String> {
    let keys = manifest.as_object()?;
    keys.get(CAMPAIGNS)?;
    Some(
        keys.get("ledger")
            .and_then(Value::as_str)
            .unwrap_or(goodbones_campaigns::modules::manifest::domain::spec::DEFAULT_LEDGER_DIR)
            .to_owned(),
    )
}

/// What `check` prints of one campaign.
pub(crate) struct Said {
    pub campaign: String,
    /// `check` fails for it.
    pub fails: bool,
    pub message: String,
}

/// Each campaign `check` has something to say of beside its hits: a stale or unrecorded ledger
/// entry, a file in two sectors, a number past its record, a notice.
pub(crate) fn said_of(reported: &ReportedCampaigns<'_>, roots: &[String]) -> Vec<Said> {
    reported
        .reports
        .iter()
        .filter_map(|report| {
            let own = std::slice::from_ref(report);
            let hits: Vec<PresentedHit<'_>> = reported
                .hits
                .iter()
                .map(|one| one.hit)
                .filter(|hit| hit.campaign == report.id)
                .map(|hit| PresentedHit {
                    objective: &hit.objective,
                    sector: &hit.sector,
                    entry: &hit.entry,
                    file: &hit.violation.file,
                    message: &hit.violation.message,
                })
                .collect();
            let message = render_campaign_reports(own, &hits, roots).join("\n");
            (!message.is_empty()).then(|| Said {
                campaign: report.id.clone(),
                fails: !campaign_failures_of(own).is_empty(),
                message: message.trim_start_matches('\n').to_owned(),
            })
        })
        .collect()
}
