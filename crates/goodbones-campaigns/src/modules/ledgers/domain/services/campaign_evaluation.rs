//! What an evaluation of the campaigns shares (`campaign-evaluation.service.ts`): the readers it is
//! handed, the files a campaign sees, and an `endState` evaluated per sector with the core's own
//! evaluators. It reads no file of its own: the text and the facts come through the [`Readers`].

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::manifest::domain::lower::ProbeLanguage;
use goodbones_core::modules::manifest::domain::rules::{MemberRule, SurfaceRule};
use goodbones_core::modules::policy::domain::evaluate::file::{
    PerFileRules, UnresolvedPolicy, evaluate_file,
};
use goodbones_core::modules::policy::domain::exports::compile_export_rules;
use goodbones_core::modules::policy::domain::imports::compile_import_rules;
use goodbones_core::modules::policy::domain::members::{CompiledMemberRule, compile_member_rules};
use goodbones_core::modules::policy::domain::patterns::first_from_match;
use goodbones_core::modules::policy::domain::structure::compile_structure;
use goodbones_core::modules::policy::domain::surface::{
    CompiledSurfaceRule, compile_surface_rules,
};
use goodbones_core::modules::policy::domain::vocabulary::{
    KindRefusal, kind_refusal_sentence, member_words_refused, surface_words_refused,
};
use goodbones_core::modules::policy::load::{LoadedPolicy, misnamed_targets};
use goodbones_core::ports::FileSystem;
use indexmap::IndexMap;

use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::manifest::domain::lower::{LowerContext, lower_end_state};
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::sectors::domain::sectors::{Project, Sector, SectorError, SectorIndex};

/// The files as the host reads them, each at most once.
pub struct Readers<'e> {
    pub text_of: &'e dyn Fn(&str) -> Rc<str>,
    pub facts_of: &'e dyn Fn(&str) -> Rc<SourceFacts>,
    /// Whether those facts lack what the file says, its pack having failed to parse it.
    pub is_unparsed: &'e dyn Fn(&str) -> bool,
    /// Whether they may lack it: a part of the file that may be source was refused.
    pub is_unsure: &'e dyn Fn(&str) -> bool,
    pub file_system: &'e dyn FileSystem,
    /// The order `localeCompare` sorts by in this process's locale.
    pub collation: &'e Collation,
}

/// The workspace's projects, asked only when a perimeter is `nx`.
pub type AskProjects<'e> = dyn Fn() -> Result<Vec<Project>, String> + 'e;

/// The files the campaigns may see, sorted: the policy's own walk, and that walk widened by every
/// campaign's extensions, which holds it.
#[derive(Clone, Copy)]
pub struct SeenFiles<'e> {
    pub walked: &'e [String],
    pub widened: &'e [String],
}

/// The files a campaign sees: those in its scope that the policy walks for a pack, and those of an
/// extension its own scope widens the walk to. What another campaign widened it to is that one's.
pub(crate) fn files_for(
    policy: &LoadedPolicy<'_>,
    rule: &CompiledCampaign,
    files: SeenFiles<'_>,
) -> Vec<String> {
    let walked: HashSet<&String> = files.walked.iter().collect();
    files
        .widened
        .iter()
        .filter(|file| {
            let extension = paths::extname(file);
            rule.scope.iter().any(|pattern| pattern.test(file))
                && ((walked.contains(file)
                    && policy
                        .languages
                        .iter()
                        .any(|one| one.extensions().contains(&extension)))
                    || rule.extensions.contains(&extension))
        })
        .cloned()
        .collect()
}

/// The five families of an end state against one sector: the tree lowered with the sector's root,
/// compiled, and evaluated over the sector's files the way the repository's own tree is.
pub(crate) fn end_state_violations(
    policy: &LoadedPolicy<'_>,
    readers: &Readers<'_>,
    index: &SectorIndex,
    campaign: &str,
    sector: &Sector,
    phase: &PhaseRule,
) -> Result<Vec<Violation>, SectorError> {
    let Some(tree) = &phase.end_state else {
        return Ok(Vec::new());
    };
    let first_root = |one: &Sector| one.roots.first().cloned().unwrap_or_default();
    let roots: Vec<(String, String)> = index
        .sectors
        .values()
        .map(|one| (one.name.clone(), first_root(one)))
        .collect();
    let no_aliases = IndexMap::new();
    let aliases = policy.config.aliases.as_ref().unwrap_or(&no_aliases);
    let scopes = policy.capabilities().scopes();
    let languages: Vec<ProbeLanguage> = policy
        .languages
        .iter()
        .map(|one| ProbeLanguage {
            id: one.id().to_owned(),
            extensions: one.extensions().to_vec(),
        })
        .collect();
    let context = LowerContext {
        aliases,
        filters: policy.config.filters.as_ref(),
        resolve: &policy.config.resolve,
        scopes: &scopes,
        languages: &languages,
    };
    let refused = |why: String| {
        SectorError::Thrown(format!(
            "campaign \"{campaign}\" phase \"{}\": its endState does not lower for the sector \"{}\": {why}",
            phase.id, sector.name
        ))
    };
    let lowered = lower_end_state(tree, &first_root(sector), &roots, &context, aliases)
        .map_err(|cause| refused(cause.0))?;
    if !lowered.refusals.is_empty() {
        return Err(refused(lowered.refusals.join("\n")));
    }
    let misnamed = misnamed_targets(&lowered.imports, &policy.resolver);
    if !misnamed.is_empty() {
        return Err(refused(misnamed.join("\n")));
    }
    let imports =
        compile_import_rules(&lowered.imports).map_err(|error| refused(error.to_string()))?;
    let exports =
        compile_export_rules(&lowered.exports).map_err(|error| refused(error.to_string()))?;
    let members =
        compile_member_rules(&lowered.members).map_err(|error| refused(error.to_string()))?;
    let surface =
        compile_surface_rules(&lowered.surface).map_err(|error| refused(error.to_string()))?;
    let structure =
        compile_structure(&lowered.structure).map_err(|error| refused(error.to_string()))?;
    let unsaid = words_refused(
        policy,
        (&lowered.members, &members),
        (&lowered.surface, &surface),
        &sector.files,
    );
    if !unsaid.is_empty() {
        return Err(refused(kind_refusal_sentence(&unsaid)));
    }
    let rules = PerFileRules {
        imports: &imports,
        structure: &structure,
        exports: &exports,
        members: &members,
        surface: &surface,
    };
    let unresolved = UnresolvedPolicy {
        off: true,
        ignore: &[],
    };
    let mut found = Vec::new();
    for file in &sector.files {
        found.extend(
            evaluate_file(
                rules,
                unresolved,
                readers.file_system,
                &policy.resolver,
                file,
                || (readers.facts_of)(file),
            )
            .violations,
        );
    }
    Ok(found)
}

/// What the rules of an end state name that the language of a file they select cannot say. Such a rule
/// would pass, and the campaign read as complete.
fn words_refused(
    policy: &LoadedPolicy<'_>,
    members: (&[MemberRule], &[CompiledMemberRule]),
    surface: (&[SurfaceRule], &[CompiledSurfaceRule]),
    files: &[String],
) -> Vec<KindRefusal> {
    let capabilities = policy.capabilities();
    let mut out: Vec<KindRefusal> = Vec::new();
    for file in files {
        let Some(language) = capabilities.language_of(file) else {
            continue;
        };
        let mut take = |found: Vec<KindRefusal>| {
            for one in found {
                if !out.contains(&one) {
                    out.push(one);
                }
            }
        };
        for (rule, compiled) in members.0.iter().zip(members.1) {
            if rule.kinds.is_some()
                && first_from_match(&compiled.from, &compiled.from_not, file).is_some()
            {
                take(member_words_refused(language, rule));
            }
        }
        for (rule, compiled) in surface.0.iter().zip(surface.1) {
            let is_of_items =
                rule.items.is_some() || rule.items_not.is_some() || rule.visibility.is_some();
            if is_of_items && first_from_match(&compiled.from, &compiled.from_not, file).is_some() {
                take(surface_words_refused(language, rule));
            }
        }
    }
    out
}

/// Each sector's violations per phase's end state, every family's together.
pub(crate) type EndStates = HashMap<(String, String), Rc<Vec<Violation>>>;

/// Which family a violation came from, as an `endState` objective names it.
pub(crate) fn family_of(kind: ViolationKind) -> &'static str {
    match kind {
        ViolationKind::Import => "imports",
        ViolationKind::Export => "exports",
        ViolationKind::Member => "members",
        ViolationKind::Surface => "surface",
        ViolationKind::Structure => "structure",
        ViolationKind::Graph | ViolationKind::Campaign | ViolationKind::Cargo => "",
    }
}
