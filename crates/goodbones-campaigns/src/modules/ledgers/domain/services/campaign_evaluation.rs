//! What an evaluation of the campaigns shares (`campaign-evaluation.service.ts`): the readers it is
//! handed, the files a campaign sees, and an `endState` evaluated per sector with the core's own
//! evaluators. It reads no file of its own: the text and the facts come through the [`Readers`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::manifest::domain::lower::ProbeLanguage;
use goodbones_core::modules::manifest::domain::rules::{LoweredRules, Unshown};
use goodbones_core::modules::policy::domain::evaluate::file::{
    PerFileRules, UnresolvedPolicy, evaluate_file,
};
use goodbones_core::modules::policy::domain::evaluate::structure::Texts;
use goodbones_core::modules::policy::domain::exports::compile_export_rules;
use goodbones_core::modules::policy::domain::imports::compile_import_rules;
use goodbones_core::modules::policy::domain::members::{compile_member_rules, lists_of};
use goodbones_core::modules::policy::domain::structure::compile_structure;
use goodbones_core::modules::policy::domain::structure::{owes, required_siblings_of};
use goodbones_core::modules::policy::domain::surface::compile_surface_rules;
use goodbones_core::modules::policy::load::{
    CompiledRules, LoadedPolicy, RulesOf, kind_refusal_sentence, misnamed_targets,
};
use goodbones_core::ports::FileSystem;
use indexmap::IndexMap;

use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::manifest::domain::lower::{LowerContext, lower_end_state};
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::sectors::domain::sectors::{Project, Sector, SectorError, SectorIndex};

/// The files as the host reads them, each at most once.
pub struct Readers<'e> {
    /// The text that the facts are of.
    pub text_of: &'e dyn Fn(&str) -> Rc<str>,
    /// The text as it stands, which the facts may be behind where it does not parse: what a rule about
    /// the text alone reads.
    pub as_is_of: &'e dyn Fn(&str) -> Rc<str>,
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

/// What an end state finds in one sector.
pub(crate) struct EndState {
    pub violations: Vec<Violation>,
    /// What its files require, and what has to list their names, there or not.
    pub required: Vec<String>,
}

/// The campaign an end state is of, and what is known of its sectors.
pub(crate) struct EndStateOf<'e> {
    pub campaign: &'e str,
    /// What some sector shows, of what another could not, by the phase.
    pub shown: RefCell<HashSet<(String, String, Option<usize>)>>,
}

/// An unshown part of an entry, by a name that it has in every sector: a rule's begins with the root's.
fn part_of(one: &Unshown) -> (String, Option<usize>) {
    let place = one
        .rule
        .split_once('/')
        .map_or(&*one.rule, |(_, rest)| rest);
    (place.to_owned(), one.glob)
}

/// The first of what a sector does not show that no other does either. An entry is proved over the end
/// state as a whole, so its `except` may excuse a sector, and not every one.
fn shown_nowhere<'u>(
    of: &EndStateOf<'_>,
    phase: &str,
    unshown: &'u [Unshown],
    others: &(impl Iterator<Item = LoweredRules> + Clone),
) -> Option<&'u Unshown> {
    unshown.iter().find(|one| {
        let (place, glob) = part_of(one);
        let key = (phase.to_owned(), place, glob);
        if of.shown.borrow().contains(&key) {
            return false;
        }
        let is_shown = others.clone().any(|other| {
            let mut unshown = other.unshown.iter().map(part_of);
            !unshown.any(|(place, glob)| place == key.1 && glob == key.2)
        });
        if is_shown {
            of.shown.borrow_mut().insert(key);
        }
        !is_shown
    })
}

/// The five families of an end state against one sector: the tree lowered with the sector's root,
/// compiled, and evaluated over the sector's files the way the repository's own tree is.
pub(crate) fn end_state_violations(
    policy: &LoadedPolicy<'_>,
    readers: &Readers<'_>,
    texts: &Texts<'_>,
    index: &SectorIndex,
    of: &EndStateOf<'_>,
    sector: &Sector,
    phase: &PhaseRule,
) -> Result<EndState, SectorError> {
    let Some(tree) = &phase.end_state else {
        return Ok(EndState {
            violations: Vec::new(),
            required: Vec::new(),
        });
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
            "campaign \"{}\" phase \"{}\": its endState does not lower for the sector \"{}\": {why}",
            of.campaign, phase.id, sector.name
        ))
    };
    let lower = |root: &str| lower_end_state(tree, root, &roots, &context, aliases);
    let lowered = lower(&first_root(sector)).map_err(|cause| refused(cause.0))?;
    let mut refusals = lowered.refusals.clone();
    refusals.retain(|one| {
        lowered
            .unshown
            .iter()
            .all(|unshown| unshown.sentence != *one)
    });
    if !refusals.is_empty() {
        return Err(refused(refusals.join("\n")));
    }
    let others = index.sectors.values().filter(|one| one.name != sector.name);
    let others = others.filter_map(|one| lower(&first_root(one)).ok());
    if let Some(one) = shown_nowhere(of, &phase.id, &lowered.unshown, &others) {
        return Err(refused(format!(
            "{} It is so in every sector.",
            one.sentence
        )));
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
    // Such a rule would pass, and the campaign read as complete.
    let unsaid = policy.capabilities().refusals_of(
        &lowered,
        CompiledRules {
            exports: &exports,
            members: &members,
            surface: &surface,
        },
        &sector.files,
        RulesOf::EndState,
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
    let mut required = Vec::new();
    for file in &sector.files {
        for rule in structure.parity.iter().filter(|rule| owes(rule, file)) {
            required.extend(required_siblings_of(rule, file));
        }
        required.extend(lists_of(&members, file));
        found.extend(
            evaluate_file(
                rules,
                unresolved,
                readers.file_system,
                &policy.resolver,
                file,
                texts,
                || (readers.facts_of)(file),
            )
            .violations,
        );
    }
    Ok(EndState {
        violations: found,
        required,
    })
}

/// Each sector's violations per phase's end state, every family's together.
pub(crate) type EndStates = HashMap<(String, String), Rc<EndState>>;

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
