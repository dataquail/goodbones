//! The repository as this host holds it: the policy, the walk, every file's facts keyed by its
//! text's hash, and what the last evaluation found, placed in the files it is about.
//!
//! The policy is loaded through the core's `load_policy_file_use_case`, and a tree
//! is evaluated through the same use-cases `check` runs (`collect_findings_use_case`,
//! `check_report_use_case`), so the editor and the CLI cannot disagree. The baseline is read
//! through its repository at each evaluation, so a baseline written since is seen.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use goodbones_campaigns::load::campaign_policy::{
    CAMPAIGNS_EXTENSION_ID, CampaignPolicy, campaigns_of,
};
use goodbones_campaigns::load::kind_refusals::kind_refusals_over;
use goodbones_campaigns::modules::ledgers::domain::services::campaign_evaluation::{
    Readers, SeenFiles,
};
use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::LedgeredHit;
use goodbones_campaigns::modules::ledgers::use_cases::evaluate_campaigns::evaluate_campaigns_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::explain_campaign::explain_campaign_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::report_campaigns::report_campaigns_use_case;
use goodbones_campaigns::modules::phases::domain::campaign_state::CampaignEvaluation;
use goodbones_campaigns::modules::sectors::domain::sectors::Project;
use goodbones_campaigns::presentation::campaign_explanation::render_campaign_explanation;
use goodbones_cargo::{CargoExtension, cargo_of, evaluate_manifests_use_case};
use goodbones_core::infrastructure::walk::list_workspace_projects;
use goodbones_core::infrastructure::{
    FileSystemLive, is_never_walked, list_readable_entries, list_readable_source_files,
    list_readable_unreached_files, standing_of, still_holds, walks_source_file,
    walks_unreached_file,
};
use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::facts::{Binding, BindingKind, MemberSubject, Pulled, SourceFacts};
use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::kernel::manifest_path::{ManifestLocator, Segment};
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::Value;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::kernel::walked::{Entry, Standing, WalkError};
use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;
use goodbones_core::modules::manifest::domain::file_names::MANIFEST_FILENAMES;
use goodbones_core::modules::policy::domain::check::{CampaignsInput, CheckOutcome, ReportInput};
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::evaluate::imports::{
    SelectedImportRule, evaluate_resolved_edge,
};
use goodbones_core::modules::policy::domain::exports::covers;
use goodbones_core::modules::policy::domain::extract::shown;
use goodbones_core::modules::policy::domain::findings::Findings;
use goodbones_core::modules::policy::domain::imports::rules_selecting;
use goodbones_core::modules::policy::domain::members::{
    Said, member_rules_selecting, reported_names, reports_site,
};
use goodbones_core::modules::policy::domain::report::{ReportedViolation, manifest_identity};
use goodbones_core::modules::policy::domain::structure::CompiledStructure;
use goodbones_core::modules::policy::domain::surface::{
    TopLevel, reports, surface_rules_selecting,
};
use goodbones_core::modules::policy::load::{
    KindRefusal, LoadPolicyFileInput, LoadedPolicy, PolicyExtension,
};
use goodbones_core::modules::policy::use_cases::check_report::check_report_use_case;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_entries::evaluate_entries_use_case;
use goodbones_core::modules::policy::use_cases::evaluate_tree::{
    FactsSource, evaluate_tree_through,
};
use goodbones_core::modules::policy::use_cases::explain_file::Whereabouts;
use goodbones_core::modules::policy::use_cases::load_policy_file::{
    load_policy_file_use_case, manifest_path_of,
};
use goodbones_core::ports::syntax_matcher::Position as SyntaxPosition;
use goodbones_core::ports::{
    ExportFix, FactExtractor, FileSystem, Language, ModuleResolver, ReadError,
};
use goodbones_js::bounds::CALL_TIMEOUT;
use lsp_types::{Position, Range, TextEdit};
use sha2::{Digest, Sha256};

use crate::campaigns::{Apart, CAMPAIGNS, Split, said_of};
use crate::cargo::spots as cargo_spots;
use crate::composition::Composition;
use crate::ledgers::{Contents, Ledgers};
use crate::programs::{Program, Programs};
use crate::ratchets::{Place, ratchets_of};
use crate::rules::{ManifestSite, RuleIndex, site_of};
use crate::rust_pack::{is_rust, is_rust_input};
use crate::sites::{SiteBinding, SiteEdge, Sites, Span, parses, sites_of};
use crate::text::{LineIndex, is_or_holds};

/// What the editor configured, or the environment pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The roots to walk, as `check` takes them; `packages` when none is named, as `check`.
    pub roots: Vec<String>,
    /// The manifest, named rather than discovered (`ARCHITECTURE_CONFIG`).
    pub config: Option<String>,
    /// The clock, pinned (`ARCHITECTURE_NOW`).
    pub now: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            roots: vec!["packages".to_owned()],
            config: None,
            now: None,
        }
    }
}

/// How much a finding matters: an error is what `check` fails on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Severity {
    #[default]
    Error,
    Warning,
    Information,
}

/// One thing to show in a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Finding {
    pub range: Range,
    pub severity: Severity,
    /// The rule's name, or `unresolved`, or `manifest`.
    pub code: String,
    pub message: String,
    /// Where the manifest states the rule.
    pub rule_site: Option<ManifestSite>,
    /// The violation's fingerprint; none for what is not a violation.
    pub fingerprint: Option<String>,
    /// A campaign's hit its ledger already carries: work still owed, which `check` passes.
    pub ledgered: bool,
    /// The unresolved specifier, for an unresolved edge.
    pub specifier: Option<String>,
    /// What a stale baseline entry or a limit is keyed by (`ratchets.rs`).
    pub ratchet: Option<String>,
    /// The fix the rule's language carries out, when it applies here.
    pub fix: Option<TextEdit>,
}

/// The code an unresolved edge is reported under.
pub(crate) const UNRESOLVED: &str = "unresolved";
/// The code a manifest that does not load is reported under.
pub(crate) const MANIFEST: &str = "manifest";

struct Cached {
    /// Of the text the facts were read from.
    digest: Vec<u8>,
    facts: Rc<SourceFacts>,
    /// That text, which a campaign reads beside the facts.
    text: Rc<str>,
    /// The facts have the strings of the file: those of a policy that asks for them are of no use to
    /// one that does not, nor the other way round.
    with_literals: bool,
    /// The open document does not parse as it stands, and these are the last facts that did.
    kept: bool,
    /// The pack could not parse it, and there were no earlier facts to keep.
    unparsed: bool,
    /// The pack refused a part of it that may be source, or none.
    unsure: bool,
}

/// The facts this host holds, as the core's whole-tree pass takes them. A file that could not be
/// read was cached with no facts, as an empty one, so the pass never fails on a read:
/// a file deleted under the editor is a moment, not a policy failure.
struct Held<'c, 'a>(&'c Workspace<'a>);

impl FactsSource for Held<'_, '_> {
    fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
        match self.0.cache.get(file) {
            Some(one) => Rc::clone(&one.facts),
            None => self.0.typed(file).facts,
        }
    }

    fn text_of(&self, file: &str) -> Rc<str> {
        self.0.as_it_stands(file)
    }

    fn is_unparsed(&self, file: &str) -> bool {
        match self.0.cache.get(file) {
            Some(one) => one.unparsed,
            None => self.0.typed(file).unparsed,
        }
    }

    fn is_unsure(&self, file: &str) -> bool {
        self.0.cache.get(file).is_some_and(|one| one.unsure)
    }

    fn failure(&self) -> Option<String> {
        None
    }
}

/// The tree as the pass sees it, which keeps the paths it is asked for: those that a file owes, and
/// that no walk need take in.
struct Asked<'f> {
    tree: &'f dyn FileSystem,
    paths: RefCell<HashSet<String>>,
}

impl FileSystem for Asked<'_> {
    fn exists(&self, path: &str) -> bool {
        self.paths.borrow_mut().insert(path.to_owned());
        self.tree.exists(path)
    }

    fn is_file(&self, path: &str) -> bool {
        self.paths.borrow_mut().insert(path.to_owned());
        self.tree.is_file(path)
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        self.tree.read_text(path)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        self.tree.list(dir)
    }

    fn is_link(&self, path: &str) -> bool {
        self.tree.is_link(path)
    }

    fn real_path(&self, path: &str) -> String {
        self.tree.real_path(path)
    }
}

struct Loaded<'a> {
    policy: LoadedPolicy<'a>,
    config_path: String,
    campaigns: Option<Split>,
}

/// A policy with the manifest it was read from, and what that carried.
struct Stood<'a> {
    loaded: Loaded<'a>,
    manifest: ManifestState,
    load_findings: Vec<(String, Finding)>,
}

/// What a campaign that asks other programs was last judged by. It is judged again when any of it
/// is another, and when a function it asks had yet to answer: nothing typed moves it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Basis {
    /// How often a policy was put in force or a report file was read.
    reads: u64,
    /// How often a source moved on the disk, for a campaign that runs no command. One that does
    /// is about the sources its command read.
    disk: u64,
    /// Which answer each of its commands had given.
    serials: Vec<u64>,
}

/// What a campaign judged on its own was found to hold.
struct Judged {
    /// `None` while one of its commands has yet to answer, and where it asks none.
    basis: Option<Basis>,
    /// A function had yet to answer: these are what it held before.
    waits: bool,
    findings: Vec<(String, Finding)>,
}

/// How the notice of a campaign that waits for an answer starts.
const AWAITED: &str = "This campaign is judged once";

/// Why nothing more is run.
const CROWDED: &str = "as many functions as may be ran out of time and cannot be interrupted, and no other is started until one ends.";

/// Which text of a file that the walk does not take in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Beyond {
    Typed,
    Saved,
}

/// One file as a campaign reads it.
#[derive(Clone, Default)]
struct Reading {
    /// What the facts are of.
    text: Rc<str>,
    /// The text as it stands, where the facts are kept from an earlier one.
    as_is: Option<Rc<str>>,
    facts: Rc<SourceFacts>,
    unparsed: bool,
    unsure: bool,
}

/// The manifest as last read: where it is, the files it spans, and where each rule is stated.
#[derive(Default)]
struct ManifestState {
    config_path: Option<String>,
    files: Vec<String>,
    texts: HashMap<String, String>,
    locate: Option<ManifestLocator>,
    rules: RuleIndex,
    /// The manifest, or a file it includes, did not read: which files it spans is not known, so
    /// any manifest-like file may be the one that fixes it.
    unread: bool,
    /// Where the campaigns' ledgers are, when the manifest states a campaign: where they last
    /// were while it does not read.
    ledgers: Option<Ledgers>,
}

pub(crate) struct Workspace<'a> {
    repo_root: String,
    composition: Composition<'a>,
    settings: Settings,
    clock: fn() -> f64,
    /// Open documents' text, by repo-relative path: it wins over the disk.
    open: HashMap<String, String>,
    cache: HashMap<String, Cached>,
    /// The last text of an open document that had facts, where those facts were forgotten: the
    /// document may not parse as it stands, and the disk's text need not be what it last said.
    last_texts: HashMap<String, Rc<str>>,
    stale: HashSet<String>,
    /// A Rust source or a `Cargo.toml` moved since the workspace index was read.
    rust_moved: bool,
    files: Vec<String>,
    /// The files a campaign may see: the walk's, and those of an extension only a campaign's
    /// scope names.
    seen: Vec<String>,
    /// The files under the roots of the packs the policy does not reach, where a node states a rule
    /// that one could be under.
    unreached: Vec<String>,
    /// What the strict folders judge, a file of any ending.
    held: Vec<Entry>,
    /// The folders that walk listed, whose `.gitignore` it asked.
    entered: HashSet<String>,
    /// What the last walk could not read.
    walk_errors: Vec<WalkError>,
    /// The name, less what follows its first dot, every import in the tree ends in.
    mentioned: HashSet<String>,
    /// What the tree imports that the walk does not take in, repo-relative.
    beyond: HashSet<String>,
    /// What a file of the tree owes and the walk does not take in, there or not.
    owed: HashSet<String>,
    /// The files whose text some rule has read and that the walk does not take in. One stays, since a
    /// campaign that is not judged again asks for nothing: it costs an evaluation where it changes.
    texts_beyond: RefCell<BTreeSet<String>>,
    /// Those of them that a pack reads, as typed and as saved, and with their strings or without: a rule
    /// may ask for the names in one.
    read_beyond: RefCell<HashMap<(String, Beyond, bool), Reading>>,
    /// An import by a bare name resolves to nothing: a build could be what is missing.
    bare_unresolved: bool,
    manifest: ManifestState,
    loaded: Option<Loaded<'a>>,
    /// The last policy that loaded, while the manifest as it is now does not.
    stood: Option<Stood<'a>>,
    /// The policy as the manifest states it now waits for the JavaScript it names; what was
    /// loaded before it stands meanwhile.
    load_waits: bool,
    /// What the manifest itself carries: a load failure, a root that does not read.
    load_findings: Vec<(String, Finding)>,
    /// What the ledgers last held; none before they were first looked at.
    ledgers: Option<Contents>,
    /// How often a policy was put in force or a report file was read again.
    reads: u64,
    /// How often a source moved on the disk.
    disk: u64,
    /// The campaigns judged on their own, by id. What one was found to hold stands
    /// until it is judged again.
    judged: BTreeMap<String, Judged>,
    /// By absolute path.
    findings: BTreeMap<String, Vec<Finding>>,
}

fn digest_of(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

impl<'a> Workspace<'a> {
    pub(crate) fn new(
        repo_root: String,
        composition: Composition<'a>,
        settings: Settings,
        clock: fn() -> f64,
    ) -> Self {
        Self {
            repo_root,
            composition,
            settings,
            clock,
            open: HashMap::new(),
            cache: HashMap::new(),
            last_texts: HashMap::new(),
            stale: HashSet::new(),
            rust_moved: false,
            files: Vec::new(),
            seen: Vec::new(),
            unreached: Vec::new(),
            held: Vec::new(),
            entered: HashSet::new(),
            walk_errors: Vec::new(),
            mentioned: HashSet::new(),
            beyond: HashSet::new(),
            owed: HashSet::new(),
            texts_beyond: RefCell::default(),
            read_beyond: RefCell::default(),
            bare_unresolved: false,
            manifest: ManifestState::default(),
            loaded: None,
            stood: None,
            load_waits: false,
            load_findings: Vec::new(),
            ledgers: None,
            reads: 0,
            disk: 0,
            judged: BTreeMap::new(),
            findings: BTreeMap::new(),
        }
    }

    /// A path as the engine names it: repo-relative, forward slashes.
    pub(crate) fn relative(&self, absolute: &str) -> String {
        paths::relative(&self.repo_root, absolute)
    }

    pub(crate) fn absolute(&self, relative: &str) -> String {
        paths::resolve(&self.repo_root, relative)
    }

    /// Whether a change to a file, by absolute path, reloads the policy: a file the manifest
    /// spans, a folder holding one, or, while the manifest does not read, any file that could be
    /// one.
    pub(crate) fn reloads_on(&self, absolute: &str) -> bool {
        self.manifest
            .files
            .iter()
            .any(|one| is_or_holds(absolute, one))
            || (self.manifest.unread
                && is_manifest_file(absolute)
                && !absolute.split('/').any(|one| one == "node_modules"))
    }

    /// Whether a path is a module the policy runs, one such a module imports, or a folder holding
    /// them. Where no policy stands, or one waits to be loaded, it may be any: the one that is
    /// missing, or is being imported right now, is not known.
    pub(crate) fn is_module(&self, absolute: &str) -> bool {
        let modules = self.modules();
        let is_one = |path: &str| modules.iter().any(|one| is_or_holds(path, one));
        let may_be = is_script(absolute) || absolute.ends_with(".json");
        // It may be changed by a name the policy does not reach it by.
        is_one(absolute)
            || (may_be && !modules.is_empty() && is_one(&real_path_of(absolute)))
            || ((self.loaded.is_none() || self.load_waits)
                && may_be
                && !absolute.split('/').any(|one| one == "node_modules"))
    }

    /// The files the policy's JavaScript was loaded from, absolute.
    pub(crate) fn modules(&self) -> Vec<String> {
        self.composition.campaigns.scripts.modules()
    }

    /// Whether the last walk took a file in.
    pub(crate) fn is_walked(&self, relative: &str) -> bool {
        self.seen.iter().any(|one| one == relative)
    }

    /// Whether a rule reads the text of a file that the walk does not take in.
    pub(crate) fn is_read_beyond(&self, relative: &str) -> bool {
        self.texts_beyond.borrow().contains(relative)
    }

    /// The globs of the files whose text a rule reads beyond the walk: by their endings, or by the
    /// name of one that has none.
    pub(crate) fn globs_beyond(&self) -> BTreeSet<String> {
        let texts = self.texts_beyond.borrow();
        let globs = texts.iter().map(|file| match paths::extname(file) {
            ending if ending.is_empty() => format!("**/{}", paths::basename(file)),
            ending => format!("**/*{ending}"),
        });
        globs.collect()
    }

    /// Whether a file or folder the walk does not take in, appearing or going, could move a
    /// diagnostic: it holds walked files, a file owes it, it is in the way of what the walk could not read, or an
    /// import could resolve to it.
    pub(crate) fn matters(&self, relative: &str, created: bool) -> bool {
        let is_in = |name: &str| relative.split('/').any(|one| one == name);
        if is_in(".git") {
            return false;
        }
        if is_in("node_modules") {
            return self.moves_a_store(relative, created);
        }
        let absolute = self.absolute(relative);
        if self.is_unreached(relative)
            || self.is_held(relative)
            || self.owed.iter().any(|one| is_or_holds(relative, one))
        {
            return true;
        }
        if self
            .walk_errors
            .iter()
            .any(|error| is_or_holds(&absolute, &error.path) || is_or_holds(&error.path, &absolute))
            || self.mentions(relative)
            || (!created && self.composition.rust.holds_a_crate(relative))
        {
            return true;
        }
        if created {
            // A folder moved in whole may be all a client says of the files in it.
            return if is_folder(&absolute) {
                !self.is_output(relative)
            } else {
                self.bare_unresolved && !self.is_cargo_output(relative)
            };
        }
        self.seen
            .iter()
            .chain(&self.beyond)
            .any(|file| is_or_holds(relative, file))
    }

    fn mentions(&self, relative: &str) -> bool {
        let mut names = relative.rsplit('/');
        let stem = stem_of(names.next().unwrap_or(""));
        self.mentioned.contains(stem)
            || (stem == "index"
                && (self.mentioned.contains("")
                    || names
                        .next()
                        .is_some_and(|folder| self.mentioned.contains(stem_of(folder)))))
    }

    /// What the last evaluation found, by absolute path.
    pub(crate) fn findings(&self) -> &BTreeMap<String, Vec<Finding>> {
        &self.findings
    }

    /// The text of a repo-relative file: the open document's, else the disk's.
    pub(crate) fn text_of(&self, relative: &str) -> Option<String> {
        if let Some(open) = self.open.get(relative) {
            return Some(open.clone());
        }
        std::fs::read(self.absolute(relative))
            .ok()
            .map(|bytes| decode_text(&bytes))
    }

    /// The text of a manifest file, absolute, as it was read at load.
    pub(crate) fn manifest_text(&self, absolute: &str) -> Option<&str> {
        self.manifest.texts.get(absolute).map(String::as_str)
    }

    pub(crate) fn policy(&self) -> Option<&LoadedPolicy<'a>> {
        self.loaded.as_ref().map(|loaded| &loaded.policy)
    }

    /// Where the manifest states a rule.
    pub(crate) fn rule_site(&self, rule: &str) -> Option<ManifestSite> {
        let config_path = self.manifest.config_path.as_deref()?;
        let path = self.manifest.rules.path_of(rule)?;
        site_of(self.manifest.locate.as_ref(), config_path, &path)
    }

    /// Where the manifest states the entry a violation came of: more than one may share an `id`.
    fn violation_site(&self, violation: &ReportedViolation) -> Option<ManifestSite> {
        let whole = whole_of(violation);
        let places = self.policy().map(|policy| policy.places_of(&whole));
        let first = places.and_then(|all| all.first().copied());
        self.rule_site(first.unwrap_or(&violation.rule_name))
    }

    /// Where each fact of a file was written, its strings where some rule asks for them.
    pub(crate) fn sites(&self, relative: &str, text: &str) -> Sites {
        let with_literals = self.policy().is_some_and(|one| one.reads_literals);
        sites_of(self.composition.site_readers, relative, text, with_literals)
    }

    pub(crate) fn open(&mut self, relative: String, text: String) {
        // The index of a Rust workspace keeps the last text of a document that parsed, as the
        // facts do: a module that does not parse declares none of the modules beneath it.
        if is_rust_input(&relative) && parses(self.composition.site_readers, &relative, &text) {
            self.composition.overlay.open(&relative, &text);
        }
        self.touched(&relative);
        self.open.insert(relative, text);
    }

    pub(crate) fn close(&mut self, relative: &str) {
        self.open.remove(relative);
        self.last_texts.remove(relative);
        self.composition.overlay.close(relative);
        // The facts that were kept for it go too, whether anything reads it before it is opened again.
        let kept = self.read_beyond.get_mut();
        for with_strings in [true, false] {
            kept.remove(&(relative.to_owned(), Beyond::Typed, with_strings));
        }
        self.touched(relative);
    }

    /// A file's text may have moved.
    pub(crate) fn touched(&mut self, relative: &str) {
        self.stale.insert(relative.to_owned());
        self.rust_moved |= is_rust_input(relative);
    }

    /// Whether a file the walk may not take in can still move the workspace index: a source
    /// outside the roots, or a `Cargo.toml`.
    pub(crate) fn is_indexed(&self, relative: &str) -> bool {
        self.composition.rust.is_asked() && is_rust_input(relative) && !self.is_set_aside(relative)
    }

    /// Whether a folder that appeared may hold a crate where the walk never looks (`crates/build`,
    /// moved in whole): only the workspace's index can say.
    pub(crate) fn may_hold_crates(&self, relative: &str) -> bool {
        self.composition.rust.is_asked()
            && is_never_walked(relative)
            && !self.is_set_aside(relative)
            && is_folder(&self.absolute(relative))
    }

    /// The index of the Rust workspace is to be read again.
    pub(crate) fn index_moved(&mut self) {
        self.rust_moved = true;
    }

    /// Whether no crate of this repository is written at a path: a package store, the VCS, or
    /// what a Cargo build wrote. A folder the walk passes over by its name can hold one.
    fn is_set_aside(&self, relative: &str) -> bool {
        relative
            .split('/')
            .any(|one| one == "node_modules" || one == ".git")
            || self.is_cargo_output(relative)
    }

    /// Whether a path is where no one writes by hand: a folder the walk never enters, or, beside a
    /// Cargo workspace, the `target` that every build fills with files.
    fn is_output(&self, relative: &str) -> bool {
        is_never_walked(relative) || self.is_cargo_output(relative)
    }

    fn is_cargo_output(&self, relative: &str) -> bool {
        self.composition.rust.is_build_output(relative)
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded.is_some()
    }

    /// A file moved on the disk, where a campaign that reads a report file may read it.
    pub(crate) fn disk_moved(&mut self) {
        self.disk += 1;
    }

    /// Whether a path is a ledger, a sector's record or a plan, or a folder holding them.
    pub(crate) fn is_ledger(&self, absolute: &str) -> bool {
        self.manifest
            .ledgers
            .as_ref()
            .is_some_and(|one| one.concern(absolute))
    }

    /// The manifest says where the ledgers are. Other ones are not a change to those there were.
    fn ledgers_at(&mut self, ledgers: Option<Ledgers>) {
        if self.ledgers.is_none() || ledgers != self.manifest.ledgers {
            self.ledgers = Some(ledgers.as_ref().map_or_default(Ledgers::read));
        }
        self.manifest.ledgers = ledgers;
    }

    /// Reads the ledgers again; `true` when they hold something else than the last time.
    pub(crate) fn read_ledgers(&mut self) -> bool {
        let ledgers = self.manifest.ledgers.as_ref();
        let now = ledgers.map_or_default(Ledgers::read);
        let before = self.ledgers.replace(now);
        let moved = before.is_some_and(|before| Some(&before) != self.ledgers.as_ref());
        if moved {
            let programs = &self.composition.campaigns.programs;
            programs.jobs.borrow_mut().ledger_moved();
        }
        moved
    }

    /// Whether a path is a report an earlier step writes and a campaign reads, or a folder
    /// holding one.
    pub(crate) fn is_report(&self, absolute: &str) -> bool {
        let reports = self.report_files();
        let is_one = |path: &str, report: &str| is_or_holds(path, report);
        !reports.is_empty()
            && (reports.iter().any(|one| is_one(absolute, one)) || {
                // The client may name either by a link, above all outside the repository.
                let real = real_path_of(absolute);
                reports.iter().any(|one| is_one(&real, &real_path_of(one)))
            })
    }

    /// Whether a campaign could ask about a file no family reads: whether it is there, or which
    /// project it makes of its folder.
    pub(crate) fn campaigns_ask(&self, relative: &str, moved: bool) -> bool {
        self.campaigns().is_some()
            && !self.is_output(relative)
            && (moved || paths::basename(relative) == "project.json")
    }

    fn campaigns(&self) -> Option<&Split> {
        self.loaded.as_ref().and_then(|one| one.campaigns.as_ref())
    }

    /// The report files the campaigns read, absolute.
    pub(crate) fn report_files(&self) -> Vec<String> {
        self.campaigns().map_or_else(Vec::new, |split| {
            let files = split.asked.files().iter();
            files.map(|file| self.absolute(file)).collect()
        })
    }

    /// The globs of the sources a campaign reads that no pack does.
    pub(crate) fn campaign_globs(&self) -> Vec<String> {
        let Some(split) = self.campaigns() else {
            return Vec::new();
        };
        let mut globs: Vec<String> = split
            .judged()
            .flat_map(CampaignPolicy::widened_extensions)
            .map(|extension| format!("**/*{extension}"))
            .collect();
        globs.sort();
        globs.dedup();
        globs
    }

    /// A report file was written again.
    pub(crate) fn reported(&mut self) {
        self.reads += 1;
    }

    /// A document was saved: what the campaigns' programs said is out of date, whether or not a
    /// policy stands to ask them. `true` when a campaign could be judged otherwise now.
    pub(crate) fn saved(&mut self) -> bool {
        self.composition
            .campaigns
            .programs
            .jobs
            .borrow_mut()
            .saved();
        self.disk += 1;
        self.composition.campaigns.scripts.saved();
        self.campaigns()
            .is_some_and(|split| split.apart.iter().any(Apart::reads_what_is_saved))
    }

    /// A file may have changed on the disk.
    pub(crate) fn changed(&self, relative: &str) {
        let scripts = &self.composition.campaigns.scripts;
        scripts.changed(relative, || self.disk_text(relative));
    }

    pub(crate) fn programs(&self) -> Rc<Programs> {
        Rc::clone(&self.composition.campaigns.programs)
    }

    /// The commands the policy names; `None` while there is no policy to say.
    pub(crate) fn commands(&self) -> Option<Vec<Program>> {
        self.loaded.as_ref()?;
        let asked = self
            .campaigns()
            .map(|split| split.asked.commands().to_vec());
        Some(asked.unwrap_or_default())
    }

    /// Reads the manifest, loads the policy, and walks the roots again. Every file's text is
    /// read again, and its facts too when the manifest moved: a scope's language may have changed.
    pub(crate) fn load(&mut self) {
        self.stale.extend(self.cache.keys().cloned());
        self.composition.overlay.refresh();
        self.refresh_index();
        // Before the policy reads them: what moves after this is heard of, and another change.
        self.read_ledgers();
        // A load that waits goes on from where it is. Only a module or the manifest moving
        // starts its imports again, or one slow enough would never end.
        let afresh = self.loaded.is_none() && !self.load_waits;
        let scripts = &self.composition.campaigns.scripts;
        scripts.begin(afresh, self.load_waits);
        self.load_policy();
    }

    /// Forgets the facts of some files, and keeps what each open one last said.
    fn forget(&mut self, which: impl Fn(&str) -> bool) {
        self.read_beyond
            .borrow_mut()
            .retain(|(file, ..), _| !which(file));
        let open = &self.open;
        let last_texts = &mut self.last_texts;
        self.cache.retain(|file, cached| {
            let goes = which(file);
            if goes && open.contains_key(file) {
                last_texts.insert(file.clone(), Rc::clone(&cached.text));
            }
            !goes
        });
    }

    /// Reads the Rust workspace's index again; `true` when it moved, and every Rust file's facts
    /// with it.
    fn refresh_index(&mut self) -> bool {
        self.rust_moved = false;
        let moved = self.composition.rust.is_asked() && self.composition.rust.refresh();
        if moved {
            self.forget(is_rust);
        }
        moved
    }

    /// Nothing was read: no manifest, or two, is said where one is or would be; one that does
    /// not parse is said on itself.
    fn unread_manifest(&mut self, file_system: &FileSystemLive, refused: Option<LoadError>) {
        let config_path = match manifest_path_of(
            file_system,
            &self.repo_root,
            self.settings.config.as_deref(),
        ) {
            Ok(config_path) => config_path,
            Err(invalid) => {
                self.unplaced_manifest(&message_of(&LoadError::from(invalid)));
                return;
            }
        };
        self.manifest.config_path = Some(config_path.clone());
        self.manifest.files = vec![config_path.clone()];
        self.manifest.unread = true;
        if let Some(error) = refused {
            // An included file that does not parse is named by the error: it is shown there.
            let origin = origin_of(&error, &config_path);
            if origin != config_path {
                self.manifest.files.push(origin.clone());
            }
            self.remember_texts();
            self.refused(&message_of(&error), &origin);
        }
    }

    fn load_policy(&mut self) {
        self.composition.rust.loading();
        let file_system = FileSystemLive::new(&self.repo_root);
        let scripts = Rc::clone(&self.composition.campaigns.scripts);
        let campaigns = self.composition.campaigns.extension();
        let extensions: [&dyn PolicyExtension; 2] = [&campaigns, &CargoExtension];
        // The `fn` modules are imported once the manifest is read and before it is decoded, as
        // `check` imports them.
        let import = |config_path: &str, files: &[String], manifest: &Value| {
            scripts.load(config_path, files, manifest)
        };
        let input = LoadPolicyFileInput {
            repo_root: &self.repo_root,
            config: self.settings.config.as_deref(),
            languages: self.composition.languages,
            file_system: &file_system,
            modules: Some(scripts.as_ref()),
            extensions: &extensions,
            uninstalled: &[],
            screen: Some(&import),
            pinned_now: self.settings.now.as_deref(),
            clock: (self.clock)(),
        };
        let heard = scripts.hearing_load(|| load_policy_file_use_case(&input));
        self.load_waits = heard.waits;
        if heard.waits {
            self.say_it_waits();
            return;
        }
        let (loaded, read) = match heard.made {
            Ok(file) => (Ok((file.policy, file.config_path)), Some(file.read)),
            Err(refused) => (Err(refused.error), refused.read.map(|read| *read)),
        };
        let load_findings = std::mem::take(&mut self.load_findings);
        let manifest = std::mem::take(&mut self.manifest);
        let before = manifest.texts.clone();
        self.manifest.ledgers.clone_from(&manifest.ledgers);
        if let Some(loaded) = self.loaded.take() {
            self.stood = Some(Stood {
                loaded,
                manifest,
                load_findings,
            });
        }

        let Some(read) = read else {
            self.unread_manifest(&file_system, loaded.err());
            return;
        };

        let config_path = read.config_path.clone();
        self.manifest.config_path = Some(config_path.clone());
        self.manifest.files = read
            .files
            .iter()
            .map(|file| paths::resolve(&paths::dirname(&config_path), file))
            .collect();
        self.manifest.rules = RuleIndex::of(&read.manifest);
        self.manifest.locate.clone_from(&read.locate);
        self.remember_texts();
        // A module's value can move with no file the manifest spans moving.
        if before != self.manifest.texts || is_script(&config_path) {
            self.forget(|_| true);
        }

        self.ledgers_at(Ledgers::of(&read.manifest, &self.repo_root));

        match loaded {
            Ok((policy, config_path)) => {
                let cargo = cargo_of(&policy).map(|one| one.manifest.clone());
                if !self.composition.rust.holds_only(cargo.as_deref()) {
                    // An index the last policy named and this one does not: every fact and every
                    // resolver is made again without it. The pack has read nothing yet then, so
                    // the load this starts does not come here.
                    self.forget(is_rust);
                    drop(policy);
                    self.load_policy();
                    return;
                }
                if let Some(baseline) = policy.config.baseline.as_deref() {
                    self.manifest.files.push(self.absolute(baseline));
                }
                let campaigns = policy
                    .extensions
                    .iter()
                    .find(|(id, _)| id == CAMPAIGNS_EXTENSION_ID)
                    .and_then(|(_, value)| campaigns_of(value.as_ref()))
                    .filter(|family| !family.campaign_rules.is_empty())
                    .map(|family| Split::of(family, self.composition.campaigns.runs_commands));
                self.walk(
                    &policy.languages,
                    policy.walked_for_unread(),
                    &policy.structure,
                    campaigns.as_ref(),
                );
                // `check` fails on the first of these; the rest of the tree is evaluated here.
                for error in &self.walk_errors {
                    let finding = Finding {
                        range: Range::default(),
                        severity: Severity::Error,
                        code: "walk".to_owned(),
                        message: format!("The walk over the sources cannot read this: {error}"),
                        ..Finding::default()
                    };
                    self.load_findings.push((config_path.clone(), finding));
                }
                self.loaded = Some(Loaded {
                    policy,
                    config_path,
                    campaigns,
                });
                self.stood = None;
                // Counted as it is put in force, not as it is asked for: what is judged while it
                // waits for its JavaScript is judged by the one before.
                self.reads += 1;
            }
            Err(error) => {
                let origin = origin_of(&error, &config_path);
                self.refused(&message_of(&error), &origin);
            }
        }
    }

    /// The policy waits for its JavaScript. What stands says nothing of it; with nothing yet to
    /// stand, the manifest does.
    fn say_it_waits(&mut self) {
        if self.manifest.config_path.is_some() || !self.load_findings.is_empty() {
            return;
        }
        let file_system = FileSystemLive::new(&self.repo_root);
        let config = self.settings.config.as_deref();
        if let Ok(config_path) = manifest_path_of(&file_system, &self.repo_root, config) {
            let finding = Finding {
                severity: Severity::Information,
                code: MANIFEST.to_owned(),
                message: "The policy is loaded once the JavaScript it names has run.".to_owned(),
                ..Finding::default()
            };
            self.load_findings.push((config_path, finding));
        }
    }

    /// No manifest is found, or more than one: said on each there is, or on the first name that
    /// would be found.
    #[expect(
        clippy::disallowed_methods,
        reason = "the server handles files itself, until it has tiers (#225)"
    )]
    fn unplaced_manifest(&mut self, message: &str) {
        let candidates: Vec<String> = MANIFEST_FILENAMES
            .iter()
            .map(|name| self.absolute(name))
            .collect();
        let mut present: Vec<String> = candidates
            .iter()
            .filter(|file| Path::new(file).exists())
            .cloned()
            .collect();
        if present.is_empty() {
            present = candidates.into_iter().take(1).collect();
        }
        for file in present {
            let finding = Finding {
                range: Range::default(),
                severity: Severity::Error,
                code: MANIFEST.to_owned(),
                message: message.to_owned(),
                ..Finding::default()
            };
            self.load_findings.push((file, finding));
        }
    }

    fn remember_texts(&mut self) {
        self.manifest.texts = self
            .manifest
            .files
            .iter()
            .filter_map(|file| {
                std::fs::read(file)
                    .ok()
                    .map(|bytes| (file.clone(), decode_text(&bytes)))
            })
            .collect();
    }

    /// The source files under the roots, of the languages the policy's scopes reach, as `check`
    /// walks them, less what cannot be read; and those a campaign's scope widens the walk to.
    /// The files of the packs in `unreached` are kept beside them, and what the strict folders of
    /// `structure` hold.
    fn walk(
        &mut self,
        languages: &[&dyn Language],
        unreached: &[&dyn Language],
        structure: &CompiledStructure,
        campaigns: Option<&Split>,
    ) {
        let root = Path::new(&self.repo_root);
        self.unreached = if unreached.is_empty() {
            Vec::new()
        } else {
            list_readable_unreached_files(root, &self.settings.roots, unreached).files
        };
        let walked = list_readable_source_files(root, &self.settings.roots, languages, &[]);
        let widened: Vec<String> = campaigns
            .into_iter()
            .flat_map(Split::judged)
            .flat_map(CampaignPolicy::widened_extensions)
            .collect();
        self.seen = if widened.is_empty() {
            walked.files.clone()
        } else {
            list_readable_source_files(root, &self.settings.roots, languages, &widened).files
        };
        self.files = walked.files;
        self.walk_errors = walked.errors;
        let strict = structure.strict_folders();
        let is_refused = |folder: &str| structure.refuses_unentered(folder);
        let held = list_readable_entries(root, &self.settings.roots, &strict, &is_refused);
        self.held = held.entries.found;
        self.entered = held.entries.folders.into_iter().collect();
        for error in held.errors {
            if !self.walk_errors.contains(&error) {
                self.walk_errors.push(error);
            }
        }
        let files: HashSet<&String> = self.seen.iter().collect();
        self.cache.retain(|file, _| files.contains(file));
    }

    /// Whether a file, or a folder that held some, is what a pack the policy does not reach would
    /// read: it is named where a node states a rule over it.
    fn is_unreached(&self, relative: &str) -> bool {
        let languages = self
            .policy()
            .map_or(&[][..], LoadedPolicy::walked_for_unread);
        self.unreached.iter().any(|one| is_or_holds(relative, one))
            || (!languages.is_empty()
                && walks_unreached_file(
                    Path::new(&self.repo_root),
                    &self.settings.roots,
                    languages,
                    relative,
                ))
    }

    /// Whether a file, or a folder that held some, is what a strict folder judges.
    fn is_held(&self, relative: &str) -> bool {
        let Some(policy) = self.policy() else {
            return false;
        };
        let mut held = self.held.iter();
        held.any(|one| is_or_holds(relative, &one.path))
            || match self.whereabouts(relative).standing {
                Standing::Entry(one) => {
                    !one.unentered || policy.structure.refuses_unentered(&one.path)
                }
                Standing::Ignored | Standing::Outside => false,
            }
    }

    /// Whether a change in a package store makes it a finding of a strict folder, or ends it as one.
    /// What else is done in one that is known moves nothing.
    fn moves_a_store(&self, relative: &str, created: bool) -> bool {
        let is_in = |one: &&Entry| one.unentered && is_or_holds(&one.path, relative);
        match self.held.iter().find(is_in) {
            Some(known) => {
                let root = Path::new(&self.repo_root);
                !created && !still_holds(root, &self.settings.roots, &known.path)
            }
            None => created && self.is_held(relative),
        }
    }

    /// What `check` makes of a file.
    pub(crate) fn whereabouts(&self, relative: &str) -> Whereabouts {
        let strict = self
            .policy()
            .map_or_default(|policy| policy.structure.strict_folders());
        let root = Path::new(&self.repo_root);
        Whereabouts {
            standing: standing_of(root, &self.settings.roots, &strict, relative),
            is_source: self.files.iter().any(|one| one == relative),
        }
    }

    /// Whether the walk for strict folders asked the `.gitignore` at a path, or would have.
    pub(crate) fn asked_what_it_leaves_out(&self, relative: &str) -> bool {
        self.entered.contains(&paths::dirname(relative))
    }

    /// Whether the walk enters the folder a repo-relative file is in, or a root is below that one.
    pub(crate) fn walks_beside(&self, relative: &str) -> bool {
        let folder = paths::dirname(&self.absolute(relative));
        self.settings.roots.iter().any(|root| {
            let root = self.absolute(root);
            let below = |one: &str, other: &str| {
                let under = one.strip_prefix(other)?;
                (under.is_empty() || under.starts_with('/')).then(|| under.to_owned())
            };
            below(&root, &folder).is_some()
                || below(&folder, &root).is_some_and(|under| !is_never_walked(&under))
        })
    }

    /// Whether the walk takes in a repo-relative file, by its path.
    pub(crate) fn would_walk(&self, relative: &str) -> bool {
        let widened: Vec<String> = self
            .campaigns()
            .into_iter()
            .flat_map(Split::judged)
            .flat_map(CampaignPolicy::widened_extensions)
            .collect();
        let languages = self
            .policy()
            .map_or(self.composition.languages, |policy| &policy.languages);
        walks_source_file(
            Path::new(&self.repo_root),
            &self.settings.roots,
            languages,
            &widened,
            relative,
        )
    }

    fn manifest_finding(
        &self,
        site: Option<ManifestSite>,
        config_path: &str,
        mut finding: Finding,
    ) -> (String, Finding) {
        let Some(site) = site else {
            return (config_path.to_owned(), finding);
        };
        let position = self
            .manifest_text(&site.file)
            .map_or_default(|text| LineIndex::new(text).at_line_column(site.line, site.column));
        finding.range = Range::new(position, position);
        (site.file, finding)
    }

    /// A manifest the policy cannot be loaded from, or a tree the policy refuses: each place the
    /// message names, or each rule it lists, or the manifest's first line.
    /// `origin` is the file the error is about: a position naming its basename is in it.
    fn refused(&mut self, message: &str, origin: &str) {
        let found = self.refusal_findings(message, origin);
        self.load_findings.extend(found);
    }

    fn refusal_findings(&self, message: &str, origin: &str) -> Vec<(String, Finding)> {
        let Some(config_path) = self.manifest.config_path.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let error = |range: Range, code: &str, message: &str, rule_site| Finding {
            range,
            severity: Severity::Error,
            code: code.to_owned(),
            message: message.to_owned(),
            rule_site,
            ..Finding::default()
        };

        let positioned = positions_in(message);
        if !positioned.is_empty() {
            let several = positioned.len() > 1;
            for (file, line, column, said) in positioned {
                // A file that does not parse names itself by its basename; a decode error names an
                // included file relative to the manifest, and the manifest by its basename.
                let file = if file == paths::basename(origin) {
                    origin.to_owned()
                } else if file == paths::basename(&config_path) {
                    config_path.clone()
                } else {
                    paths::resolve(&paths::dirname(&config_path), &file)
                };
                let site = ManifestSite { file, line, column };
                let text = if several { said } else { message.to_owned() };
                out.push(self.manifest_finding(
                    Some(site),
                    &config_path,
                    error(Range::default(), MANIFEST, &text, None),
                ));
            }
            return out;
        }

        let named: Vec<String> = rules_listed_in(message)
            .into_iter()
            .filter(|rule| self.manifest.rules.knows(rule))
            .collect();
        if !named.is_empty() {
            for rule in named {
                let site = self.rule_site(&rule);
                out.push(self.manifest_finding(
                    site.clone(),
                    &config_path,
                    error(Range::default(), &rule, message, site),
                ));
            }
            return out;
        }
        out.push(self.manifest_finding(
            None,
            &config_path,
            error(Range::default(), MANIFEST, message, None),
        ));
        out
    }

    fn disk_text(&self, relative: &str) -> Option<String> {
        std::fs::read(self.absolute(relative))
            .ok()
            .map(|bytes| decode_text(&bytes))
    }

    fn ensure_facts(&mut self) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let extractor = loaded.policy.extractor();
        let with_literals = loaded.policy.reads_literals;
        for file in &self.seen {
            let held = self.cache.get(file);
            if held.is_some_and(|one| one.with_literals == with_literals)
                && !self.stale.contains(file)
            {
                continue;
            }
            let open = self.open.get(file);
            // A file that cannot be read contributes no facts, as an empty one.
            let text = open
                .cloned()
                .or_else(|| self.disk_text(file))
                .unwrap_or_default();
            let digest = digest_of(&text);
            if let Some(cached) = self.cache.get_mut(file)
                && cached.digest == digest
                && cached.with_literals == with_literals
            {
                cached.kept = false;
                continue;
            }
            if open.is_some()
                && !parses(self.composition.site_readers, file, &text)
                && let Some(last) = self.last_parsed(file, &extractor, with_literals)
            {
                self.cache.insert(file.clone(), last);
                continue;
            }
            let read = extractor.read(file, &text);
            self.cache.insert(
                file.clone(),
                Cached {
                    digest,
                    facts: Rc::new(read.facts),
                    text: text.into(),
                    with_literals,
                    kept: false,
                    unparsed: read.unparsed,
                    unsure: read.unsure,
                },
            );
        }
        self.stale.clear();
        self.mentioned = self
            .cache
            .values()
            .flat_map(|one| &one.facts.specifiers)
            .map(|specifier| {
                let path = specifier.split('?').next().unwrap_or("");
                let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                stem_of(name).to_owned()
            })
            .collect();
    }

    /// The last facts an open file had, with the text they were read from: what it keeps while
    /// it is typed in and does not parse, so that the files it imports are not orphans meanwhile.
    fn last_parsed(
        &self,
        file: &str,
        extractor: &dyn FactExtractor,
        with_literals: bool,
    ) -> Option<Cached> {
        let readers = self.composition.site_readers;
        let held = self.cache.get(file);
        if let Some(cached) = held.filter(|one| one.with_literals == with_literals) {
            return parses(readers, file, &cached.text).then(|| Cached {
                digest: cached.digest.clone(),
                facts: Rc::clone(&cached.facts),
                text: Rc::clone(&cached.text),
                with_literals,
                kept: true,
                unparsed: false,
                unsure: cached.unsure,
            });
        }
        let last = held.map(|one| &one.text);
        let text = match last.or_else(|| self.last_texts.get(file)) {
            Some(last) if parses(readers, file, last) => last.to_string(),
            _ => self.disk_text(file)?,
        };
        parses(readers, file, &text).then(|| {
            let read = extractor.read(file, &text);
            Cached {
                digest: digest_of(&text),
                facts: Rc::new(read.facts),
                text: text.into(),
                with_literals,
                kept: true,
                unparsed: false,
                unsure: read.unsure,
            }
        })
    }

    /// Evaluates the tree and places what it finds.
    pub(crate) fn evaluate(&mut self) {
        self.composition.overlay.refresh();
        let scripts = Rc::clone(&self.composition.campaigns.scripts);
        scripts.patient();
        // The resolvers hold the index as it was: where it moved, the policy is loaded over it.
        let index_moved = self.rust_moved && self.refresh_index();
        // A module let go is imported again only where a load had been refused for it.
        let refused = if self.load_waits {
            !scripts.is_loading()
        } else {
            self.loaded.is_none()
        };
        if scripts.lifted() && refused {
            self.load_waits = false;
            self.load();
        } else if scripts.moved() {
            self.load();
        } else if index_moved || (self.load_waits && !scripts.is_loading()) {
            self.load_policy();
        }
        let is_kept_out = self.load_waits && scripts.is_crowded();
        if is_kept_out && self.loaded.is_none() {
            self.stand_again();
        }
        self.ensure_facts();
        scripts.evaluating();
        self.judge_apart();
        let mut findings: BTreeMap<String, Vec<Finding>> = BTreeMap::new();
        if is_kept_out && let Some(config_path) = self.manifest.config_path.clone() {
            let finding = Finding {
                severity: Severity::Information,
                code: MANIFEST.to_owned(),
                message: format!(
                    "The policy is loaded again once there is room to run its JavaScript: {CROWDED} Until then the last policy that loaded stays in force, and the findings shown come from that earlier policy."
                ),
                ..Finding::default()
            };
            findings.entry(config_path).or_default().push(finding);
        }
        let found = self.found();
        self.beyond = found.beyond;
        self.owed = found.owed;
        self.bare_unresolved = found.bare_unresolved;
        // A manifest that does not load shows nothing but why.
        let apart = self
            .judged
            .values()
            .filter(|_| self.loaded.is_some())
            .flat_map(|one| &one.findings);
        for (file, finding) in self
            .load_findings
            .iter()
            .chain(apart)
            .cloned()
            .chain(found.findings)
        {
            let there = findings.entry(file).or_default();
            // What fails every campaign alike is said once.
            if finding.code != CAMPAIGNS || !there.contains(&finding) {
                there.push(finding);
            }
        }
        self.findings = findings;
    }

    /// Puts the last policy that loaded back in force.
    fn stand_again(&mut self) {
        if let Some(stood) = self.stood.take() {
            self.loaded = Some(stood.loaded);
            self.ledgers_at(stood.manifest.ledgers.clone());
            self.manifest = stood.manifest;
            self.load_findings = stood.load_findings;
            self.reads += 1;
        }
    }

    /// Each file's violations and unresolved specifiers, placed in its text.
    fn placed_in_files(
        &self,
        policy: &LoadedPolicy<'_>,
        by_file: BTreeMap<&str, (Vec<&ReportedViolation>, Vec<&UnresolvedEdge>)>,
    ) -> Vec<(String, Finding)> {
        let mut placed = Vec::new();
        for (file, (violations, unresolved)) in by_file {
            // Facts kept from the last text that parsed are placed in it, with no fix: the
            // document has moved on.
            let kept = self.cache.get(file).filter(|one| one.kept);
            let text = match kept {
                Some(cached) => Some(cached.text.to_string()),
                None => self.text_of(file),
            }
            .unwrap_or_default();
            let lines = LineIndex::new(&text);
            let sites = self.sites(file, &text);
            let in_texts = OnceCell::new();
            let place = Placer {
                policy,
                file,
                sites: &sites,
                text: &text,
                lines: &lines,
                in_texts: &in_texts,
            };
            // A finding on the file itself is of the text as it stands.
            let as_it_stands = match (kept, self.open.get(file)) {
                (Some(_), Some(open)) => open.clone(),
                (_, _) => text.clone(),
            };
            let place_as_it_stands = Placer {
                text: &as_it_stands,
                lines: &LineIndex::new(&as_it_stands),
                ..place
            };
            let absolute = self.absolute(file);
            let mut seen: HashMap<(&str, Option<&str>), usize> = HashMap::new();
            for violation in violations {
                let nth = seen
                    .entry((&violation.rule_name, violation.subject.as_deref()))
                    .or_default();
                let place = match violation.kind {
                    ViolationKind::Structure => &place_as_it_stands,
                    ViolationKind::Import
                    | ViolationKind::Export
                    | ViolationKind::Member
                    | ViolationKind::Surface
                    | ViolationKind::Graph
                    | ViolationKind::Cargo
                    | ViolationKind::Campaign => &place,
                };
                for mut finding in self.violation_findings(place, violation, *nth) {
                    if kept.is_some() {
                        finding.fix = None;
                    }
                    placed.push((absolute.clone(), finding));
                }
                *nth += 1;
            }
            for edge in unresolved {
                for finding in place.unresolved(edge) {
                    placed.push((absolute.clone(), finding));
                }
            }
        }
        placed
    }

    /// What a campaign's detector names that the language of a file it selects cannot produce, which
    /// is refused with the rest.
    fn kinds_refused(&self, loaded: &Loaded<'_>) -> Vec<KindRefusal> {
        let policy = &loaded.policy;
        loaded.campaigns.as_ref().map_or_else(Vec::new, |split| {
            split
                .judged()
                .flat_map(|family| {
                    kind_refusals_over(&policy.capabilities(), &family.campaign_rules, &self.seen)
                })
                .collect()
        })
    }

    /// Adds what the cargo family finds to `findings`. What it could not judge is answered, on the
    /// manifest.
    fn judge_manifests(
        &self,
        loaded: &Loaded<'_>,
        findings: &mut Findings,
    ) -> Option<(String, Finding)> {
        let cargo = cargo_of(&loaded.policy)?;
        let composition = &self.composition;
        match evaluate_manifests_use_case(cargo, composition.rust, composition.overlay) {
            Ok(found) => {
                findings.violations.extend(found.violations);
                None
            }
            Err(error) => {
                let site = self.manifest_site(&[Segment::from("cargo")]);
                let finding = Finding {
                    code: "cargo".to_owned(),
                    message: error.to_string(),
                    ..Finding::default()
                };
                Some(self.manifest_finding(site, &loaded.config_path, finding))
            }
        }
    }

    /// What the policy finds in the tree, each finding in the file it is about.
    fn found(&self) -> Found {
        let Some(loaded) = &self.loaded else {
            return Found::default();
        };
        let policy = &loaded.policy;
        let file_system = self.composition.overlay;
        // A tree the policy refuses (ADR 3's second kind check) is said on the manifest, as
        // `check` fails with it, until the tree or the manifest changes.
        let asked = Asked {
            tree: file_system,
            paths: RefCell::default(),
        };
        let mut evaluated = match evaluate_tree_through(
            policy,
            &asked,
            &Held(self),
            self.files.clone(),
            &loaded.config_path,
            self.kinds_refused(loaded),
            CollectOptions::default(),
        ) {
            Ok(evaluated) => evaluated,
            Err(refused) => {
                return Found::refused(
                    self.refusal_findings(&refused.to_string(), &loaded.config_path),
                );
            }
        };
        let strays = evaluate_entries_use_case(policy, &self.held, &evaluated.files);
        evaluated.findings.violations.extend(strays);
        let unjudged = self.judge_manifests(loaded, &mut evaluated.findings);
        // One that is handed to a pack that cannot parse it is among them. `check` calls it
        // unparsed, for the same reason, which has no diagnostic here.
        evaluated.findings.unread =
            policy.unread_among(evaluated.files.iter().chain(&self.unreached), &[]);
        let findings = &evaluated.findings;
        let baselines = BaselineRepositoryLive::new(file_system, &self.repo_root);
        let manifest = manifest_identity(
            &self.relative(&loaded.config_path),
            std::fs::read(&loaded.config_path).ok().as_deref(),
        );
        let campaigns = CampaignsInput::default();
        let outcome = match check_report_use_case(
            policy,
            &baselines,
            findings,
            ReportInput {
                roots: &self.settings.roots,
                files: &evaluated.files,
                manifest: &manifest,
                campaigns: &campaigns,
            },
        ) {
            Ok(outcome) => outcome,
            Err(invalid) => {
                return Found::refused(self.refusal_findings(
                    &format!("ConfigInvalid: {}: {}", loaded.config_path, invalid.detail),
                    &loaded.config_path,
                ));
            }
        };

        let mut placed = self.ratchet_findings(&loaded.config_path, policy, &outcome);
        placed.extend(unjudged);
        if let Some(split) = &loaded.campaigns {
            placed.extend(self.campaign_findings(loaded, &split.typed, &|file| self.typed(file)));
            placed.extend(split.withheld.iter().map(|campaign| {
                self.campaign_notice(loaded, campaign, "This campaign asks a command, and this server was started with `commands: false`, or with options it could not read, so it is not judged here. `goodbones check` judges it.".to_owned())
            }));
        }
        let policy_file = self.relative(&loaded.config_path);
        let mut by_file: BTreeMap<&str, (Vec<&ReportedViolation>, Vec<&UnresolvedEdge>)> =
            BTreeMap::new();
        for violation in outcome
            .report
            .violations
            .iter()
            .filter(|one| !one.baselined)
        {
            // The cargo family's slack is about the policy itself.
            if violation.file == policy_file {
                let site = self.rule_site(&violation.rule_name);
                let finding = self.finding_of(violation, Range::default(), None);
                placed.push(self.manifest_finding(site, &loaded.config_path, finding));
                continue;
            }
            by_file
                .entry(&violation.file)
                .or_default()
                .0
                .push(violation);
        }
        for edge in &outcome.report.unresolved {
            by_file.entry(&edge.file).or_default().1.push(edge);
        }
        placed.extend(self.placed_in_files(policy, by_file));
        let walked: HashSet<&String> = self.files.iter().collect();
        Found {
            findings: placed,
            beyond: findings
                .edges
                .iter()
                .map(|edge| &edge.target.path)
                .filter(|path| !walked.contains(path))
                .cloned()
                .collect(),
            owed: asked
                .paths
                .into_inner()
                .into_iter()
                .filter(|path| !walked.contains(path))
                .collect(),
            bare_unresolved: findings
                .unresolved
                .iter()
                .any(|edge| !edge.specifier.starts_with('.')),
        }
    }

    /// A stale baseline entry on its line of the baseline; a limit the tree does not meet on the
    /// `limits` key that states it.
    fn ratchet_findings(
        &self,
        config_path: &str,
        policy: &LoadedPolicy<'_>,
        outcome: &CheckOutcome,
    ) -> Vec<(String, Finding)> {
        let baseline = policy
            .config
            .baseline
            .as_deref()
            .map(|one| self.absolute(one));
        let baseline_text = baseline
            .as_deref()
            .and_then(|file| std::fs::read(file).ok())
            .map_or_default(|bytes| decode_text(&bytes));
        let baseline_lines = LineIndex::new(&baseline_text);
        ratchets_of(outcome)
            .into_iter()
            .map(|ratchet| {
                let finding = Finding {
                    range: Range::default(),
                    severity: Severity::Error,
                    code: ratchet.code.to_owned(),
                    message: ratchet.message,
                    ratchet: Some(ratchet.key),
                    ..Finding::default()
                };
                match ratchet.place {
                    Place::Baseline(entry) => {
                        let file = baseline.clone().unwrap_or_else(|| config_path.to_owned());
                        let quoted = serde_json::to_string(&entry).unwrap_or(entry);
                        let range = baseline_text
                            .find(&quoted)
                            .map_or_default(|at| baseline_lines.range(at, at + quoted.len()));
                        (file, Finding { range, ..finding })
                    }
                    Place::Rule(rule) => {
                        self.manifest_finding(self.rule_site(&rule), config_path, finding)
                    }
                    Place::Manifest(keys) => {
                        let segments: Vec<Segment> =
                            keys.iter().map(|key| Segment::from(key.as_str())).collect();
                        let site = site_of(self.manifest.locate.as_ref(), config_path, &segments);
                        self.manifest_finding(site, config_path, finding)
                    }
                }
            })
            .collect()
    }

    fn violation_findings(
        &self,
        place: &Placer<'_, '_>,
        violation: &ReportedViolation,
        nth: usize,
    ) -> Vec<Finding> {
        place
            .violation(&whole_of(violation), nth)
            .into_iter()
            .map(|(range, fix)| self.finding_of(violation, range, fix))
            .collect()
    }

    fn finding_of(
        &self,
        violation: &ReportedViolation,
        range: Range,
        fix: Option<TextEdit>,
    ) -> Finding {
        Finding {
            range,
            code: violation.rule_name.clone(),
            message: whole_of(violation).formatted_message(),
            rule_site: self.violation_site(violation),
            fingerprint: Some(violation.fingerprint.clone()),
            fix,
            ..Finding::default()
        }
    }

    fn manifest_site(&self, path: &[Segment]) -> Option<ManifestSite> {
        let config_path = self.manifest.config_path.as_deref()?;
        site_of(self.manifest.locate.as_ref(), config_path, path)
    }

    /// The files the policy walks.
    pub(crate) fn walked(&self) -> &[String] {
        &self.files
    }

    /// The text of a file as it stands in the editor, whether it parses or not.
    fn as_it_stands(&self, file: &str) -> Rc<str> {
        match (self.cache.get(file), self.open.get(file)) {
            (Some(held), Some(text)) if held.kept => text.as_str().into(),
            (Some(held), _) => Rc::clone(&held.text),
            (None, _) => {
                let one = self.beyond_the_walk(file, Beyond::Typed);
                one.as_is.unwrap_or(one.text)
            }
        }
    }

    /// A file as it stands in the editor, with the facts of that same text, or of the last one that
    /// parsed.
    fn typed(&self, file: &str) -> Reading {
        if let Some(one) = self.cache.get(file) {
            return Reading {
                text: Rc::clone(&one.text),
                as_is: one.kept.then(|| self.as_it_stands(file)),
                facts: Rc::clone(&one.facts),
                unparsed: one.unparsed,
                unsure: one.unsure,
            };
        }
        self.beyond_the_walk(file, Beyond::Typed)
    }

    /// A file that a rule asks for by its path. One that a pack reads is parsed when its text moves,
    /// and keeps the facts it last had while it is typed in and does not parse, as a walked one does.
    fn beyond_the_walk(&self, file: &str, which: Beyond) -> Reading {
        let text = match which {
            Beyond::Typed => self.text_of(file),
            Beyond::Saved => self.disk_text(file),
        };
        let text: Rc<str> = text.unwrap_or_default().into();
        let mut texts = self.texts_beyond.borrow_mut();
        if !texts.contains(file) {
            texts.insert(file.to_owned());
        }
        drop(texts);
        // A scope may take in every file, of whatever ending.
        let is_source = |policy: &&LoadedPolicy<'_>| {
            let language = policy.capabilities().language_of(file);
            language.is_some_and(|one| one.extensions().contains(&paths::extname(file)))
        };
        let Some(policy) = self.policy().filter(is_source) else {
            return Reading {
                text,
                ..Reading::default()
            };
        };
        let key = (file.to_owned(), which, policy.reads_literals);
        let last = self.read_beyond.borrow().get(&key).cloned();
        let is_typed = which == Beyond::Typed && self.open.contains_key(file);
        // Facts that were kept are those of a document that is open, and go as it is closed.
        if let Some(last) = &last
            && *last.as_is.as_ref().unwrap_or(&last.text) == text
            && (is_typed || last.as_is.is_none())
        {
            return last.clone();
        }
        let read = policy.extractor().read(file, &text);
        let kept = if read.unparsed && is_typed {
            let last = last.filter(|one| !one.unparsed);
            last.or_else(|| Some(self.beyond_the_walk(file, Beyond::Saved)))
        } else {
            None
        };
        let reading = match kept.filter(|one| !one.unparsed) {
            Some(last) => Reading {
                as_is: Some(text),
                ..last
            },
            None => Reading {
                text,
                as_is: None,
                facts: Rc::new(read.facts),
                unparsed: read.unparsed,
                unsure: read.unsure,
            },
        };
        self.read_beyond.borrow_mut().insert(key, reading.clone());
        reading
    }

    /// A file as it was last saved.
    fn as_saved(&self, policy: &LoadedPolicy<'_>, file: &str) -> Reading {
        if !self.cache.contains_key(file) {
            return self.beyond_the_walk(file, Beyond::Saved);
        }
        if self.open.contains_key(file) {
            let text = self.disk_text(file).unwrap_or_default();
            let held = self.cache.get(file);
            if held.is_none_or(|one| *one.text != *text) {
                let read = policy.extractor().read(file, &text);
                return Reading {
                    text: text.into(),
                    as_is: None,
                    facts: Rc::new(read.facts),
                    unparsed: read.unparsed,
                    unsure: read.unsure,
                };
            }
        }
        Reading {
            as_is: None,
            ..self.typed(file)
        }
    }

    /// Judges the campaigns that may have to wait for an answer, each on its own. One that asks
    /// other programs is judged when what it reads has moved, never because of a keystroke.
    fn judge_apart(&mut self) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let apart = loaded.campaigns.as_ref().map_or(&[][..], |one| &one.apart);
        let mut before = std::mem::take(&mut self.judged);
        let mut now = BTreeMap::new();
        // One campaign's judgement reads the same files as the next one's.
        let read: RefCell<HashMap<String, Reading>> = RefCell::default();
        let as_saved = |file: &str| {
            read.borrow_mut()
                .entry(file.to_owned())
                .or_insert_with(|| self.as_saved(&loaded.policy, file))
                .clone()
        };
        let programs = &self.composition.campaigns.programs;
        let mut reread = false;
        for one in apart {
            let last = before.remove(&one.id);
            if !one.reads_what_is_saved() {
                let judged = self.judge(loaded, one, None, last, &|file| self.typed(file));
                now.insert(one.id.clone(), judged);
                continue;
            }
            let Some(serials) = programs.serials(&one.asked) else {
                let commands = programs.awaited(&one.asked).join("`, `");
                let judged = Judged {
                    basis: None,
                    waits: true,
                    findings: self.awaiting(
                        loaded,
                        one,
                        last,
                        format!("{AWAITED} these commands have answered: `{commands}`."),
                    ),
                };
                now.insert(one.id.clone(), judged);
                continue;
            };
            let answered = last
                .as_ref()
                .and_then(|last| last.basis.as_ref())
                .is_none_or(|basis| basis.serials != serials);
            let basis = Basis {
                reads: self.reads,
                disk: if serials.is_empty() { self.disk } else { 0 },
                serials,
            };
            // A report of the sources before the last save is not held to them twice: only as it
            // arrives, when nothing newer has been said.
            let moved = last
                .as_ref()
                .is_none_or(|last| last.waits || last.basis.as_ref() != Some(&basis));
            let judged = match last {
                Some(last) if !moved => last,
                Some(last) if !answered && !programs.read_what_is_saved(&one.asked) => Judged {
                    findings: self.standing(loaded, one, last.findings),
                    ..last
                },
                last => {
                    if !std::mem::replace(&mut reread, true) {
                        programs.reread();
                    }
                    self.judge(loaded, one, Some(basis), last, &as_saved)
                }
            };
            now.insert(one.id.clone(), judged);
        }
        self.judged = now;
    }

    /// Evaluates a campaign. Where a function it asks has yet to answer, what it last held
    /// stands, and the manifest says why.
    fn judge(
        &self,
        loaded: &Loaded<'_>,
        one: &Apart,
        basis: Option<Basis>,
        last: Option<Judged>,
        read: &dyn Fn(&str) -> Reading,
    ) -> Judged {
        let scripts = &self.composition.campaigns.scripts;
        let heard = scripts.hearing(|| match one.policy.read_reports() {
            Ok(()) => self.campaign_findings(loaded, &one.policy, read),
            Err(detail) => vec![self.campaigns_failed(loaded, format!("Error: {detail}"))],
        });
        // A function that is not called fails its campaigns as it failed the one that ran it.
        if let Some(message) = heard.stopped {
            return Judged {
                basis,
                waits: true,
                findings: vec![self.campaigns_failed(loaded, message)],
            };
        }
        let findings = if heard.waits {
            let message = if scripts.is_crowded() {
                format!("{AWAITED} there is room to run its `fn` terms: {CROWDED}")
            } else {
                let seconds = CALL_TIMEOUT.as_secs();
                format!(
                    "{AWAITED} its `fn` terms have answered, which may take each up to {seconds} s."
                )
            };
            self.awaiting(loaded, one, last, message)
        } else {
            heard.made
        };
        Judged {
            basis,
            waits: heard.waits,
            findings,
        }
    }

    /// What a campaign that waits last held, and what it is waiting for.
    fn awaiting(
        &self,
        loaded: &Loaded<'_>,
        one: &Apart,
        last: Option<Judged>,
        message: String,
    ) -> Vec<(String, Finding)> {
        let last = last.map_or_else(Vec::new, |last| last.findings);
        let mut findings = self.standing(loaded, one, last);
        findings.retain(|(_, finding)| !finding.message.starts_with(AWAITED));
        findings.push(self.campaign_notice(loaded, &one.id, message));
        findings
    }

    /// What is left of a campaign's findings under the policy as it is now: those of the
    /// objectives it still has, each pointing at where the manifest states it today.
    fn standing(
        &self,
        loaded: &Loaded<'_>,
        one: &Apart,
        findings: Vec<(String, Finding)>,
    ) -> Vec<(String, Finding)> {
        let own = format!("campaign/{}", one.id);
        let objectives: HashSet<String> = one
            .policy
            .campaign_rules
            .iter()
            .flat_map(|rule| &rule.objectives)
            .map(|objective| format!("{own}/{}", objective.id))
            .collect();
        findings
            .into_iter()
            .filter(|(_, finding)| {
                finding.fingerprint.is_none() || objectives.contains(&finding.code)
            })
            .map(|(file, finding)| {
                if finding.fingerprint.is_none() {
                    let site = self.campaign_site(&one.id);
                    return self.manifest_finding(site, &loaded.config_path, finding);
                }
                let rule_site = self.rule_site(&finding.code);
                (
                    file,
                    Finding {
                        rule_site,
                        ..finding
                    },
                )
            })
            .collect()
    }

    fn campaign_site(&self, campaign: &str) -> Option<ManifestSite> {
        self.manifest_site(&[Segment::from(CAMPAIGNS), Segment::from(campaign)])
    }

    /// Something to know of a campaign that `check` does not fail on, or cannot be asked here.
    fn campaign_notice(
        &self,
        loaded: &Loaded<'_>,
        campaign: &str,
        message: String,
    ) -> (String, Finding) {
        let finding = Finding {
            severity: Severity::Information,
            code: format!("campaign/{campaign}"),
            message,
            ..Finding::default()
        };
        self.manifest_finding(self.campaign_site(campaign), &loaded.config_path, finding)
    }

    /// The campaigns could not be evaluated at all: `check` fails with the same sentence.
    fn campaigns_failed(&self, loaded: &Loaded<'_>, message: String) -> (String, Finding) {
        let finding = Finding {
            code: CAMPAIGNS.to_owned(),
            message,
            ..Finding::default()
        };
        let site = self.manifest_site(&[Segment::from(CAMPAIGNS)]);
        self.manifest_finding(site, &loaded.config_path, finding)
    }

    fn evaluate_campaigns<'f, T>(
        &self,
        loaded: &Loaded<'_>,
        family: &'f CampaignPolicy,
        read: &dyn Fn(&str) -> Reading,
        ask: impl FnOnce(&[CampaignEvaluation<'f>]) -> T,
    ) -> Result<T, String> {
        let projects = || {
            let root = Path::new(&self.repo_root);
            let collation = self.composition.collation;
            list_workspace_projects(root, &self.settings.roots, collation)
                .map(|found| {
                    found
                        .into_iter()
                        .map(|one| Project {
                            name: one.name,
                            root: one.root,
                        })
                        .collect()
                })
                .map_err(|error| error.to_string())
        };
        evaluate_campaigns_use_case(
            &loaded.policy,
            family,
            SeenFiles {
                walked: &self.files,
                widened: &self.seen,
            },
            &Readers {
                text_of: &|file| read(file).text,
                as_is_of: &|file| {
                    let read = read(file);
                    read.as_is.unwrap_or(read.text)
                },
                facts_of: &|file| read(file).facts,
                is_unparsed: &|file| read(file).unparsed,
                is_unsure: &|file| read(file).unsure,
                file_system: self.composition.overlay,
                collation: self.composition.collation,
            },
            &projects,
        )
        .map(|evaluations| ask(&evaluations))
        .map_err(|error| error.to_string())
    }

    /// Every hit in window, where it was found, and what else `check` says of each campaign, on
    /// the key that states it.
    fn campaign_findings(
        &self,
        loaded: &Loaded<'_>,
        family: &CampaignPolicy,
        read: &dyn Fn(&str) -> Reading,
    ) -> Vec<(String, Finding)> {
        let found = self.evaluate_campaigns(loaded, family, read, |evaluations| {
            let reported = report_campaigns_use_case(family, loaded.policy.now, evaluations);
            let mut out: Vec<(String, Finding)> = reported
                .hits
                .iter()
                .map(|one| self.hit_finding(loaded, one, read))
                .collect();
            let campaigns = said_of(&reported, &self.settings.roots);
            out.extend(campaigns.into_iter().map(|said| {
                let (file, notice) = self.campaign_notice(loaded, &said.campaign, said.message);
                if !said.fails {
                    return (file, notice);
                }
                let finding = Finding {
                    severity: Severity::Error,
                    ratchet: Some(notice.code.clone()),
                    ..notice
                };
                (file, finding)
            }));
            out
        });
        found.unwrap_or_else(|message| vec![self.campaigns_failed(loaded, message)])
    }

    /// A hit the ledger does not carry fails `check`; one it carries is what the campaign has
    /// left to do.
    fn hit_finding(
        &self,
        loaded: &Loaded<'_>,
        one: &LedgeredHit<'_>,
        read: &dyn Fn(&str) -> Reading,
    ) -> (String, Finding) {
        let violation = &one.hit.violation;
        let reported = ReportedViolation::of(violation, false);
        let range = one.hit.range.map_or_else(
            || LineIndex::new(&read(&violation.file).text).first_line(),
            |range| Range::new(position_of(range.start), position_of(range.end)),
        );
        let finding = Finding {
            severity: if one.ledgered {
                Severity::Information
            } else {
                Severity::Error
            },
            ledgered: one.ledgered,
            ..self.finding_of(&reported, range, None)
        };
        // A sector no file is in has none to be shown on.
        if violation.file.is_empty() {
            return self.manifest_finding(finding.rule_site.clone(), &loaded.config_path, finding);
        }
        (self.absolute(&violation.file), finding)
    }

    /// Where a file stands in each campaign selecting it, and what is left to do there.
    pub(crate) fn campaign_lines(&self, file: &str) -> Vec<String> {
        let Some((loaded, split)) = self
            .loaded
            .as_ref()
            .and_then(|loaded| Some((loaded, loaded.campaigns.as_ref()?)))
        else {
            return Vec::new();
        };
        let selects = |family: &CampaignPolicy| {
            family
                .campaign_rules
                .iter()
                .any(|rule| rule.scope.iter().any(|pattern| pattern.test(file)))
        };
        let explained = |family: &CampaignPolicy, read: &dyn Fn(&str) -> Reading| {
            self.evaluate_campaigns(loaded, family, read, |evaluations| {
                evaluations
                    .iter()
                    .filter_map(|one| explain_campaign_use_case(family, one, file))
                    .flat_map(|one| render_campaign_explanation(&one))
                    .collect::<Vec<String>>()
            })
            .unwrap_or_default()
        };
        let mut out = Vec::new();
        if selects(&split.typed) {
            out.extend(explained(&split.typed, &|one| self.typed(one)));
        }
        let campaigns = &self.composition.campaigns;
        for one in &split.apart {
            if !selects(&one.policy) || !campaigns.programs.awaited(&one.asked).is_empty() {
                continue;
            }
            let heard = campaigns.scripts.hearing(|| {
                if one.reads_what_is_saved() {
                    explained(&one.policy, &|file| self.as_saved(&loaded.policy, file))
                } else {
                    explained(&one.policy, &|file| self.typed(file))
                }
            });
            if !heard.waits {
                out.extend(heard.made);
            }
        }
        out
    }
}

fn whole_of(violation: &ReportedViolation) -> Violation {
    Violation {
        kind: violation.kind,
        rule_name: violation.rule_name.clone(),
        message: violation.message.clone(),
        file: violation.file.clone(),
        subject: violation.subject.clone(),
    }
}

/// A syntax match's position, which is the protocol's. A report may carry line or column -1 where
/// it means the file.
fn position_of(at: SyntaxPosition) -> Position {
    let unsigned = |value: i64| u32::try_from(value.max(0)).unwrap_or(u32::MAX);
    Position::new(unsigned(at.line), unsigned(at.column))
}

/// What one evaluation found, and what outside the walk it depended on.
#[derive(Default)]
struct Found {
    findings: Vec<(String, Finding)>,
    beyond: HashSet<String>,
    owed: HashSet<String>,
    bare_unresolved: bool,
}

impl Found {
    fn refused(findings: Vec<(String, Finding)>) -> Self {
        Self {
            findings,
            ..Self::default()
        }
    }
}

/// A path with every link in it followed; of one that is not there, what there is of its folder.
fn real_path_of(absolute: &str) -> String {
    let real = |path: &str| {
        let real = std::fs::canonicalize(path).ok()?;
        real.to_str().map(ToOwned::to_owned)
    };
    real(absolute)
        .or_else(|| {
            let folder = real(&paths::dirname(absolute))?;
            Some(format!("{folder}/{}", paths::basename(absolute)))
        })
        .unwrap_or_else(|| absolute.to_owned())
}

#[expect(
    clippy::disallowed_methods,
    reason = "the server handles files itself, until it has tiers (#225)"
)]
fn is_folder(absolute: &str) -> bool {
    Path::new(absolute).is_dir()
}

/// A file's name up to its first dot: an import may leave out any of what follows.
fn stem_of(name: &str) -> &str {
    name.split('.').next().unwrap_or("")
}

/// `String(cause)` for what a load fails with, as the CLI prints it.
fn message_of(error: &LoadError) -> String {
    match error {
        LoadError::Config(one) => format!("ConfigInvalid: {one}"),
        LoadError::Pattern(one) => format!("PatternInvalid: {one}"),
        LoadError::Thrown(one) => format!("Error: {one}"),
    }
}

/// The file a load error is about: a file that did not read names itself, anything else is the
/// manifest's.
fn origin_of(error: &LoadError, config_path: &str) -> String {
    match error {
        LoadError::Config(invalid) if is_manifest_file(&invalid.config_path) => {
            invalid.config_path.clone()
        }
        LoadError::Config(_) | LoadError::Pattern(_) | LoadError::Thrown(_) => {
            config_path.to_owned()
        }
    }
}

fn is_manifest_file(file: &str) -> bool {
    [".yaml", ".yml", ".json", ".mjs"]
        .iter()
        .any(|extension| file.ends_with(extension))
}

/// Whether a file is JavaScript the engine runs.
fn is_script(file: &str) -> bool {
    [".mjs", ".js"]
        .iter()
        .any(|extension| file.ends_with(extension))
}

/// Every `file:line:column` a message names, each with the line of the message it is on.
fn positions_in(message: &str) -> Vec<(String, usize, usize, String)> {
    let mut out = Vec::new();
    for said in message.lines() {
        for token in said.split_whitespace() {
            let token = token.trim_end_matches([',', ')', ';']);
            let mut parts = token.rsplitn(3, ':');
            let (Some(column), Some(line), Some(file)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let file = file.trim_start_matches('(');
            let (Ok(line), Ok(column)) = (line.parse::<usize>(), column.parse::<usize>()) else {
                continue;
            };
            if is_manifest_file(file) {
                out.push((file.to_owned(), line, column, said.trim().to_owned()));
                break;
            }
        }
    }
    out
}

/// The rules a refusal lists: the probe refusal's and the kind refusal's sentences.
fn rules_listed_in(message: &str) -> Vec<String> {
    let lists = [
        "so they enforce nothing: ",
        "a language they reach cannot produce: ",
    ];
    let mut out = Vec::new();
    for lead in lists {
        let Some((_, rest)) = message.split_once(lead) else {
            continue;
        };
        let list = rest.split_once(". ").map_or(rest, |(list, _)| list);
        for item in list.split(", ") {
            // A name is followed by what says how it was probed: ` (…)` or ` — probe …`.
            let name = item.split_once(" (").map_or(item, |(name, _)| name);
            let name = name.split_once(" — ").map_or(name, |(name, _)| name);
            out.push(name.trim().to_owned());
        }
    }
    out
}

/// Places one file's findings at the facts they are about.
struct Placer<'p, 'a> {
    policy: &'p LoadedPolicy<'a>,
    file: &'p str,
    sites: &'p Sites,
    text: &'p str,
    lines: &'p LineIndex<'p>,
    in_texts: &'p OnceCell<InTexts>,
}

/// Every string that has a reported name, by the rule and the subject of the finding.
type InTexts = HashMap<(String, String), Vec<Span>>;

type Spot = (Range, Option<TextEdit>);

impl Placer<'_, '_> {
    fn target_of(&self, specifier: &str) -> Option<String> {
        self.policy
            .resolver
            .resolve(self.file, specifier)
            .ok()
            .map(|target| target.path)
    }

    /// The specifiers that resolve to `target`, in the order first written: the facts hold one
    /// edge for each, so a rule reports each once however many statements name it.
    fn specifiers_to(&self, target: &str) -> Vec<&str> {
        let mut seen: HashSet<&str> = HashSet::new();
        self.sites
            .edges
            .iter()
            .map(|edge| edge.specifier.as_str())
            .filter(|specifier| seen.insert(specifier))
            .filter(|specifier| self.target_of(specifier).as_deref() == Some(target))
            .collect()
    }

    /// Read once a file, since a string may hold a name for each of many findings.
    fn in_texts(&self) -> &InTexts {
        self.in_texts.get_or_init(|| {
            let mut out = InTexts::new();
            let rules = member_rules_selecting(&self.policy.member_rules, self.file);
            for one in &self.sites.sites {
                for (rule, captures) in &rules {
                    if rule.extract.is_none() {
                        continue;
                    }
                    for name in reported_names(rule, captures, Said::from(&one.site)) {
                        let spans = out.entry((rule.name.clone(), shown(&name))).or_default();
                        if spans.last() != Some(&one.span) {
                            spans.push(one.span);
                        }
                    }
                }
            }
            out
        })
    }

    /// Every statement naming a specifier.
    fn naming<'s>(&'s self, specifier: &'s str) -> impl Iterator<Item = &'s SiteEdge> {
        self.sites
            .edges
            .iter()
            .filter(move |edge| edge.specifier == specifier)
    }

    fn range(&self, span: Span) -> Range {
        self.lines.range(span.start, span.end)
    }

    /// Where a violation is shown, and the fix that applies there; its file's first line when no
    /// site is it. `nth` counts the violations of this file before it with the same rule and
    /// subject: each is shown at its own site, in the order the file states them, as the plugin
    /// reports each at its own node. Only a site the rule reports is counted, which the core's
    /// own evaluators say. A rule with an `id` is one violation for all of them, and is shown at
    /// each.
    fn violation(&self, violation: &Violation, nth: usize) -> Vec<Spot> {
        let subject = violation.subject.as_deref().unwrap_or("");
        let rule = violation.rule_name.as_str();
        let mut members = member_rules_selecting(&self.policy.member_rules, self.file);
        members.retain(|(one, _)| one.name == rule);
        let mut surface = surface_rules_selecting(&self.policy.surface_rules, self.file);
        surface.retain(|(one, _)| one.name == rule);
        let shown = |at: usize| at == nth || self.policy.ids.contains(rule);
        let spots: Vec<Spot> = match violation.kind {
            ViolationKind::Import => self
                .import_spans(rule, subject)
                .into_iter()
                .enumerate()
                .filter(|(at, _)| shown(*at))
                .flat_map(|(_, spans)| spans)
                .map(|span| (self.range(span), None))
                .collect(),
            ViolationKind::Export => self.export(violation, subject, nth),
            ViolationKind::Member => {
                let written = self.sites.member_sites.iter();
                let of_tests = self.sites.sites.iter();
                let key = (rule.to_owned(), subject.to_owned());
                // One finding is of every string that has the name.
                let texts = (nth == 0).then(|| self.in_texts().get(&key)).flatten();
                // A finding of strings alone is in that map, and there may be as many as strings.
                let has_names = members.iter().any(|(one, _)| one.extract.is_none());
                let named = written
                    .map(|one| (Said::from(&one.site), one.span))
                    .chain(of_tests.map(|one| (Said::from(&one.site), one.span)));
                let named = has_names.then_some(named).into_iter().flatten();
                named
                    .filter(|(site, _)| {
                        site.subject != MemberSubject::Literals
                            && site.name == subject
                            && members
                                .iter()
                                .any(|(one, held)| reports_site(one, held, *site))
                    })
                    .enumerate()
                    .filter(|(at, _)| shown(*at))
                    .map(|(_, (_, span))| span)
                    .chain(texts.into_iter().flatten().copied())
                    .map(|span| (self.range(span), None))
                    .collect()
            }
            ViolationKind::Surface => {
                // Each site as a file of its own.
                let exports = self.sites.export_sites.iter().map(|one| {
                    let alone = TopLevel {
                        exports: std::slice::from_ref(&one.site),
                        items: &[],
                    };
                    (Cow::Borrowed(one.site.name.as_str()), alone, one.span)
                });
                let items = self.sites.items.iter().map(|one| {
                    let alone = TopLevel {
                        exports: &[],
                        items: std::slice::from_ref(&one.site),
                    };
                    (one.site.subject(), alone, one.span)
                });
                exports
                    .chain(items)
                    .filter(|(name, alone, _)| {
                        *name == subject
                            && surface.iter().any(|(one, held)| reports(one, held, *alone))
                    })
                    .enumerate()
                    .filter(|(at, _)| shown(*at))
                    .map(|(_, (_, _, span))| (self.range(span), None))
                    .collect()
            }
            ViolationKind::Graph => {
                // A cycle names its files `a ↔ b`; reach names the target. Either is shown on
                // this file's edge into it, when the file imports it directly.
                subject
                    .split(" ↔ ")
                    .filter(|one| *one != self.file)
                    .find_map(|target| {
                        let specifiers = self.specifiers_to(target);
                        self.naming(specifiers.first()?).next()
                    })
                    .map(|edge| (self.range(edge.span), None))
                    .into_iter()
                    .collect()
            }
            ViolationKind::Cargo => cargo_spots(self.text, violation.subject.as_deref())
                .into_iter()
                .map(|span| (self.range(span), None))
                .collect(),
            ViolationKind::Structure => self.first_line_over(violation).into_iter().collect(),
            ViolationKind::Campaign => Vec::new(),
        };
        if spots.is_empty() {
            return vec![(self.lines.first_line(), None)];
        }
        spots
    }

    /// The first line over the ceiling that a file breaks: of what is about its lines alone.
    fn first_line_over(&self, violation: &Violation) -> Option<Spot> {
        if violation.subject.is_some() {
            return None;
        }
        let ceilings = self.policy.structure.lines.iter();
        let max = ceilings
            .filter(|rule| rule.name == violation.rule_name && rule.selects(self.file))
            .map(|rule| rule.max)
            .min()?;
        let start = self.lines.at_line_column(max.saturating_add(1), 1);
        let units = self.lines.line_text(max).encode_utf16().count();
        let end = Position::new(start.line, u32::try_from(units).unwrap_or(u32::MAX));
        Some((Range::new(start, end), None))
    }

    /// Where each specifier makes an `imports` violation, in the order first written: at the
    /// statement, or at the name where the rule judges names.
    fn import_spans(&self, rule: &str, subject: &str) -> Vec<Vec<Span>> {
        let mut selected = rules_selecting(&self.policy.import_rules, self.file);
        selected.retain(|(one, _)| one.name == rule);
        let mut seen: HashSet<&str> = HashSet::new();
        let edges = self.sites.edges.iter();
        let specifiers = edges
            .map(|edge| edge.specifier.as_str())
            .filter(|specifier| seen.insert(specifier));
        let of = |specifier: &str| {
            let Ok(target) = self.policy.resolver.resolve(self.file, specifier) else {
                return Vec::new();
            };
            let is_it = |bindings: &[Binding]| {
                let pulled = Pulled {
                    bindings,
                    times: 1,
                    bare: usize::from(bindings.is_empty()),
                    reads_paths: self.sites.reads_paths,
                };
                evaluate_resolved_edge(&selected, self.file, &target, pulled)
                    .iter()
                    .any(|one| one.subject.as_deref() == Some(subject))
            };
            let mut spans = Vec::new();
            for edge in self.naming(specifier) {
                let named = edge.bindings.iter();
                let named: Vec<Span> = named
                    .filter(|one| judges_names(&selected) && is_it(&[fact_of(one)]))
                    .map(|one| one.span)
                    .collect();
                // One that ends at its `#` is about an import that pulls no name.
                let is_whole = edge.bindings.is_empty() || !subject.ends_with('#');
                if named.is_empty() && is_whole && is_it(&[]) {
                    spans.push(edge.span);
                }
                spans.extend(named);
            }
            spans
        };
        specifiers
            .map(of)
            .filter(|spans| !spans.is_empty())
            .collect()
    }

    /// An `exports` violation (`target#a,b`), on the names it is about, with the pack's rewrite
    /// when the plugin would offer it (`packages/oxlint/src/exports-rule.ts`). A rule with a fix
    /// reports a specifier's names together; one without reports each name each time it is
    /// pulled.
    fn export(&self, violation: &Violation, subject: &str, nth: usize) -> Vec<Spot> {
        let Some((target, symbols)) = subject.rsplit_once('#') else {
            return Vec::new();
        };
        let Some(rule) = self
            .policy
            .export_rules
            .iter()
            .find(|rule| rule.name == violation.rule_name)
        else {
            return Vec::new();
        };
        let offending = |edge: &'_ SiteEdge| -> Vec<SiteBinding> {
            edge.bindings
                .iter()
                .filter(|binding| covers(rule, &fact_of(binding)))
                .cloned()
                .collect()
        };
        let specifiers = self.specifiers_to(target);
        if rule.fix.is_none() {
            return specifiers
                .iter()
                .flat_map(|specifier| self.naming(specifier))
                .flat_map(offending)
                .filter(|binding| binding.symbol == symbols)
                .nth(nth)
                .map(|binding| (self.range(binding.span), None))
                .into_iter()
                .collect();
        }
        specifiers
            .iter()
            .filter(|specifier| {
                let named: Vec<String> = self
                    .naming(specifier)
                    .flat_map(offending)
                    .map(|binding| binding.symbol)
                    .collect();
                named.join(",") == symbols
            })
            .nth(nth)
            .into_iter()
            .flat_map(|specifier| self.naming(specifier))
            .filter_map(|edge| {
                let offending = offending(edge);
                let first = offending.first()?;
                let rewritable = edge.rewritable
                    && rule.fix == Some(ExportFix::SubpathNamespaceImport)
                    && offending.len() == edge.bindings.len()
                    && offending.iter().all(|one| one.kind == BindingKind::Named);
                if !rewritable {
                    return Some((self.range(first.span), None));
                }
                let range = self.range(edge.span);
                let rewrite = offending
                    .iter()
                    .map(|binding| {
                        format!(
                            "import * as {} from \"{}/{}\";",
                            binding.local, edge.specifier, binding.symbol
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Some((range, Some(TextEdit::new(range, rewrite))))
            })
            .collect()
    }

    /// An edge that does not resolve, on every import of its specifier: the facts hold one edge
    /// per specifier, so `check` reports it once however often the file imports it.
    fn unresolved(&self, edge: &UnresolvedEdge) -> Vec<Finding> {
        let mut ranges: Vec<Range> = self
            .naming(&edge.specifier)
            .map(|one| self.range(one.span))
            .collect();
        if ranges.is_empty() {
            ranges.push(self.lines.first_line());
        }
        ranges
            .into_iter()
            .map(|range| Finding {
                range,
                severity: Severity::Warning,
                code: UNRESOLVED.to_owned(),
                message: format!("{} does not resolve: {}", edge.specifier, edge.detail),
                specifier: Some(edge.specifier.clone()),
                ..Finding::default()
            })
            .collect()
    }
}

/// Whether any of the rules is over the names an import pulls.
fn judges_names(selected: &[SelectedImportRule<'_>]) -> bool {
    selected.iter().any(|(rule, _)| rule.symbols.is_some())
}

fn fact_of(binding: &SiteBinding) -> Binding {
    Binding {
        symbol: binding.symbol.clone(),
        kind: binding.kind,
        local: (!binding.local.is_empty()).then(|| binding.local.clone()),
        path: binding.path.clone(),
        glob: binding.glob,
        declares: binding.declares,
    }
}

#[cfg(test)]
mod tests {
    use super::{positions_in, rules_listed_in};

    #[test]
    fn reads_the_positions_a_message_names() {
        let message = "ConfigInvalid: /r/architecture.yaml: the manifest does not decode:\n  architecture.yaml:12:5  tree.x: Expected string\n  packages/core/architecture.yaml:3:1  tree.y: bad";
        assert_eq!(
            positions_in(message)
                .into_iter()
                .map(|(file, line, column, _)| (file, line, column))
                .collect::<Vec<_>>(),
            [
                ("architecture.yaml".to_owned(), 12, 5),
                ("packages/core/architecture.yaml".to_owned(), 3, 1)
            ]
        );
    }

    #[test]
    fn reads_the_rules_a_refusal_lists() {
        let message = "ConfigInvalid: /r/a.yaml: these rules do not report their own probe, so they enforce nothing: a/imports, b/members-0 — probe parsed by typescript, selected by the scope \"\". Fix the rule.";
        // What follows a name may hold a comma too; the caller keeps only names the index knows.
        let listed = rules_listed_in(message);
        assert_eq!(listed[..2], ["a/imports", "b/members-0"]);
    }
}
