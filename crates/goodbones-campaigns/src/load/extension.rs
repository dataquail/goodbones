//! The campaigns family as a `PolicyExtension` (`load/extension.ts`): it claims two manifest keys,
//! decodes them with its own schema, lowers them with the core's glob primitives, compiles and
//! probes the rules, and refuses what a campaign can name that its host cannot answer — a `fn`
//! the host did not load, a `report` with no source, a `syntax` term in a scope
//! whose language has no matcher, an `endState` that lowers to nothing. The core carries the
//! result and never looks inside it; `campaign_policy::campaigns_of` is how a host reads it back.

use std::any::Any;
use std::rc::Rc;

use goodbones_core::kernel::errors::{ConfigInvalid, LoadError};
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::lower::ProbeLanguage;
use goodbones_core::modules::manifest::domain::manifest::{Describe, ManifestExtension};
use goodbones_core::modules::manifest::domain::schema::Field;
use goodbones_core::modules::policy::domain::exports::{
    compile_export_rules, export_rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::imports::{
    compile_import_rules, rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::members::{
    compile_member_rules, member_rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::structure::{
    compile_structure, structure_rules_failing_their_probe,
};
use goodbones_core::modules::policy::domain::surface::{
    compile_surface_rules, surface_rules_failing_their_probe,
};
use goodbones_core::modules::policy::load::{
    ExtensionContext, LoadedExtension, PolicyExtension, reads_literals,
};
use goodbones_core::ports::Language;
use goodbones_core::ports::syntax_matcher::SyntaxMatcher;
use indexmap::IndexMap;

use crate::kernel::value::text_of;
use crate::load::campaign_policy::{CAMPAIGNS_EXTENSION_ID, CampaignPolicy, matcher_in, unique};
use crate::load::invented_sector::excused_everywhere;
use crate::load::kind_refusals::kind_refusals_at_probes;
use crate::load::read_ledgers::read_ledgers;
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledDetector, CompiledPerimeter, compile_campaigns,
};
use crate::modules::detectors::domain::probes::{FailedProbe, campaigns_failing_their_probe};
use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;
use crate::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use crate::modules::ledgers::infrastructure::repositories::live::{
    LedgerStore, ObjectiveLedgersLive, PlansLive, SectorRecordsLive,
};
use crate::modules::manifest::domain::lower::{
    END_STATE_ROOT, LowerContext, lower_campaigns, lower_end_state,
};
use crate::modules::manifest::domain::rules::{CampaignRule, Probes};
use crate::modules::manifest::domain::spec::{
    CampaignsSpec, DEFAULT_LEDGER_DIR, campaigns_manifest_fields, decode_campaigns,
};
use crate::ports::{CampaignFunctions, NoFunctions, ReportSource};

/// How a host composes the family: the report source the `report` terms read, and a syntax
/// matcher per language id for the `syntax` terms. A `report` term with no source, or a `syntax`
/// term over a language with no matcher, is refused rather than answering nothing.
#[derive(Default)]
pub struct CampaignsExtension {
    reports: Option<Rc<dyn ReportSource>>,
    commands: Option<Rc<dyn MeasureCommandsClient>>,
    functions: Option<Rc<dyn CampaignFunctions>>,
    matchers: Vec<(String, Rc<dyn SyntaxMatcher>)>,
}

impl CampaignsExtension {
    /// A `syntax` term needs a grammar for the language of every probe it is proven on. The
    /// refusal is worded for this engine: the oracle's names the npm package that carries its
    /// matcher, and there is nothing to install beside this bin.
    fn every_syntax_has_a_grammar(
        &self,
        config_path: &str,
        campaign_rules: &[CompiledCampaign],
        context: &ExtensionContext<'_, '_, '_>,
    ) -> Result<(), LoadError> {
        let mut syntaxless: Vec<String> = Vec::new();
        for rule in campaign_rules {
            let mut named: Vec<(String, Option<&CompiledDetector>, &Probes)> = rule
                .objectives
                .iter()
                .map(|objective| {
                    (
                        objective.name.clone(),
                        objective.detector(),
                        &objective.probes,
                    )
                })
                .collect();
            if let Some(CompiledPerimeter::Match { detect, probes, .. }) = &rule.perimeter {
                named.push((format!("{}/perimeter", rule.name), Some(detect), probes));
            }
            for (name, detect, probes) in named {
                let Some(detect) = detect else {
                    continue;
                };
                if !detect.leaf_terms().contains(&"syntax") {
                    continue;
                }
                for probe in probes.fires.iter().chain(&probes.ignores) {
                    let path = text_of(probe, "path").unwrap_or("");
                    let Some(language) = context.capabilities.language_of(path) else {
                        continue;
                    };
                    if matcher_in(&self.matchers, language.id()).is_none() {
                        syntaxless.push(format!(
                            "{name} ({path}: no {} grammar is compiled in)",
                            language.id()
                        ));
                    }
                }
            }
        }
        if !syntaxless.is_empty() {
            return Err(refused(
                config_path,
                format!(
                    "these campaigns hold a `syntax` term for a language this engine has no grammar for: {}. Write the detector without it.",
                    unique(syntaxless).join(", ")
                ),
            ));
        }
        Ok(())
    }

    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_reports(mut self, reports: Rc<dyn ReportSource>) -> Self {
        self.reports = Some(reports);
        self
    }

    /// What answers a `command` measure. Without one it measures no number, which `check`
    /// refuses.
    #[must_use]
    pub fn with_commands(mut self, commands: Rc<dyn MeasureCommandsClient>) -> Self {
        self.commands = Some(commands);
        self
    }

    /// What runs the `fn` terms: the functions the host loaded before the policy. A term naming
    /// one it did not load is refused.
    #[must_use]
    pub fn with_functions(mut self, functions: Rc<dyn CampaignFunctions>) -> Self {
        self.functions = Some(functions);
        self
    }

    #[must_use]
    pub fn with_matcher(mut self, language: &str, matcher: Rc<dyn SyntaxMatcher>) -> Self {
        self.matchers.push((language.to_owned(), matcher));
        self
    }
}

impl ManifestExtension for CampaignsExtension {
    fn id(&self) -> &str {
        CAMPAIGNS_EXTENSION_ID
    }

    fn manifest_fields(&self) -> Vec<Field> {
        campaigns_manifest_fields()
    }

    fn decode(&self, slice: &Object, describe: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>> {
        decode_campaigns(slice, describe).map(|spec| Box::new(spec) as Box<dyn Any>)
    }
}

fn refused(config_path: &str, detail: String) -> LoadError {
    LoadError::Config(ConfigInvalid {
        config_path: config_path.to_owned(),
        detail,
    })
}

/// An `endState` is compiled and probed once, at an abstract root: the rules of each that do
/// not report their own probe.
fn end_state_failures(
    config_path: &str,
    spec: &CampaignsSpec,
    campaign_rules: &[CompiledCampaign],
    lower_context: &LowerContext<'_>,
    context: &ExtensionContext<'_, '_, '_>,
) -> Result<(Vec<String>, bool), LoadError> {
    let mut end_state_failures: Vec<String> = Vec::new();
    let mut asks_for_literals = false;
    for rule in campaign_rules {
        for phase in &rule.phases {
            let Some(tree) = &phase.end_state else {
                continue;
            };
            let lowered_end = lower_end_state(
                tree,
                END_STATE_ROOT,
                &[],
                lower_context,
                &IndexMap::new(),
            )
            .map_err(|cause| {
                refused(
                    config_path,
                    format!(
                        "campaign \"{}\" phase \"{}\": its endState does not lower: Error: {}",
                        rule.id, phase.id, cause.0
                    ),
                )
            })?;
            let written = spec.campaigns.iter().find(|(id, _)| *id == rule.id);
            let excused = written
                .map_or_default(|(_, campaign)| excused_everywhere(campaign, tree, lower_context));
            if !excused.is_empty() && lowered_end.refusals.is_empty() {
                return Err(refused(
                    config_path,
                    format!(
                        "campaign \"{}\" phase \"{}\": its endState does not lower: {} It is so in every sector that the perimeter could have.",
                        rule.id,
                        phase.id,
                        excused.join("\n")
                    ),
                ));
            }
            if !lowered_end.refusals.is_empty() {
                return Err(refused(
                    config_path,
                    format!(
                        "campaign \"{}\" phase \"{}\": its endState does not lower: {}",
                        rule.id,
                        phase.id,
                        lowered_end.refusals.join("\n")
                    ),
                ));
            }
            let imports = compile_import_rules(&lowered_end.imports)?;
            let exports = compile_export_rules(&lowered_end.exports)?;
            let members = compile_member_rules(&lowered_end.members)?;
            asks_for_literals |= reads_literals(&members);
            let surface = compile_surface_rules(&lowered_end.surface)?;
            let structure = compile_structure(&lowered_end.structure)?;
            let label = |name: &str| format!("{}/{}/endState {name}", rule.name, phase.id);
            for one in rules_failing_their_probe(&imports) {
                end_state_failures.push(label(&one.name));
            }
            for one in export_rules_failing_their_probe(&exports, context.extractor) {
                end_state_failures.push(label(&one.name));
            }
            for one in member_rules_failing_their_probe(&members, context.extractor) {
                end_state_failures.push(label(&one.name));
            }
            for one in surface_rules_failing_their_probe(&surface, context.extractor) {
                end_state_failures.push(label(&one.name));
            }
            for one in structure_rules_failing_their_probe(&structure) {
                end_state_failures.push(label(&one));
            }
        }
    }
    Ok((end_state_failures, asks_for_literals))
}

/// What lowering needs of each language.
fn probe_languages(languages: &[&dyn Language]) -> Vec<ProbeLanguage> {
    languages
        .iter()
        .map(|one| ProbeLanguage {
            id: one.id().to_owned(),
            extensions: one.extensions().to_vec(),
        })
        .collect()
}

impl PolicyExtension for CampaignsExtension {
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        let config_path = context.config_path;
        let empty = CampaignsSpec::default();
        let spec = context
            .spec
            .and_then(|one| one.downcast_ref::<CampaignsSpec>())
            .unwrap_or(&empty);
        let no_aliases = IndexMap::new();
        let scopes = context.capabilities.scopes();
        let languages = probe_languages(context.languages);
        let lower_context = LowerContext {
            aliases: context.config.aliases.as_ref().unwrap_or(&no_aliases),
            filters: context.config.filters.as_ref(),
            resolve: &context.config.resolve,
            scopes: &scopes,
            languages: &languages,
            is_shown: false,
        };

        // Lowering refuses by throwing, as the core's own lowering does.
        let lowered =
            lower_campaigns(spec, &lower_context).map_err(|thrown| LoadError::Thrown(thrown.0))?;
        let campaign_rules = compile_campaigns(&lowered)?;

        // A `fn` term names a function the host was to import.
        let functions: Rc<dyn CampaignFunctions> = self
            .functions
            .clone()
            .unwrap_or_else(|| Rc::new(NoFunctions));
        let missing = unique(
            campaign_rules
                .iter()
                .flat_map(CompiledCampaign::detectors)
                .flat_map(CompiledDetector::referenced_functions)
                .filter(|name| !functions.holds(name))
                .collect(),
        );
        if !missing.is_empty() {
            return Err(refused(
                config_path,
                format!(
                    "these campaigns name a predicate function the host did not load: {}. A `fn` term is `module#export`, resolved relative to the manifest, and the export must be a function.",
                    missing.join(", ")
                ),
            ));
        }

        // A `report` term is answered by the host's source. Without one every such campaign
        // would report nothing and look complete.
        let reporting: Vec<&str> = campaign_rules
            .iter()
            .filter(|rule| {
                rule.detectors()
                    .iter()
                    .any(|detect| detect.leaf_terms().contains(&"report"))
            })
            .map(|rule| rule.name.as_str())
            .collect();
        if self.reports.is_none() && !reporting.is_empty() {
            return Err(refused(
                config_path,
                format!(
                    "these campaigns hold a `report` term and the host provided no report source: {}.",
                    reporting.join(", ")
                ),
            ));
        }

        self.every_syntax_has_a_grammar(config_path, &campaign_rules, context)?;

        let (end_state_failures, asks_for_literals) =
            end_state_failures(config_path, spec, &campaign_rules, &lower_context, context)?;

        let capabilities = context.capabilities;
        let matchers: &[(String, Rc<dyn SyntaxMatcher>)] = &self.matchers;
        let matcher_for = move |file: &str| {
            capabilities
                .language_of(file)
                .and_then(|language| matcher_in(matchers, language.id()))
        };
        let mut vacuous: Vec<String> = campaigns_failing_their_probe(
            &campaign_rules,
            context.extractor,
            &matcher_for,
            functions.as_ref(),
        )
        .map_err(|error| LoadError::Thrown(error.to_string()))?
        .iter()
        .map(FailedProbe::sentence)
        .collect();
        vacuous.extend(end_state_failures);

        let refusals = kind_refusals_at_probes(context.capabilities, &campaign_rules);

        // The family's composition point: the ledgers are read through the host's file system.
        let ledger_dir = spec
            .ledger
            .clone()
            .unwrap_or_else(|| DEFAULT_LEDGER_DIR.to_owned());
        let store = LedgerStore {
            file_system: context.file_system,
            repo_root: context.repo_root.into(),
            ledger_dir: ledger_dir.as_str().into(),
        };
        let ledgers = read_ledgers(
            LedgerRepositories {
                ledgers: &ObjectiveLedgersLive(store.clone()),
                sector_records: &SectorRecordsLive(store.clone()),
                plans: &PlansLive(store),
            },
            &ledger_dir,
            &campaign_rules,
        )
        .map_err(|detail| refused(config_path, detail))?;

        Ok(LoadedExtension {
            ids: Vec::new(),
            reads_literals: asks_for_literals,
            value: Box::new(CampaignPolicy {
                lowered,
                campaign_rules,
                ledger_dir,
                ledgers,
                reports: self.reports.clone(),
                commands: self.commands.clone(),
                functions,
                matchers: self.matchers.clone(),
            }),
            vacuous,
            refusals,
        })
    }
}

/// The value the probes of a campaign read, for a test that wants the slice back as written.
pub fn lowered_values(policy: &CampaignPolicy) -> Value {
    Value::Array(policy.lowered.iter().map(CampaignRule::to_value).collect())
}
