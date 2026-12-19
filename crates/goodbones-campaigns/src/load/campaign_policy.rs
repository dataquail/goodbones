//! What the family loaded, as the core carries it and every verb reads it (`load/campaign-policy.ts`):
//! apart from the extension that builds it, so a use-case names this and never the loading.

use std::any::Any;
use std::rc::Rc;

use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::syntax_matcher::{SyntaxMatcher, SyntaxTree};

use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledDetector};
use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;
use crate::modules::ledgers::domain::services::campaign_ledgers::CampaignLedgers;
use crate::modules::manifest::domain::rules::CampaignRule;
use crate::ports::{CampaignFunctions, ReportSource, ReportUnavailable};

/// The id the core keys the family's state by.
pub const CAMPAIGNS_EXTENSION_ID: &str = "campaigns";

/// What the extension loaded: the lowered and compiled campaigns, where their ledgers live, and
/// the adapters the host composed, which an evaluation reads through.
pub struct CampaignPolicy {
    pub lowered: Vec<CampaignRule>,
    pub campaign_rules: Vec<CompiledCampaign>,
    pub ledger_dir: String,
    /// What the ledgers, sector records and plans said as the policy loaded.
    pub ledgers: CampaignLedgers,
    pub reports: Option<Rc<dyn ReportSource>>,
    pub commands: Option<Rc<dyn MeasureCommandsClient>>,
    /// What runs the `fn` terms.
    pub functions: Rc<dyn CampaignFunctions>,
    pub matchers: Vec<(String, Rc<dyn SyntaxMatcher>)>,
}

impl CampaignPolicy {
    /// The extensions past the packs' own that a campaign's scope widens the walk to.
    pub fn widened_extensions(&self) -> Vec<String> {
        let all = self.campaign_rules.iter().flat_map(|rule| &rule.extensions);
        unique(all.cloned().collect())
    }

    /// Every `report` a campaign names, asked now, before any file asks. One that cannot be had is
    /// kept for the campaign to report; one that does not parse as its format says is refused.
    pub fn read_reports(&self) -> Result<(), String> {
        let Some(source) = &self.reports else {
            return Ok(());
        };
        let specs = self
            .campaign_rules
            .iter()
            .flat_map(CompiledCampaign::detectors)
            .flat_map(CompiledDetector::report_specs);
        for spec in specs {
            if let Err(ReportUnavailable::Unparsable(detail)) = source.diagnostics_of(spec, "") {
                return Err(detail);
            }
        }
        Ok(())
    }

    /// The file's syntax tree, by the matcher of the language its path routes to.
    pub fn parse(
        &self,
        policy: &LoadedPolicy<'_>,
        file: &str,
        text: &str,
    ) -> Option<Box<dyn SyntaxTree>> {
        let language = policy.capabilities().language_of(file)?;
        self.matcher_for(language.id())?.parse(file, text)
    }

    /// The matcher for a language, if the host composed one.
    pub fn matcher_for(&self, language: &str) -> Option<&dyn SyntaxMatcher> {
        matcher_in(&self.matchers, language)
    }
}

pub(super) fn matcher_in<'m>(
    matchers: &'m [(String, Rc<dyn SyntaxMatcher>)],
    language: &str,
) -> Option<&'m dyn SyntaxMatcher> {
    matchers
        .iter()
        .find(|(one, _)| one == language)
        .map(|(_, matcher)| matcher.as_ref())
}

/// `campaignsOf(policy)`: the family's state off what the core carried.
pub fn campaigns_of(value: &dyn Any) -> Option<&CampaignPolicy> {
    value.downcast_ref::<CampaignPolicy>()
}

/// The names, each kept where it was first said.
pub(super) fn unique(names: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}
