//! A manifest, read by a host, turned into the policy the hosts evaluate: `loadPolicy`
//! (`packages/core/src/load/policy.ts`). Decoding, lowering, compiling and probing happen here,
//! once, with whatever languages the host hands in; this module never names one.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};

use crate::kernel::errors::{ConfigInvalid, ImportUnresolved, LoadError};
use crate::kernel::facts::{BindingKind, DeclarationKind, MemberSubject};
use crate::kernel::js_regex::JsRegex;
use crate::kernel::manifest_path::ManifestLocator;
use crate::kernel::paths::extname;
use crate::kernel::value::{Value, js_number, json_quote};
use crate::kernel::violation::Violation;
use crate::modules::manifest::domain::expand::Substitution;
use crate::modules::manifest::domain::lower::{
    PlacedNode, ProbeLanguage, captures_at_probe, lower_manifest, nodes_as_written,
    place_claimed_nodes,
};
use crate::modules::manifest::domain::manifest::{
    ClaimedNode, DecodeOptions, Describe, Manifest, ManifestExtension, ResolveScopeSpec,
    UninstalledExtension, decode_manifest, describe_issue,
};
use crate::modules::manifest::domain::rules::{
    Adoption, ImportRule, LoweredRules, PatternList, StatedId,
};
use crate::modules::manifest::domain::symbols::is_about_paths;
use crate::modules::policy::domain::check::ReportPolicy;
use crate::modules::policy::domain::coverage::CoverageInputs;
use crate::modules::policy::domain::evaluate::file::PerFileRules;
use crate::modules::policy::domain::exports::{
    CompiledExportRule, compile_export_rules, export_rules_failing_their_probe,
};
use crate::modules::policy::domain::graph::{
    CompiledGraph, TargetScope, compile_graph_rules, graph_rules_failing_their_probe,
};
use crate::modules::policy::domain::ids::{IdentifiedRules, id_refusals};
use crate::modules::policy::domain::imports::{
    CompiledImportRule, compile_import_rule, compile_import_rules, rules_failing_their_probe,
};
use crate::modules::policy::domain::members::{
    CompiledMemberRule, compile_member_rules, member_rules_failing_their_probe,
};
use crate::modules::policy::domain::patterns::{Pattern, compile_patterns, first_from_match};
use crate::modules::policy::domain::structure::{
    CompiledStructure, compile_structure, structure_rules_failing_their_probe,
};
use crate::modules::policy::domain::surface::{
    CompiledSurfaceRule, compile_surface_rules, surface_rules_failing_their_probe,
};
use crate::modules::policy::domain::unread::{
    StatingNode, UnreadFolder, settle, states_a_rule, unread_folders_of, why_unread,
};
pub use crate::modules::policy::domain::vocabulary::{KindRefusal, kind_refusal_sentence};
use crate::modules::policy::domain::vocabulary::{
    calls_refused, member_words_refused, names_of_export, names_of_member, names_refused,
    surface_words_refused, words_refused,
};
use crate::ports::{
    Extraction, FactExtractor, FileSystem, Language, ModuleReader, ModuleResolver, ResolveScope,
    ResolvedTarget, StatedTarget,
};

/// A scope, paired with the language it names.
pub struct Route<'a> {
    pub scope: ResolveScope,
    pub language: &'a dyn Language,
}

/// Which scope, and so which language, covers a file.
pub fn route_for<'r, 'a>(routes: &'r [Route<'a>], file: &str) -> Option<&'r Route<'a>> {
    routes.iter().find(|route| route.scope.files.test(file))
}

/// Each scope, paired with the language it names: refused when no pack answers to the name,
/// and its `files` compiled only then, as `routesOf` does, so a bad pattern is thrown after the
/// language check, scope by scope.
fn routes_of<'a>(
    config_path: &str,
    scopes: &[ResolveScopeSpec],
    languages: &'a [&'a dyn Language],
) -> Result<Vec<Route<'a>>, LoadError> {
    let mut routes = Vec::new();
    for scope in scopes {
        let Some(language) = languages.iter().find(|one| one.id() == scope.language) else {
            return Err(LoadError::Config(ConfigInvalid {
                config_path: config_path.to_owned(),
                detail: format!(
                    "resolve scope {} names the language \"{}\", and no language pack by that name is loaded (loaded: {}).",
                    json_quote(&scope.files),
                    scope.language,
                    if languages.is_empty() {
                        "none".to_owned()
                    } else {
                        languages
                            .iter()
                            .map(|one| one.id())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ),
            }));
        };
        let files =
            JsRegex::new(&scope.files).map_err(|error| LoadError::Thrown(error.to_string()))?;
        routes.push(Route {
            scope: ResolveScope {
                files,
                language: scope.language.clone(),
                options: scope.options.clone(),
            },
            language: *language,
        });
    }
    Ok(routes)
}

/// The loaded packs a manifest can reach: those its scopes name, in the host's order. A manifest
/// with no scope reaches the host's first pack, its default. These alone decide what the walk
/// visits and which folders are packages, so a pack a host also carries changes nothing for a
/// manifest that never names it.
pub fn reached_languages<'a>(
    scopes: &[ResolveScopeSpec],
    languages: &[&'a dyn Language],
) -> Vec<&'a dyn Language> {
    if scopes.is_empty() {
        return languages.first().copied().into_iter().collect();
    }
    languages
        .iter()
        .copied()
        .filter(|language| scopes.iter().any(|scope| scope.language == language.id()))
        .collect()
}

/// The loaded packs that are not among those a manifest reaches.
fn others_than<'a>(
    reached: &[&'a dyn Language],
    languages: &[&'a dyn Language],
) -> Vec<&'a dyn Language> {
    let is_other = |one: &&dyn Language| reached.iter().all(|known| known.id() != one.id());
    languages.iter().copied().filter(is_other).collect()
}

/// Each node by the name its rules go by, less a name that two of them have.
fn stating_nodes_of(config: &Manifest) -> BTreeMap<String, StatingNode> {
    let placed = nodes_as_written(config).unwrap_or_default();
    let mut nodes = BTreeMap::new();
    let mut shared = BTreeSet::new();
    for (name, written, folder) in placed {
        if nodes
            .insert(name.clone(), StatingNode { written, folder })
            .is_some()
        {
            shared.insert(name);
        }
    }
    nodes.retain(|name, _| !shared.contains(name));
    nodes
}

/// Who reads a file.
pub enum Reading<'a> {
    By(&'a dyn Language),
    /// No scope covers it.
    Uncovered,
    /// The scope that covers it names a pack that reads no file of its ending.
    HandedTo(&'a dyn Language),
}

/// A file is parsed by the language whose scope covers it; a file no scope covers reads as
/// nothing. What its pack says of it stands, also for a file of an ending the pack does not name,
/// which a campaign's scope brought in: its facts are used where it parses.
pub struct RoutingExtractor<'r, 'a> {
    routes: &'r [Route<'a>],
    /// A rule asks for the strings of a file, so that every reading has them.
    literals: bool,
}

impl<'r, 'a> RoutingExtractor<'r, 'a> {
    /// A probe is small, and whether an end state asks for strings is known only once it is lowered.
    fn of_probes(routes: &'r [Route<'a>]) -> Self {
        Self {
            routes,
            literals: true,
        }
    }
}

impl FactExtractor for RoutingExtractor<'_, '_> {
    fn read(&self, file: &str, text: &str) -> Extraction {
        if self.literals {
            return self.read_with_literals(file, text);
        }
        route_for(self.routes, file).map_or_default(|route| {
            let extractor = route.language.extractor();
            extractor.read(file, text)
        })
    }

    fn read_with_literals(&self, file: &str, text: &str) -> Extraction {
        route_for(self.routes, file).map_or_default(|route| {
            let extractor = route.language.extractor();
            extractor.read_with_literals(file, text)
        })
    }
}

/// One resolver per scope, behind one port that picks the scope by the importing file.
pub struct RoutingResolver {
    resolvers: Vec<ScopeResolver>,
}

struct ScopeResolver {
    files: JsRegex,
    language: String,
    /// Of the pack's sources.
    extensions: Vec<String>,
    /// [`Vocabulary::paths`](crate::ports::Vocabulary::paths).
    paths: bool,
    resolver: Box<dyn ModuleResolver>,
}

impl ScopeResolver {
    /// Why no import that the scope reads names what the pattern is about.
    fn misnamed_symbol(&self, target: Option<StatedTarget<'_>>, symbol: &str) -> Option<String> {
        if !self.paths && is_about_paths(symbol) {
            return Some(format!(
                "a {} import names one name of its target, and no path below it and no glob.",
                self.language
            ));
        }
        self.resolver.misnamed_symbol(target, symbol)
    }
}

impl RoutingResolver {
    fn scope_for(&self, file: &str) -> Option<&ScopeResolver> {
        self.resolvers.iter().find(|one| one.files.test(file))
    }

    /// The scopes that a file which `selects` takes can be of, each with such a file, where every one
    /// of `probes` is such a file or a folder of them. A scope that no path was found for is among them, since it
    /// cannot be said to hold none.
    fn scopes_holding(
        &self,
        probes: &[String],
        selects: &dyn Fn(&str) -> bool,
    ) -> Vec<(&ScopeResolver, String)> {
        let mut out = Vec::new();
        for scope in &self.resolvers {
            let is_of_it = |file: &String| {
                self.scope_for(file)
                    .is_some_and(|own| std::ptr::eq(own, scope))
            };
            let folder = folder_of(scope.files.source());
            let mut files = Vec::new();
            for probe in probes {
                if scope.extensions.contains(&extname(probe)) {
                    files.push(probe.clone());
                }
                for extension in &scope.extensions {
                    files.push(format!("{probe}{extension}"));
                    files.push(format!("{probe}/zzprobe{extension}"));
                }
            }
            for extension in &scope.extensions {
                files.push(format!("{folder}zzprobe{extension}"));
                files.push(format!("{folder}zzprobe/zzprobe{extension}"));
            }
            files.retain(is_of_it);
            let held = files.iter().find(|file| selects(file));
            if files.is_empty() {
                out.push((scope, probes.first().cloned().unwrap_or_default()));
            } else if let Some(file) = held {
                out.push((scope, file.clone()));
            }
        }
        out
    }
}

impl ModuleResolver for RoutingResolver {
    fn resolve(
        &self,
        from_file: &str,
        specifier: &str,
    ) -> Result<ResolvedTarget, ImportUnresolved> {
        match self.scope_for(from_file) {
            Some(scope) => scope.resolver.resolve(from_file, specifier),
            None => Err(ImportUnresolved {
                from_file: from_file.to_owned(),
                specifier: specifier.to_owned(),
                detail: "no resolve scope in the architecture config matches this file".to_owned(),
            }),
        }
    }

    fn stated_target(
        &self,
        from_file: &str,
        stated: StatedTarget<'_>,
    ) -> Result<ResolvedTarget, String> {
        self.scope_for(from_file)
            .ok_or_else(|| "no resolve scope of the manifest covers the importing file".to_owned())?
            .resolver
            .stated_target(from_file, stated)
    }

    fn is_build_target(&self, file: &str) -> bool {
        self.scope_for(file)
            .is_some_and(|scope| scope.resolver.is_build_target(file))
    }

    fn misnamed(&self, from_file: &str, named: StatedTarget<'_>) -> Option<String> {
        self.scope_for(from_file)?
            .resolver
            .misnamed(from_file, named)
    }

    /// Every pack's, sorted. A source that the scopes leave out, or give to another pack, is not
    /// among them: that is how a manifest says that goodbones is not to read it.
    fn unparsed(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for scope in &self.resolvers {
            let is_left_out = |file: &String| {
                scope.extensions.contains(&extname(file))
                    && self
                        .scope_for(file)
                        .is_none_or(|own| own.language != scope.language)
            };
            let own = scope.resolver.unparsed();
            found.extend(own.into_iter().filter(|file| !is_left_out(file)));
        }
        found.sort();
        found.dedup();
        found
    }
}

/// What the core hands every extension's `load`: which language a path routes to, the kinds it
/// produces, and how a refusal is written. Read-only.
pub struct Capabilities<'r, 'a> {
    routes: &'r [Route<'a>],
}

impl<'a> Capabilities<'_, 'a> {
    /// The language a path routes to, if a scope covers it.
    pub fn language_of(&self, path: &str) -> Option<&'a dyn Language> {
        route_for(self.routes, path).map(|route| route.language)
    }

    /// The refusal, if the language `path` routes to cannot produce this binding kind.
    pub fn refuse_binding(
        &self,
        rule: &str,
        field: &str,
        kind: BindingKind,
        path: &str,
    ) -> Option<KindRefusal> {
        let language = self.language_of(path)?;
        (!language.binding_kinds().contains(&kind)).then(|| KindRefusal {
            rule: rule.to_owned(),
            field: field.to_owned(),
            kind: kind.as_str().to_owned(),
            language: language.id().to_owned(),
            because: None,
        })
    }

    /// The refusal, if the language `path` routes to cannot produce this declaration kind.
    pub fn refuse_declaration(
        &self,
        rule: &str,
        field: &str,
        kind: DeclarationKind,
        path: &str,
    ) -> Option<KindRefusal> {
        let language = self.language_of(path)?;
        (!language.declaration_kinds().contains(&kind)).then(|| KindRefusal {
            rule: rule.to_owned(),
            field: field.to_owned(),
            kind: kind.as_str().to_owned(),
            language: language.id().to_owned(),
            because: None,
        })
    }

    /// The `resolve.scopes` the routes were built from, in order: what an extension lowering a
    /// tree of its own (a campaign's `endState`) hands `lower_manifest`.
    pub fn scopes(&self) -> Vec<ResolveScope> {
        self.routes
            .iter()
            .map(|route| route.scope.clone())
            .collect()
    }

    pub fn sentence(&self, refusals: &[KindRefusal]) -> String {
        kind_refusal_sentence(refusals)
    }
}

/// What a family the core does not own is handed at load.
pub struct ExtensionContext<'c, 'r, 'a> {
    pub spec: Option<&'c dyn Any>,
    pub config_path: &'c str,
    pub repo_root: &'c str,
    pub config: &'c Manifest,
    /// The languages the manifest reaches ([`reached_languages`]).
    pub languages: &'c [&'a dyn Language],
    pub file_system: &'c dyn FileSystem,
    pub extractor: &'c dyn FactExtractor,
    pub capabilities: &'c Capabilities<'r, 'a>,
    /// The tree nodes stating a field this family claims (`ManifestExtension::node_fields`),
    /// placed as the core places them, in the order written.
    pub nodes: &'c [PlacedNode],
    /// Every `use` the manifest's expansion replaced: what `fragment_of` reads.
    pub substitutions: &'c [Substitution],
    /// A refusal at a path into the manifest, worded with its line as a decode error is.
    pub describe: &'c Describe<'c>,
    pub now: f64,
}

/// What an extension loaded: its value, the places of its rules that fail their probes, the
/// kinds it refuses, and the ids it states.
pub struct LoadedExtension {
    pub value: Box<dyn Any>,
    pub vacuous: Vec<String>,
    pub refusals: Vec<KindRefusal>,
    /// The ids its entries state, held to the core's and to each other.
    pub ids: Vec<StatedId>,
    /// One of its rules is about the strings of a file: every facts the policy's extractor reads then
    /// have them.
    pub reads_literals: bool,
}

/// A family the core does not own: its decode half, and its load.
pub trait PolicyExtension: ManifestExtension {
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError>;
}

/// What `load_policy` takes.
pub struct LoadPolicyInput<'i, 'a> {
    pub repo_root: &'i str,
    pub config_path: &'i str,
    pub manifest: &'i Value,
    pub locate: Option<&'i ManifestLocator>,
    /// The packs the host carries, its default one first.
    pub languages: &'a [&'a dyn Language],
    pub file_system: &'i dyn FileSystem,
    pub extensions: &'i [&'i dyn PolicyExtension],
    pub uninstalled: &'i [UninstalledExtension],
    pub now: f64,
}

/// A host's look at a manifest it has read, before it is decoded: what it refuses that the core
/// would not, and what it loads that the manifest names (a campaign's `fn` modules). It is handed
/// the manifest's path, every file it was read from (that one and each `include`), and its value.
pub type ManifestScreen<'s> = &'s dyn Fn(&str, &[String], &Value) -> Result<(), LoadError>;

/// What a host composes a policy from.
pub struct LoadPolicyFileInput<'i, 'a> {
    /// The repository, absolute.
    pub repo_root: &'i str,
    /// The manifest the host names (`ARCHITECTURE_CONFIG`, `--against`), relative to the
    /// repository; `None` discovers it by name.
    pub config: Option<&'i str>,
    pub languages: &'a [&'a dyn Language],
    pub file_system: &'i dyn FileSystem,
    /// What runs a JavaScript manifest; without it, one is refused.
    pub modules: Option<&'i dyn ModuleReader>,
    pub extensions: &'i [&'i dyn PolicyExtension],
    pub uninstalled: &'i [UninstalledExtension],
    pub screen: Option<ManifestScreen<'i>>,
    /// `ARCHITECTURE_NOW`, as the environment has it.
    pub pinned_now: Option<&'i str>,
    /// The process's clock, in epoch milliseconds.
    pub clock: f64,
}

/// The policy the hosts evaluate.
pub struct LoadedPolicy<'a> {
    pub repo_root: String,
    pub config: Manifest,
    pub lowered: LoweredRules,
    /// The ids the entries state, a family's that the core does not own among them.
    pub ids: BTreeSet<String>,
    pub import_rules: Vec<CompiledImportRule>,
    /// The files under a node that says `unrestricted: true`.
    pub unrestricted: Vec<JsRegex>,
    pub export_rules: Vec<CompiledExportRule>,
    pub member_rules: Vec<CompiledMemberRule>,
    pub surface_rules: Vec<CompiledSurfaceRule>,
    /// Some rule, of `tree` or of a family that the core does not own, is about the strings of a
    /// file. Facts read for a policy without one do not have them.
    pub reads_literals: bool,
    pub graph: CompiledGraph,
    pub adoption: Adoption,
    pub structure: CompiledStructure,
    /// What each loaded extension loaded, by its id. Opaque here.
    pub extensions: Vec<(String, Box<dyn Any>)>,
    pub now: f64,
    /// The languages the manifest reaches ([`reached_languages`]): what the host walks.
    pub languages: Vec<&'a dyn Language>,
    /// The host's other packs, which read nothing here: a file of theirs is unread wherever it is.
    pub unreached: Vec<&'a dyn Language>,
    pub routes: Vec<Route<'a>>,
    pub resolver: RoutingResolver,
    pub ignore_unresolved: Vec<JsRegex>,
    pub notices: Vec<String>,
}

impl<'a> LoadedPolicy<'a> {
    /// The extractor that routes each file to its language.
    pub fn extractor(&self) -> RoutingExtractor<'_, 'a> {
        RoutingExtractor {
            routes: &self.routes,
            literals: self.reads_literals,
        }
    }

    /// The places of the entries a violation came of, by the names lowering builds there. The
    /// rule's own name is that already, where it has no `id`: then there are none here.
    pub fn places_of(&self, violation: &Violation) -> Vec<&str> {
        if !self.ids.contains(&violation.rule_name) {
            return Vec::new();
        }
        let rules = IdentifiedRules {
            imports: &self.import_rules,
            members: &self.member_rules,
            surface: &self.surface_rules,
            structure: &self.structure,
        };
        rules.places_of(violation)
    }

    /// Whether some pack is to read the file: one that no scope covers has no facts, whatever is in
    /// it.
    pub fn reads(&self, file: &str) -> bool {
        route_for(&self.routes, file).is_some()
    }

    /// The rules of the families that judge one file at a time.
    pub fn per_file_rules(&self) -> PerFileRules<'_> {
        PerFileRules {
            imports: &self.import_rules,
            exports: &self.export_rules,
            members: &self.member_rules,
            surface: &self.surface_rules,
            structure: &self.structure,
        }
    }

    /// Who is to read a source file, by the first scope that covers it.
    pub fn reading_of(&self, file: &str) -> Reading<'a> {
        match route_for(&self.routes, file).map(|route| route.language) {
            None => Reading::Uncovered,
            Some(language) if language.extensions().contains(&extname(file)) => {
                Reading::By(language)
            }
            Some(language) => Reading::HandedTo(language),
        }
    }

    /// Whether some pack of the host reads files of this one's ending.
    pub fn is_source(&self, file: &str) -> bool {
        let extension = extname(file);
        let mut packs = self.languages.iter().chain(&self.unreached);
        packs.any(|one| one.extensions().contains(&extension))
    }

    /// The packs whose files a host walks for [`LoadedPolicy::unread_among`] alone: those the
    /// manifest does not reach, or none where no node states a rule that a file could be under.
    pub fn walked_for_unread(&self) -> &[&'a dyn Language] {
        if states_a_rule(self.per_file_rules()) {
            &self.unreached
        } else {
            &[]
        }
    }

    /// The source files that a node's own `imports`, `members`, `surface` or `lines` selects and
    /// no pack reads (ADR 7), by folder and node. One that `unparsed` names is left to it.
    pub fn unread_among<'f>(
        &self,
        files: impl IntoIterator<Item = &'f String>,
        unparsed: &[String],
    ) -> Vec<UnreadFolder> {
        let unread = files.into_iter().filter_map(|file| {
            if !self.is_source(file) || unparsed.contains(file) {
                return None;
            }
            match self.reading_of(file) {
                Reading::By(_) => None,
                Reading::Uncovered => Some((file.as_str(), None)),
                Reading::HandedTo(language) => Some((file.as_str(), Some(language.id()))),
            }
        });
        let rules = self.per_file_rules();
        let mut found = unread_folders_of(rules, unread, |file| self.is_judged(file));
        if !found.is_empty() {
            let packs = &self.languages;
            settle(&mut found, &stating_nodes_of(&self.config), |ending| {
                packs
                    .iter()
                    .any(|one| one.extensions().iter().any(|known| known == ending))
            });
        }
        found
    }

    /// Why no pack reads a source file, or `None` where one does.
    pub fn why_unread(&self, file: &str) -> Option<String> {
        if !self.is_source(file) {
            return None;
        }
        match self.reading_of(file) {
            Reading::By(_) => None,
            Reading::Uncovered => Some(why_unread(None)),
            Reading::HandedTo(language) => Some(why_unread(Some(language.id()))),
        }
    }

    /// The walked files of a loaded language's extensions (`collectFindings`'s `known` filter): a
    /// root naming another file is walked, and counted by the reports, but evaluated by no family.
    pub fn evaluated(&self, walked: &[String]) -> Vec<String> {
        let judged = walked.iter().filter(|file| self.is_judged(file));
        judged.cloned().collect()
    }

    /// Whether the rules that need no pack judge a file: one of an ending that some pack here has.
    pub fn is_judged(&self, file: &str) -> bool {
        let extension = extname(file);
        let mut languages = self.languages.iter();
        languages.any(|language| language.extensions().contains(&extension))
    }

    /// Every file that was to be read and could not be parsed, sorted and once each: of `files`,
    /// whether or not a rule asked for the facts, and of what the packs read by themselves to
    /// resolve with, which may be outside of every root.
    pub fn unparsed_among(
        &self,
        files: &[String],
        is_unparsed: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        let of_files = files.iter().filter(|file| is_unparsed(file)).cloned();
        let mut unparsed: Vec<String> = of_files.chain(self.resolver.unparsed()).collect();
        unparsed.sort();
        unparsed.dedup();
        unparsed
    }

    /// The parts of the policy a report reads.
    pub fn report_policy(&self) -> ReportPolicy<'_> {
        ReportPolicy {
            rules: CoverageInputs {
                imports: &self.import_rules,
                structure: &self.structure,
                members: &self.member_rules,
                surface: &self.surface_rules,
                graph: &self.graph,
            },
            config: &self.config,
            adoption: &self.adoption,
        }
    }

    pub fn capabilities(&self) -> Capabilities<'_, 'a> {
        Capabilities {
            routes: &self.routes,
        }
    }

    /// [`ModuleResolver::modules_within`], of the pack that reads the importing file.
    pub fn modules_within(&self, from: &str, target: &ResolvedTarget, path: &[&str]) -> usize {
        self.resolver
            .scope_for(from)
            .map_or(0, |scope| scope.resolver.modules_within(target, path))
    }

    /// The second kind check (ADR 3): once the host has walked the tree, each core rule is
    /// checked against the language of every walked file its `from` and `fromNot` select.
    pub fn kind_refusals_over(&self, files: &[String]) -> Vec<KindRefusal> {
        self.capabilities().refusals_of(
            &self.lowered,
            CompiledRules {
                exports: &self.export_rules,
                members: &self.member_rules,
                surface: &self.surface_rules,
            },
            files,
            RulesOf::Tree,
        )
    }
}

/// The compiled rules that name kinds, in the order of the rules they are of.
#[derive(Clone, Copy)]
pub struct CompiledRules<'r> {
    pub exports: &'r [CompiledExportRule],
    pub members: &'r [CompiledMemberRule],
    pub surface: &'r [CompiledSurfaceRule],
}

/// Whose rules are asked about, which decides what a rule is asked by.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RulesOf {
    /// By the path of its probe, whether or not such a file is there, and by each file it selects.
    Tree,
    /// By each file of the sector it selects, and by its probe where it selects none: what a sector
    /// is written in is known, and the probe of a folder may be of another language.
    EndState,
}

impl Capabilities<'_, '_> {
    /// What core rules name that the language of a file they are about cannot say, once each.
    /// `tree` and the end state of a campaign both ask this, and nothing else does.
    pub fn refusals_of(
        &self,
        rules: &LoweredRules,
        compiled: CompiledRules<'_>,
        files: &[String],
        whose: RulesOf,
    ) -> Vec<KindRefusal> {
        let paths = |probe: &str, from: &[JsRegex], from_not: &[Pattern]| -> Vec<String> {
            let mut paths: Vec<String> = files
                .iter()
                .filter(|file| first_from_match(from, from_not, file).is_some())
                .cloned()
                .collect();
            // A sector that its `except` excuses is of no language that matters.
            let is_about = || first_from_match(from, from_not, probe).is_some();
            if whose == RulesOf::Tree || paths.is_empty() && is_about() {
                paths.insert(0, probe.to_owned());
            }
            paths
        };
        let routed = {
            let mut all: Vec<&dyn Language> = self.routes.iter().map(|one| one.language).collect();
            all.sort_by_key(|one| one.id().to_owned());
            all.dedup_by_key(|one| one.id().to_owned());
            all
        };
        // A name may be of any language that the rule reaches.
        let reached = |from: &[JsRegex], from_not: &[Pattern]| -> Vec<&dyn Language> {
            let of_files: Vec<&dyn Language> = files
                .iter()
                .filter(|file| first_from_match(from, from_not, file).is_some())
                .filter_map(|file| self.language_of(file).map(|one| one as &dyn Language))
                .collect();
            let mut all = if of_files.is_empty() {
                self.routes.iter().map(|one| one.language).collect()
            } else {
                of_files
            };
            all.sort_by_key(|one| one.id().to_owned());
            all.dedup_by_key(|one| one.id().to_owned());
            all
        };
        let mut found = Vec::new();
        for (rule, compiled) in rules.exports.iter().zip(compiled.exports) {
            for path in paths(&rule.probe.from, &compiled.from, &compiled.from_not) {
                found.extend(export_kind_refusals(self, rule, &path));
            }
        }
        for (rule, compiled) in rules.members.iter().zip(compiled.members) {
            for path in paths(&rule.probe.from, &compiled.from, &compiled.from_not) {
                found.extend(member_kind_refusals(self, rule, compiled, &path));
            }
            let place = rule.place.as_ref().unwrap_or(&rule.name);
            let languages = reached(&compiled.from, &compiled.from_not);
            found.extend(names_refused(&languages, place, &names_of_member(rule)));
            found.extend(calls_refused(&routed, &languages, place, rule));
        }
        for (rule, compiled) in rules.surface.iter().zip(compiled.surface) {
            for path in paths(&rule.probe.from, &compiled.from, &compiled.from_not) {
                found.extend(surface_kind_refusals(self, rule, &path));
            }
            let place = rule.place.as_ref().unwrap_or(&rule.name);
            let languages = reached(&compiled.from, &compiled.from_not);
            found.extend(names_refused(&languages, place, &names_of_export(rule)));
        }
        let mut unique = Vec::new();
        for one in found {
            if !unique.contains(&one) {
                unique.push(one);
            }
        }
        unique
    }
}

fn export_kind_refusals(
    capabilities: &Capabilities<'_, '_>,
    rule: &crate::modules::manifest::domain::rules::ExportRule,
    path: &str,
) -> Vec<KindRefusal> {
    let mut out = Vec::new();
    for kind in rule.kinds.iter().flatten() {
        out.extend(capabilities.refuse_binding(&rule.name, "kinds", *kind, path));
    }
    if let Some(kind) = rule.probe.kind {
        out.extend(capabilities.refuse_binding(&rule.name, "probe.kind", kind, path));
    }
    out
}

fn member_kind_refusals(
    capabilities: &Capabilities<'_, '_>,
    rule: &crate::modules::manifest::domain::rules::MemberRule,
    compiled: &CompiledMemberRule,
    path: &str,
) -> Vec<KindRefusal> {
    let place = rule.place.as_ref().unwrap_or(&rule.name);
    let mut out = Vec::new();
    for kind in rule.declares.iter().flatten() {
        out.extend(capabilities.refuse_declaration(place, "declares", *kind, path));
    }
    if let Some(kind) = rule.probe.declares {
        out.extend(capabilities.refuse_declaration(place, "probe.declares", kind, path));
    }
    if let Some(language) = capabilities.language_of(path) {
        out.extend(member_words_refused(language, rule));
        out.extend(words_refused(language, compiled, path));
    }
    let is_probe = path == rule.probe.from;
    out.extend(listing_kind_refusals(
        capabilities,
        place,
        compiled,
        (path, is_probe),
    ));
    out
}

/// The list of a rule, where it is a file that no pack reads, or of a language without its subject:
/// it would list nothing whatever is in it. The path of a probe holds captures that it made up, so of
/// a list named by one only the ending is known, and a file that is judged tells the rest.
fn listing_kind_refusals(
    capabilities: &Capabilities<'_, '_>,
    place: &str,
    compiled: &CompiledMemberRule,
    (path, is_probe): (&str, bool),
) -> Option<KindRefusal> {
    let listing = compiled.listed_in.as_ref()?;
    let captures = first_from_match(&compiled.from, &compiled.from_not, path)?;
    let list = listing.file(&captures);
    // A scope may take in every file, of whatever ending.
    let ending = extname(&list);
    let of_ending = |one: &&dyn Language| one.extensions().contains(&ending);
    let has_subject = |one: &dyn Language| {
        let mut subjects = one.vocabulary().subjects.iter();
        subjects.any(|(subject, _)| *subject == listing.subject)
    };
    let is_guessed = is_probe && listing.is_by_a_capture();
    let language = if is_guessed {
        if listing.ends_by_a_capture() {
            return None;
        }
        let mut routes = capabilities.routes.iter().map(|one| one.language);
        let mut readers = routes.clone().filter(of_ending);
        readers
            .find(|one| has_subject(*one))
            .or_else(|| routes.find(of_ending))
    } else {
        capabilities.language_of(&list).filter(of_ending)
    };
    let Some(language) = language else {
        return Some(KindRefusal {
            rule: place.to_owned(),
            field: "listedIn.file".to_owned(),
            kind: list,
            language: "no language".to_owned(),
            because: Some("no pack reads that file, so it would list nothing".to_owned()),
        });
    };
    (!has_subject(language)).then(|| KindRefusal {
        rule: place.to_owned(),
        field: "listedIn.subject".to_owned(),
        kind: listing.subject.as_str().to_owned(),
        language: language.id().to_owned(),
        because: Some("its files have no such subject".to_owned()),
    })
}

fn surface_kind_refusals(
    capabilities: &Capabilities<'_, '_>,
    rule: &crate::modules::manifest::domain::rules::SurfaceRule,
    path: &str,
) -> Vec<KindRefusal> {
    let place = rule.place.as_ref().unwrap_or(&rule.name);
    let mut out = Vec::new();
    for kind in rule.kinds.iter().flatten() {
        out.extend(capabilities.refuse_binding(place, "kinds", *kind, path));
    }
    for kind in rule.declares.iter().flatten() {
        out.extend(capabilities.refuse_declaration(place, "declares", *kind, path));
    }
    if let Some(language) = capabilities.language_of(path) {
        out.extend(surface_words_refused(language, rule));
    }
    for (index, site) in rule.probe.sites.iter().flatten().enumerate() {
        out.extend(capabilities.refuse_binding(
            place,
            &format!("probe.sites[{index}].kind"),
            site.kind,
            path,
        ));
        if let Some(kind) = site.declares {
            out.extend(capabilities.refuse_declaration(
                place,
                &format!("probe.sites[{index}].declares"),
                kind,
                path,
            ));
        }
    }
    out
}

fn refused(config_path: &str, detail: String) -> LoadError {
    LoadError::Config(ConfigInvalid {
        config_path: config_path.to_owned(),
        detail,
    })
}

/// The adoption ceilings in `limits`: a policy with more unrestricted or partial nodes than
/// it allows itself is refused.
fn within_adoption_ceilings(
    config_path: &str,
    config: &Manifest,
    adoption: &Adoption,
) -> Result<(), LoadError> {
    let limits = config.limits.clone().unwrap_or_default();
    let ceilings = [
        ("unrestricted", &adoption.unrestricted, limits.unrestricted),
        ("partial", &adoption.partial, limits.partial),
    ];
    let exceeded: Vec<String> = ceilings
        .iter()
        .filter_map(|(label, nodes, ceiling)| {
            let count = nodes.len() as f64;
            let ceiling = (*ceiling)?;
            (count > ceiling).then(|| {
                format!(
                    "{label}: {} nodes against a ceiling of {} ({})",
                    nodes.len(),
                    js_number(ceiling),
                    nodes.join(", ")
                )
            })
        })
        .collect();
    if !exceeded.is_empty() {
        return Err(refused(
            config_path,
            format!(
                "the policy exceeds its own adoption ceiling — {}. Tighten a tier, or raise the ceiling in `limits` on purpose.",
                exceeded.join("; ")
            ),
        ));
    }
    Ok(())
}

/// An exports rule's `fix` is refused unless a loaded language implements it.
fn fixes_implemented(
    config_path: &str,
    export_rules: &[CompiledExportRule],
    languages: &[&dyn Language],
) -> Result<(), LoadError> {
    let unfixable: Vec<String> = export_rules
        .iter()
        .filter_map(|rule| {
            let fix = rule.fix?;
            (!languages.iter().any(|one| one.fixes().contains(&fix)))
                .then(|| format!("{} ({})", rule.name, fix.as_str()))
        })
        .collect();
    if !unfixable.is_empty() {
        return Err(refused(
            config_path,
            format!(
                "these exports rules name a fix no loaded language implements: {}. Drop the fix, or load a language pack that carries it.",
                unfixable.join(", ")
            ),
        ));
    }
    Ok(())
}

/// A rule whose probe failed, named with the language that parsed its source, if it has one.
fn named_with_parser(name: &str, has_source: bool, from: &str, routes: &[Route<'_>]) -> String {
    if !has_source {
        return name.to_owned();
    }
    let parsed_by = match route_for(routes, from) {
        None => format!(
            " — no resolve scope covers its probe {}, so no language parsed it",
            json_quote(from)
        ),
        Some(route) => format!(
            " — probe parsed by {}, selected by the scope {}",
            route.language.id(),
            json_quote(route.scope.files.source())
        ),
    };
    format!("{name}{parsed_by}")
}

/// Where the source of a probe is read as if it stood, and what the captures of the rule's node hold
/// there: a name built from them is built from these.
fn read_as(manifest: &Manifest, node: Option<&str>, from: &str) -> String {
    let captures = node.map_or_default(|node| captures_at_probe(manifest, node, from));
    if captures.is_empty() {
        return String::new();
    }
    let held: Vec<String> = captures
        .iter()
        .map(|(name, value)| format!("{{{name}}} is `{value}`"))
        .collect();
    format!(
        " — its source is read as {from}, where {}",
        held.join(" and ")
    )
}

/// An `exports` rule whose probe failed: one with a source says where else it may be read from.
fn export_rule_named(rule: &CompiledExportRule, routes: &[Route<'_>]) -> String {
    let authored = rule.probe.source.is_some();
    let name = named_with_parser(&rule.name, authored, &rule.probe.from, routes);
    if authored {
        format!("{name} (`probe.from` names the file it is read as)")
    } else {
        name
    }
}

/// A rule that does not report its own probe enforces nothing, and is refused.
fn every_probe_reported(
    config_path: &str,
    repo_root: &str,
    vacuous: &[String],
    routes: &[Route<'_>],
) -> Result<(), LoadError> {
    if !vacuous.is_empty() {
        let resolver = resolver_of(config_path, repo_root, routes);
        let unparsed = resolver.map_or_default(|one| one.unparsed());
        // A probe's source is read as if it stood in the tree, so the tree may be what is wrong.
        let amiss = if unparsed.is_empty() {
            String::new()
        } else {
            format!(
                " goodbones could not parse {}, and a probe may be read otherwise for it: fix that first.",
                unparsed.join(", ")
            )
        };
        return Err(refused(
            config_path,
            format!(
                "these rules do not report their own probe, so they enforce nothing: {}. Fix the rule or its probe — a rule that cannot flag a violation it was written for is worse than no rule. A probe with a source snippet fails when the parser reads no site of that name out of it; `goodbones facts` shows what the parser reads.{amiss}",
                vacuous.join(", ")
            ),
        ));
    }
    Ok(())
}

/// Each family the core does not own, loaded with what it decoded and the nodes it claims.
fn load_extensions(
    extensions: &[&dyn PolicyExtension],
    shared: &ExtensionContext<'_, '_, '_>,
    mut specs: Vec<(String, Box<dyn Any>)>,
    claimed_nodes: &[(String, Vec<ClaimedNode>)],
) -> Result<Vec<(String, LoadedExtension)>, LoadError> {
    let mut out = Vec::new();
    for extension in extensions {
        let spec = specs
            .iter()
            .position(|(id, _)| id == extension.id())
            .map(|at| specs.swap_remove(at).1);
        let claimed = claimed_nodes
            .iter()
            .find(|(id, _)| id == extension.id())
            .map_or(&[][..], |(_, claimed)| claimed.as_slice());
        let nodes = place_claimed_nodes(shared.config, claimed)
            .map_err(|thrown| LoadError::Thrown(thrown.0))?;
        let loaded = extension.load(&ExtensionContext {
            spec: spec.as_deref(),
            nodes: &nodes,
            ..*shared
        })?;
        out.push((extension.id().to_owned(), loaded));
    }
    Ok(out)
}

/// The manifest lowered to flat rules, each probed in the language its scope routes to; a
/// lowering that refuses something is refused.
fn lowered(
    config_path: &str,
    config: &Manifest,
    routes: &[Route<'_>],
    languages: &[&dyn Language],
    substitutions: &[Substitution],
) -> Result<LoweredRules, LoadError> {
    let probe_languages: Vec<ProbeLanguage> = languages
        .iter()
        .map(|one| ProbeLanguage {
            id: one.id().to_owned(),
            extensions: one.extensions().to_vec(),
        })
        .collect();
    let scopes: Vec<ResolveScope> = routes.iter().map(|route| route.scope.clone()).collect();
    let rules = lower_manifest(config, &scopes, &probe_languages, substitutions, false)
        .map_err(|thrown| LoadError::Thrown(thrown.0))?;
    if !rules.refusals.is_empty() {
        return Err(refused(config_path, rules.refusals.join("\n")));
    }
    Ok(rules)
}

/// The rules of `graph`, compiled. One that takes the build targets for its entries is refused where
/// no language the manifest reaches knows them: it would report the file that a build starts at.
fn graph_rules(
    config_path: &str,
    rules: &LoweredRules,
    routes: &[Route<'_>],
) -> Result<CompiledGraph, LoadError> {
    let mut graph = compile_graph_rules(&rules.graph)?;
    let scopes = routes.iter().map(|route| TargetScope {
        files: route.scope.files.clone(),
        knows_targets: route.language.vocabulary().build_targets,
    });
    graph.target_scopes = scopes.collect();
    let asking = graph.orphans.iter().find(|rule| rule.build_targets);
    if let Some(rule) = asking
        && !graph.target_scopes.iter().any(|one| one.knows_targets)
    {
        return Err(refused(
            config_path,
            format!(
                "the orphans rule {} states `buildTargets`, and no language of `resolve.scopes` knows the files a build starts at. Name them in `entry`.",
                json_quote(&rule.name)
            ),
        ));
    }
    Ok(graph)
}

/// The names the author gave the rules that are stated beside the tree.
fn flat_names(rules: &LoweredRules) -> Vec<&String> {
    let graph = &rules.graph;
    let exports = rules.exports.iter().map(|one| &one.name);
    exports
        .chain(graph.cycles.iter().map(|one| &one.name))
        .chain(graph.orphans.iter().map(|one| &one.name))
        .chain(graph.reach.iter().map(|one| &one.name))
        .collect()
}

/// A resolver per scope, from the language it routes to, routed by file.
fn resolver_of(
    config_path: &str,
    repo_root: &str,
    routes: &[Route<'_>],
) -> Result<RoutingResolver, LoadError> {
    let mut resolvers = Vec::new();
    for route in routes {
        let resolver = route
            .language
            .make_resolver(repo_root, &route.scope)
            .map_err(|error| refused(config_path, error.to_string()))?;
        resolvers.push(ScopeResolver {
            files: route.scope.files.clone(),
            language: route.language.id().to_owned(),
            extensions: route.language.extensions().to_vec(),
            paths: route.language.vocabulary().paths,
            resolver,
        });
    }
    Ok(RoutingResolver { resolvers })
}

/// The rules about what no import can have, by its spelling: each would pass whatever the files
/// import. That is so where no scope that the rule's files can be of has an answer: in a repository of
/// two languages a name need be one in one of them. `tree` and the end state of a campaign both ask
/// this.
pub fn misnamed_targets(rules: &[ImportRule], resolver: &RoutingResolver) -> Vec<String> {
    let mut out = Vec::new();
    for rule in rules {
        let named = match (&rule.external, &rule.builtin) {
            (Some(package), _) => Some(StatedTarget::External {
                package,
                path: None,
            }),
            (None, Some(name)) => Some(StatedTarget::Builtin(name)),
            (None, None) => None,
        };
        if named.is_none() && rule.symbols_written.is_empty() {
            continue;
        }
        // One that does not compile is refused as that.
        let Ok(compiled) = compile_import_rule(rule) else {
            continue;
        };
        let scopes = resolver.scopes_holding(&rule.importers, &|file| {
            first_from_match(&compiled.from, &compiled.from_not, file).is_some()
        });
        let place = rule.place.as_ref().unwrap_or(&rule.name);
        let in_none = |why: &dyn Fn(&(&ScopeResolver, String)) -> Option<String>| {
            let said: Option<Vec<String>> = scopes.iter().map(why).collect();
            let mut said = said.filter(|said| !said.is_empty())?;
            said.dedup();
            Some(said.join(" "))
        };
        if let Some(named) = named
            && let Some(detail) = in_none(&|(scope, file)| scope.resolver.misnamed(file, named))
        {
            out.push(format!(
                "imports rule \"{place}\" is about a target that no import has: {detail}"
            ));
            continue;
        }
        for symbol in &rule.symbols_written {
            // One scope may have the target and another the name, and then no import has both.
            let why = |(scope, file): &(&ScopeResolver, String)| {
                named
                    .and_then(|named| scope.resolver.misnamed(file, named))
                    .or_else(|| scope.misnamed_symbol(named, symbol))
            };
            if let Some(detail) = in_none(&why) {
                out.push(format!(
                    "imports rule \"{place}\" is about \"{symbol}\", which no import names: {detail}"
                ));
            }
        }
    }
    out
}

/// The resolver of the policy, unless a rule is about a target that it gives no import.
fn resolver_for(
    config_path: &str,
    repo_root: &str,
    routes: &[Route<'_>],
    rules: &LoweredRules,
) -> Result<RoutingResolver, LoadError> {
    let resolver = resolver_of(config_path, repo_root, routes)?;
    let misnamed = misnamed_targets(&rules.imports, &resolver);
    if misnamed.is_empty() {
        return Ok(resolver);
    }
    Err(refused(config_path, misnamed.join("\n")))
}

/// The folder that every path of a scope's pattern is in, as far as the pattern begins with one.
fn folder_of(pattern: &str) -> String {
    let mut out = String::new();
    let mut rest = pattern.strip_prefix('^').unwrap_or_default().chars();
    while let Some(one) = rest.next() {
        match one {
            '\\' => match rest.next() {
                Some(escaped) if !escaped.is_alphanumeric() => out.push(escaped),
                _ => break,
            },
            '(' | ')' | '[' | '.' | '*' | '+' | '?' | '{' | '|' | '$' => break,
            _ => out.push(one),
        }
    }
    let end = out.rfind('/').map_or(0, |at| at + 1);
    out.truncate(end);
    out
}

/// `resolve.ignoreUnresolved`, compiled.
fn ignore_unresolved_of(config: &Manifest) -> Result<Vec<JsRegex>, LoadError> {
    config
        .resolve
        .ignore_unresolved
        .iter()
        .flatten()
        .map(|pattern| JsRegex::new(pattern).map_err(|error| LoadError::Thrown(error.to_string())))
        .collect()
}

fn unrestricted_of(rules: &LoweredRules) -> Result<Vec<JsRegex>, LoadError> {
    let paths = PatternList::Many(rules.unrestricted_paths.clone());
    Ok(compile_patterns("unrestricted", "path", Some(&paths))?)
}

/// The ids of the policy, once they are held to each other and to the names of the flat rules.
fn ids_held(
    config_path: &str,
    ids: &[StatedId],
    rules: &LoweredRules,
    describe: &Describe<'_>,
) -> Result<BTreeSet<String>, LoadError> {
    let refusals = id_refusals(ids, &flat_names(rules), describe);
    if refusals.is_empty() {
        return Ok(ids.iter().map(|one| one.id.clone()).collect());
    }
    Err(refused(
        config_path,
        format!("these ids cannot stand:\n{}", refusals.join("\n")),
    ))
}

/// The rules over what one file says that do not report their own probe, by their places.
fn rules_reading_nothing(
    manifest: &Manifest,
    routes: &[Route<'_>],
    extractor: &RoutingExtractor<'_, '_>,
    (imports, exports): (&[CompiledImportRule], &[CompiledExportRule]),
    (members, surface): (&[CompiledMemberRule], &[CompiledSurfaceRule]),
) -> Vec<String> {
    let named = |name: &str, node: Option<&str>, parsed: bool, from: &str| {
        let told = named_with_parser(name, parsed, from, routes);
        if parsed {
            format!("{told}{}", read_as(manifest, node, from))
        } else {
            told
        }
    };
    let mut vacuous: Vec<String> = rules_failing_their_probe(imports)
        .iter()
        .map(|rule| rule.place.clone())
        .collect();
    vacuous.extend(
        export_rules_failing_their_probe(exports, extractor)
            .into_iter()
            .map(|rule| export_rule_named(rule, routes)),
    );
    vacuous.extend(
        member_rules_failing_their_probe(members, extractor)
            .into_iter()
            .map(|rule| {
                named(
                    &rule.place,
                    rule.node.as_deref(),
                    rule.probe.source.is_some(),
                    &rule.probe.from,
                )
            }),
    );
    vacuous.extend(
        surface_rules_failing_their_probe(surface, extractor)
            .into_iter()
            .map(|rule| {
                named(
                    &rule.place,
                    rule.node.as_deref(),
                    rule.probe.source.is_some(),
                    &rule.probe.from,
                )
            }),
    );
    vacuous
}

/// Whether one of these rules is about the strings of a file, or has them for its list.
pub fn reads_literals(rules: &[CompiledMemberRule]) -> bool {
    rules.iter().any(|rule| {
        let listed = rule.listed_in.as_ref().map(|one| one.subject);
        [Some(rule.subject), listed].contains(&Some(MemberSubject::Literals))
    })
}

/// Anything wrong with the policy — a bad shape, an uncompilable pattern, a rule that cannot
/// report its own probe, a kind its language cannot produce — is refused.
pub fn load_policy<'a>(input: &LoadPolicyInput<'_, 'a>) -> Result<LoadedPolicy<'a>, LoadError> {
    let config_path = input.config_path;
    let mut manifest_extensions: Vec<&dyn ManifestExtension> = Vec::new();
    for extension in input.extensions {
        manifest_extensions.push(*extension);
    }
    let decoded = decode_manifest(
        config_path,
        input.manifest,
        &DecodeOptions {
            locate: input.locate,
            extensions: &manifest_extensions,
            uninstalled: input.uninstalled,
        },
    )?;
    let config = decoded.manifest;

    let routes = routes_of(config_path, &config.resolve.scopes, input.languages)?;
    let languages = reached_languages(&config.resolve.scopes, input.languages);

    let rules = lowered(
        config_path,
        &config,
        &routes,
        input.languages,
        &decoded.substitutions,
    )?;

    within_adoption_ceilings(config_path, &config, &rules.adoption)?;

    let import_rules = compile_import_rules(&rules.imports)?;
    let export_rules = compile_export_rules(&rules.exports)?;

    fixes_implemented(config_path, &export_rules, input.languages)?;

    let member_rules = compile_member_rules(&rules.members)?;
    let surface_rules = compile_surface_rules(&rules.surface)?;
    let graph = graph_rules(config_path, &rules, &routes)?;
    let structure = compile_structure(&rules.structure)?;

    let extractor = RoutingExtractor::of_probes(&routes);
    let capabilities = Capabilities { routes: &routes };

    let mut kind_refusals = capabilities.refusals_of(
        &rules,
        CompiledRules {
            exports: &export_rules,
            members: &member_rules,
            surface: &surface_rules,
        },
        &[],
        RulesOf::Tree,
    );

    let shared = ExtensionContext {
        spec: None,
        config_path,
        repo_root: input.repo_root,
        config: &config,
        languages: &languages,
        file_system: input.file_system,
        extractor: &extractor,
        capabilities: &capabilities,
        nodes: &[],
        substitutions: &decoded.substitutions,
        describe: &|path, detail| {
            describe_issue(
                config_path,
                input.locate,
                &decoded.substitutions,
                path,
                detail,
            )
        },
        now: input.now,
    };
    let mut loaded_extensions = Vec::new();
    let mut extension_vacuous = Vec::new();
    let mut ids = rules.ids.clone();
    let mut reads_literals = reads_literals(&member_rules);
    for (id, loaded) in load_extensions(
        input.extensions,
        &shared,
        decoded.extensions,
        &decoded.nodes,
    )? {
        loaded_extensions.push((id, loaded.value));
        extension_vacuous.extend(loaded.vacuous);
        kind_refusals.extend(loaded.refusals);
        ids.extend(loaded.ids);
        reads_literals |= loaded.reads_literals;
    }

    if !kind_refusals.is_empty() {
        return Err(refused(config_path, kind_refusal_sentence(&kind_refusals)));
    }
    let ids = ids_held(config_path, &ids, &rules, shared.describe)?;

    let mut vacuous = rules_reading_nothing(
        &config,
        &routes,
        &extractor,
        (&import_rules, &export_rules),
        (&member_rules, &surface_rules),
    );
    vacuous.extend(structure_rules_failing_their_probe(&structure));
    vacuous.extend(graph_rules_failing_their_probe(&graph));
    vacuous.extend(extension_vacuous);

    every_probe_reported(config_path, input.repo_root, &vacuous, &routes)?;

    Ok(LoadedPolicy {
        repo_root: input.repo_root.to_owned(),
        resolver: resolver_for(config_path, input.repo_root, &routes, &rules)?,
        ignore_unresolved: ignore_unresolved_of(&config)?,
        config,
        import_rules,
        unrestricted: unrestricted_of(&rules)?,
        adoption: rules.adoption.clone(),
        lowered: rules,
        ids,
        export_rules,
        member_rules,
        surface_rules,
        reads_literals,
        graph,
        structure,
        extensions: loaded_extensions,
        now: input.now,
        unreached: others_than(&languages, input.languages),
        languages,
        routes,
        notices: decoded.notices,
    })
}
