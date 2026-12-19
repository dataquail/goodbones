//! The campaigns family as a `PolicyExtension` (`load/extension.ts`): it claims two manifest keys,
//! decodes them with its own schema, lowers them with the core's glob primitives, compiles and
//! probes the rules, and refuses what a campaign can name that its host cannot answer — a `fn`
//! the host did not load, a `report` with no source, a `syntax` term in a scope
//! whose language has no matcher, an `endState` that lowers to nothing. The core carries the
//! result and never looks inside it; `campaigns_of` is how a host reads it back.

use std::any::Any;
use std::rc::Rc;

use goodbones_core::kernel::errors::{ConfigInvalid, LoadError};
use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::lower::ProbeLanguage;
use goodbones_core::modules::manifest::domain::manifest::{Describe, ManifestExtension};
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
    Capabilities, ExtensionContext, KindRefusal, LoadedExtension, LoadedPolicy, PolicyExtension,
};
use goodbones_core::ports::syntax_matcher::{SyntaxMatcher, SyntaxTree};
use indexmap::IndexMap;

use crate::kernel::value::text_of;
use crate::load::read_ledgers::read_ledgers;
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledDetector, CompiledPerimeter, compile_campaigns,
};
use crate::modules::detectors::domain::probes::campaigns_failing_their_probe;
use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;
use crate::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use crate::modules::ledgers::domain::services::campaign_ledgers::CampaignLedgers;
use crate::modules::ledgers::infrastructure::repositories::live::{
    LedgerStore, ObjectiveLedgersLive, PlansLive, SectorRecordsLive,
};
use crate::modules::manifest::domain::lower::{
    END_STATE_ROOT, LowerContext, lower_campaigns, lower_end_state,
};
use crate::modules::manifest::domain::rules::{CampaignRule, Probes};
use crate::modules::manifest::domain::spec::{CampaignsSpec, DEFAULT_LEDGER_DIR, decode_campaigns};
use crate::ports::{CampaignFunctions, NoFunctions, ReportSource, ReportUnavailable};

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

fn matcher_in<'m>(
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

    fn manifest_keys(&self) -> Vec<String> {
        vec!["campaigns".to_owned(), "ledger".to_owned()]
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

fn unique(names: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// What a detector names that a language may not produce: each `exports` term's kinds and
/// declaration kinds, and each `members` term's declaration kinds, at any depth.
fn kinds_named(detect: &CompiledDetector) -> Vec<(&'static str, Kind)> {
    match detect {
        CompiledDetector::All(terms) | CompiledDetector::Any(terms) => {
            terms.iter().flat_map(kinds_named).collect()
        }
        CompiledDetector::Not(term) => kinds_named(term),
        CompiledDetector::Exports {
            kinds, declares, ..
        } => kinds
            .iter()
            .flatten()
            .map(|kind| ("exports.kinds", Kind::Binding(*kind)))
            .chain(
                declares
                    .iter()
                    .flatten()
                    .map(|kind| ("exports.declares", Kind::Declaration(*kind))),
            )
            .collect(),
        CompiledDetector::Members { declares, .. } => declares
            .iter()
            .flatten()
            .map(|kind| ("members.declares", Kind::Declaration(*kind)))
            .collect(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Binding(BindingKind),
    Declaration(DeclarationKind),
}

/// Each detector of a campaign with the name a refusal gives it and the probes that prove it.
fn proven(rule: &CompiledCampaign) -> Vec<(String, &CompiledDetector, &Probes)> {
    let mut out: Vec<(String, &CompiledDetector, &Probes)> = Vec::new();
    for objective in &rule.objectives {
        if let Some(detect) = objective.detector() {
            out.push((objective.name.clone(), detect, &objective.probes));
        }
        for detect in objective.measure_detectors() {
            out.push((objective.name.clone(), detect, &objective.probes));
        }
    }
    if let Some(CompiledPerimeter::Match { detect, probes, .. }) = &rule.perimeter {
        out.push((format!("{}/perimeter", rule.name), detect, probes));
    }
    out
}

fn refusals_at(
    capabilities: &Capabilities<'_, '_>,
    name: &str,
    detect: &CompiledDetector,
    path: &str,
) -> Vec<KindRefusal> {
    kinds_named(detect)
        .into_iter()
        .filter_map(|(field, kind)| match kind {
            Kind::Binding(kind) => capabilities.refuse_binding(name, field, kind, path),
            Kind::Declaration(kind) => capabilities.refuse_declaration(name, field, kind, path),
        })
        .collect()
}

/// The kind refusals a campaign's detectors earn at its probes' paths: the first check, at load.
pub fn kind_refusals_at_probes(
    capabilities: &Capabilities<'_, '_>,
    rules: &[CompiledCampaign],
) -> Vec<KindRefusal> {
    let mut out: Vec<KindRefusal> = Vec::new();
    for rule in rules {
        for (name, detect, probes) in proven(rule) {
            for probe in probes.fires.iter().chain(&probes.ignores) {
                let path = text_of(probe, "path").unwrap_or("");
                for one in refusals_at(capabilities, &name, detect, path) {
                    if !out.contains(&one) {
                        out.push(one);
                    }
                }
            }
        }
    }
    out
}

/// The second check, once the host has walked the tree: each campaign's detectors against the
/// language of every walked file in its scope.
pub fn kind_refusals_over(
    capabilities: &Capabilities<'_, '_>,
    rules: &[CompiledCampaign],
    files: &[String],
) -> Vec<KindRefusal> {
    let mut out: Vec<KindRefusal> = Vec::new();
    for rule in rules {
        let detectors = proven(rule);
        for file in files {
            if !rule.scope.iter().any(|pattern| pattern.test(file)) {
                continue;
            }
            for (name, detect, _) in &detectors {
                for one in refusals_at(capabilities, name, detect, file) {
                    if !out.contains(&one) {
                        out.push(one);
                    }
                }
            }
        }
    }
    out
}

impl PolicyExtension for CampaignsExtension {
    #[allow(clippy::too_many_lines)]
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        let config_path = context.config_path;
        let empty = CampaignsSpec::default();
        let spec = context
            .spec
            .and_then(|one| one.downcast_ref::<CampaignsSpec>())
            .unwrap_or(&empty);
        let no_aliases = IndexMap::new();
        let scopes = context.capabilities.scopes();
        let languages: Vec<ProbeLanguage> = context
            .languages
            .iter()
            .map(|one| ProbeLanguage {
                id: one.id().to_owned(),
                extensions: one.extensions().to_vec(),
            })
            .collect();
        let lower_context = LowerContext {
            aliases: context.config.aliases.as_ref().unwrap_or(&no_aliases),
            resolve: &context.config.resolve,
            scopes: &scopes,
            languages: &languages,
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

        // A `syntax` term needs a grammar for the language of every probe it is proven on. The
        // refusal is worded for this engine: the oracle's names the npm package that carries its
        // matcher, and there is nothing to install beside this bin.
        let mut syntaxless: Vec<String> = Vec::new();
        for rule in &campaign_rules {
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

        // An `endState` is compiled and probed once, at an abstract root.
        let mut end_state_failures: Vec<String> = Vec::new();
        for rule in &campaign_rules {
            for phase in &rule.phases {
                let Some(tree) = &phase.end_state else {
                    continue;
                };
                let lowered_end = lower_end_state(
                    tree,
                    END_STATE_ROOT,
                    &[],
                    &lower_context,
                    &no_aliases,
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
                let imports = compile_import_rules(&lowered_end.imports)?;
                let exports = compile_export_rules(&lowered_end.exports)?;
                let members = compile_member_rules(&lowered_end.members)?;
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
        .map(|failed| failed.sentence())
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
