//! The repository as this host holds it: the policy, the walk, every file's facts keyed by its
//! text's hash, and what the last evaluation found, placed in the files it is about.
//!
//! The policy is loaded through the core's `load_policy_file_use_case`, and a tree
//! is evaluated through the same use-cases `check` runs (`collect_findings_use_case`,
//! `check_report_use_case`), so the editor and the CLI cannot disagree. The baseline is read
//! through its repository at each evaluation, so a baseline written since is seen.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use goodbones_core::infrastructure::{FileSystemLive, list_source_files};
use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::facts::{BindingKind, SourceFacts};
use goodbones_core::kernel::manifest_path::{ManifestLocator, Segment};
use goodbones_core::kernel::paths;
use goodbones_core::kernel::violation::{Violation, ViolationKind};
use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;
use goodbones_core::modules::policy::domain::check::{CampaignsInput, ReportInput};
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::report::{ReportedViolation, manifest_identity};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::check_report::check_report_use_case;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::{
    FactsSource, evaluate_tree_through,
};
use goodbones_core::modules::policy::use_cases::load_policy_file::{
    LoadPolicyFileInput, load_policy_file_use_case, manifest_path_of,
};
use goodbones_core::ports::{ExportFix, FactExtractor, ModuleResolver, decode_text};
use lsp_types::{DiagnosticSeverity, Range, TextEdit};
use sha2::{Digest, Sha256};

use crate::composition::Composition;
use crate::rules::{ManifestSite, RuleIndex, site_of};
use crate::sites::{SiteEdge, Sites, sites_of};
use crate::text::LineIndex;

/// What the editor configured, or the environment pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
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

/// One thing to show in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub range: Range,
    pub severity: DiagnosticSeverity,
    /// The rule's name, or `unresolved`, or `manifest`.
    pub code: String,
    pub message: String,
    /// Where the manifest states the rule.
    pub rule_site: Option<ManifestSite>,
    /// The violation's fingerprint; none for what is not a violation.
    pub fingerprint: Option<String>,
    /// The unresolved specifier, for an unresolved edge.
    pub specifier: Option<String>,
    /// The fix the rule's language carries out, when it applies here.
    pub fix: Option<TextEdit>,
}

/// The code an unresolved edge is reported under.
pub const UNRESOLVED: &str = "unresolved";
/// The code a manifest that does not load is reported under.
pub const MANIFEST: &str = "manifest";

struct Cached {
    digest: Vec<u8>,
    facts: Rc<SourceFacts>,
}

/// The facts this host holds, as the core's whole-tree pass takes them. A file that could not be
/// read was cached with no facts, as one that does not parse, so the pass never fails on a read:
/// a file deleted under the editor is a moment, not a policy failure.
struct Held<'c>(&'c HashMap<String, Cached>);

impl FactsSource for Held<'_> {
    fn facts_of(&self, file: &str) -> Rc<SourceFacts> {
        self.0.get(file).map_or_else(
            || Rc::new(SourceFacts::default()),
            |one| Rc::clone(&one.facts),
        )
    }

    fn failure(&self) -> Option<String> {
        None
    }
}

struct Loaded<'a> {
    policy: LoadedPolicy<'a>,
    config_path: String,
}

/// The manifest as last read: where it is, the files it spans, and where each rule is stated.
#[derive(Default)]
struct ManifestState {
    config_path: Option<String>,
    files: Vec<String>,
    texts: HashMap<String, String>,
    locate: Option<ManifestLocator>,
    rules: RuleIndex,
}

pub struct Workspace<'a> {
    repo_root: String,
    composition: Composition<'a>,
    settings: Settings,
    clock: f64,
    /// Open documents' text, by repo-relative path: it wins over the disk.
    open: HashMap<String, String>,
    cache: HashMap<String, Cached>,
    stale: HashSet<String>,
    files: Vec<String>,
    manifest: ManifestState,
    loaded: Option<Loaded<'a>>,
    /// What the manifest itself carries: a load failure, a key set aside.
    load_findings: Vec<(String, Finding)>,
    /// By absolute path.
    findings: BTreeMap<String, Vec<Finding>>,
}

fn digest_of(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

impl<'a> Workspace<'a> {
    pub fn new(
        repo_root: String,
        composition: Composition<'a>,
        settings: Settings,
        clock: f64,
    ) -> Self {
        Self {
            repo_root,
            composition,
            settings,
            clock,
            open: HashMap::new(),
            cache: HashMap::new(),
            stale: HashSet::new(),
            files: Vec::new(),
            manifest: ManifestState::default(),
            loaded: None,
            load_findings: Vec::new(),
            findings: BTreeMap::new(),
        }
    }

    /// A path as the engine names it: repo-relative, forward slashes.
    pub fn relative(&self, absolute: &str) -> String {
        paths::relative(&self.repo_root, absolute)
    }

    pub fn absolute(&self, relative: &str) -> String {
        paths::resolve(&self.repo_root, relative)
    }

    /// The files the manifest spans, and the baseline: a change to any reloads the policy.
    pub fn manifest_files(&self) -> &[String] {
        &self.manifest.files
    }

    /// What the last evaluation found, by absolute path.
    pub fn findings(&self) -> &BTreeMap<String, Vec<Finding>> {
        &self.findings
    }

    /// The text of a repo-relative file: the open document's, else the disk's.
    pub fn text_of(&self, relative: &str) -> Option<String> {
        if let Some(open) = self.open.get(relative) {
            return Some(open.clone());
        }
        std::fs::read(self.absolute(relative))
            .ok()
            .map(|bytes| decode_text(&bytes))
    }

    /// The text of a manifest file, absolute, as it was read at load.
    pub fn manifest_text(&self, absolute: &str) -> Option<&str> {
        self.manifest.texts.get(absolute).map(String::as_str)
    }

    pub fn policy(&self) -> Option<&LoadedPolicy<'a>> {
        self.loaded.as_ref().map(|loaded| &loaded.policy)
    }

    /// Where the manifest states a rule.
    pub fn rule_site(&self, rule: &str) -> Option<ManifestSite> {
        let config_path = self.manifest.config_path.as_deref()?;
        let path = self.manifest.rules.path_of(rule)?;
        site_of(self.manifest.locate.as_ref(), config_path, &path)
    }

    /// Where each fact of a file was written.
    pub fn sites(&self, relative: &str, text: &str) -> Sites {
        sites_of(self.composition.site_readers, relative, text)
    }

    pub fn open(&mut self, relative: String, text: String) {
        self.stale.insert(relative.clone());
        self.open.insert(relative, text);
    }

    pub fn close(&mut self, relative: &str) {
        self.open.remove(relative);
        self.stale.insert(relative.to_owned());
    }

    /// A file's text may have moved on disk.
    pub fn touched(&mut self, relative: &str) {
        self.stale.insert(relative.to_owned());
    }

    /// Reads the manifest, loads the policy, and walks the roots again. Every file's facts are
    /// read again: a scope's language may have changed.
    pub fn load(&mut self) {
        self.loaded = None;
        self.load_findings.clear();
        self.cache.clear();
        self.manifest = ManifestState::default();
        self.walk();

        let file_system = FileSystemLive::new(&self.repo_root);
        let extensions = self.composition.campaigns.extensions();
        let input = LoadPolicyFileInput {
            repo_root: &self.repo_root,
            config: self.settings.config.as_deref(),
            languages: self.composition.languages,
            file_system: &file_system,
            modules: None,
            extensions: &extensions,
            uninstalled: &[],
            screen: None,
            pinned_now: self.settings.now.as_deref(),
            clock: self.clock,
        };
        let (loaded, read) = match load_policy_file_use_case(&input) {
            Ok(file) => (Ok((file.policy, file.config_path)), Some(file.read)),
            Err(refused) => (Err(refused.error), refused.read.map(|read| *read)),
        };

        let Some(read) = read else {
            // Nothing was read. No manifest, or two, is said on no file; a manifest that does not
            // parse is said on itself.
            let Ok(config_path) = manifest_path_of(
                &file_system,
                &self.repo_root,
                self.settings.config.as_deref(),
            ) else {
                return;
            };
            self.manifest.config_path = Some(config_path.clone());
            self.manifest.files = vec![config_path];
            self.remember_texts();
            if let Err(error) = loaded {
                self.refused(&message_of(&error));
            }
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

        for key in &self.composition.campaigns.set_aside(&read.manifest) {
            let site = site_of(
                read.locate.as_ref(),
                &config_path,
                &[Segment::from(key.as_str())],
            );
            let finding = Finding {
                range: Range::default(),
                severity: DiagnosticSeverity::INFORMATION,
                code: MANIFEST.to_owned(),
                message: self.composition.campaigns.notice(key),
                rule_site: None,
                fingerprint: None,
                specifier: None,
                fix: None,
            };
            let placed = self.manifest_finding(site, &config_path, finding);
            self.load_findings.push(placed);
        }

        match loaded {
            Ok((policy, config_path)) => {
                if let Some(baseline) = policy.config.baseline.as_deref() {
                    self.manifest.files.push(self.absolute(baseline));
                }
                self.loaded = Some(Loaded {
                    policy,
                    config_path,
                });
            }
            Err(error) => self.refused(&message_of(&error)),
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

    /// The source files under the roots, of the composed languages, as `check` walks them. A
    /// root that cannot be walked walks as empty.
    pub fn walk(&mut self) {
        self.files = list_source_files(
            Path::new(&self.repo_root),
            &self.settings.roots,
            self.composition.languages,
            &[],
        )
        .unwrap_or_default();
        let walked: HashSet<&String> = self.files.iter().collect();
        self.cache.retain(|file, _| walked.contains(file));
    }

    /// Whether the walk takes in a repo-relative file: under a root, of a composed language,
    /// and not one it ignores.
    pub fn would_walk(&self, relative: &str) -> bool {
        let under = self.settings.roots.iter().any(|root| {
            let root = root.trim_end_matches('/');
            root == "." || relative.starts_with(&format!("{root}/"))
        });
        under
            && !relative.split('/').any(|one| one == "node_modules")
            && self.composition.languages.iter().any(|language| {
                language
                    .extensions()
                    .iter()
                    .any(|extension| relative.ends_with(extension.as_str()))
                    && !language.is_ignored(relative)
            })
    }

    fn manifest_finding(
        &self,
        site: Option<ManifestSite>,
        config_path: &str,
        mut finding: Finding,
    ) -> (String, Finding) {
        let file = site
            .as_ref()
            .map_or_else(|| config_path.to_owned(), |one| one.file.clone());
        if let Some(site) = &site {
            let position = self
                .manifest_text(&site.file)
                .map(|text| LineIndex::new(text).at_line_column(site.line, site.column))
                .unwrap_or_default();
            finding.range = Range::new(position, position);
        }
        (file, finding)
    }

    /// A manifest the policy cannot be loaded from, or a tree the policy refuses: each place the
    /// message names, or each rule it lists, or the manifest's first line.
    fn refused(&mut self, message: &str) {
        let found = self.refusal_findings(message);
        self.load_findings.extend(found);
    }

    fn refusal_findings(&self, message: &str) -> Vec<(String, Finding)> {
        let Some(config_path) = self.manifest.config_path.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let error = |range: Range, code: &str, message: &str, rule_site| Finding {
            range,
            severity: DiagnosticSeverity::ERROR,
            code: code.to_owned(),
            message: message.to_owned(),
            rule_site,
            fingerprint: None,
            specifier: None,
            fix: None,
        };

        let positioned = positions_in(message);
        if !positioned.is_empty() {
            let several = positioned.len() > 1;
            for (file, line, column, said) in positioned {
                let file = if file == paths::basename(&config_path) {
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

    fn ensure_facts(&mut self) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let extractor = loaded.policy.extractor();
        for file in &self.files {
            if self.cache.contains_key(file) && !self.stale.contains(file) {
                continue;
            }
            let text = match self.open.get(file) {
                Some(open) => Some(open.clone()),
                None => std::fs::read(paths::resolve(&self.repo_root, file))
                    .ok()
                    .map(|bytes| decode_text(&bytes)),
            };
            // A file that cannot be read contributes no facts, as one that does not parse.
            let text = text.unwrap_or_default();
            let digest = digest_of(&text);
            if self
                .cache
                .get(file)
                .is_some_and(|cached| cached.digest == digest)
            {
                continue;
            }
            let facts = Rc::new(extractor.facts_of(file, &text));
            self.cache.insert(file.clone(), Cached { digest, facts });
        }
        self.stale.clear();
    }

    /// Evaluates the tree and places what it finds.
    pub fn evaluate(&mut self) {
        self.ensure_facts();
        let mut findings: BTreeMap<String, Vec<Finding>> = BTreeMap::new();
        for (file, finding) in self.load_findings.iter().cloned().chain(self.found()) {
            findings.entry(file).or_default().push(finding);
        }
        self.findings = findings;
    }

    /// What the policy finds in the tree, each finding in the file it is about.
    fn found(&self) -> Vec<(String, Finding)> {
        let Some(loaded) = &self.loaded else {
            return Vec::new();
        };
        let policy = &loaded.policy;
        let file_system = FileSystemLive::new(&self.repo_root);
        // A tree the policy refuses (ADR 3's second kind check) is said on the manifest, as
        // `check` fails with it, until the tree or the manifest changes.
        let evaluated = match evaluate_tree_through(
            policy,
            &file_system,
            &Held(&self.cache),
            self.files.clone(),
            &loaded.config_path,
            Vec::new(),
            CollectOptions::default(),
        ) {
            Ok(evaluated) => evaluated,
            Err(refused) => return self.refusal_findings(&refused.to_string()),
        };
        let findings = &evaluated.findings;
        let baselines = BaselineRepositoryLive::new(&file_system, &self.repo_root);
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
                return self.refusal_findings(&format!(
                    "ConfigInvalid: {}: {}",
                    loaded.config_path, invalid.detail
                ));
            }
        };

        let mut by_file: BTreeMap<&str, (Vec<&ReportedViolation>, Vec<&UnresolvedEdge>)> =
            BTreeMap::new();
        for violation in outcome
            .report
            .violations
            .iter()
            .filter(|one| !one.baselined)
        {
            by_file
                .entry(&violation.file)
                .or_default()
                .0
                .push(violation);
        }
        for edge in &outcome.report.unresolved {
            by_file.entry(&edge.file).or_default().1.push(edge);
        }
        let mut placed = Vec::new();
        for (file, (violations, unresolved)) in by_file {
            let text = self.text_of(file).unwrap_or_default();
            let lines = LineIndex::new(&text);
            let sites = self.sites(file, &text);
            let place = Placer {
                policy,
                file,
                sites: &sites,
                lines: &lines,
            };
            let absolute = self.absolute(file);
            for violation in violations {
                placed.push((absolute.clone(), self.violation_finding(&place, violation)));
            }
            for edge in unresolved {
                placed.push((absolute.clone(), place.unresolved(edge)));
            }
        }
        placed
    }

    fn violation_finding(&self, place: &Placer<'_, '_>, violation: &ReportedViolation) -> Finding {
        let whole = Violation {
            kind: violation.kind,
            rule_name: violation.rule_name.clone(),
            message: violation.message.clone(),
            file: violation.file.clone(),
            subject: violation.subject.clone(),
        };
        let (range, fix) = place.violation(&whole);
        Finding {
            range,
            severity: DiagnosticSeverity::ERROR,
            code: violation.rule_name.clone(),
            message: whole.formatted_message(),
            rule_site: self.rule_site(&violation.rule_name),
            fingerprint: Some(violation.fingerprint.clone()),
            specifier: None,
            fix,
        }
    }
}

/// `String(cause)` for what a load fails with, as the CLI prints it.
fn message_of(error: &LoadError) -> String {
    match error {
        LoadError::Config(one) => format!("ConfigInvalid: {one}"),
        LoadError::Pattern(one) => format!("PatternInvalid: {one}"),
        LoadError::Thrown(one) => format!("Error: {one}"),
    }
}

fn is_manifest_file(file: &str) -> bool {
    [".yaml", ".yml", ".json", ".mjs"]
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
    lines: &'p LineIndex<'p>,
}

impl Placer<'_, '_> {
    fn target_of(&self, edge: &SiteEdge) -> Option<String> {
        self.policy
            .resolver
            .resolve(self.file, &edge.specifier)
            .ok()
            .map(|target| target.path)
    }

    fn edge_to(&self, target: &str) -> Option<&SiteEdge> {
        self.sites
            .edges
            .iter()
            .find(|edge| self.target_of(edge).as_deref() == Some(target))
    }

    fn range(&self, span: crate::sites::Span) -> Range {
        self.lines.range(span.start, span.end)
    }

    fn named(&self, names: &[crate::sites::SiteName], name: &str) -> Option<Range> {
        names
            .iter()
            .find(|site| site.name == name)
            .map(|site| self.range(site.span))
    }

    /// Where a violation is shown, and the fix that applies there.
    fn violation(&self, violation: &Violation) -> (Range, Option<TextEdit>) {
        let whole = self.lines.first_line();
        let subject = violation.subject.as_deref().unwrap_or("");
        let at = match violation.kind {
            ViolationKind::Import => self.edge_to(subject).map(|edge| self.range(edge.span)),
            ViolationKind::Export => return self.export(violation, subject),
            ViolationKind::Member => self.named(&self.sites.member_sites, subject),
            ViolationKind::Surface => self.named(&self.sites.export_sites, subject),
            ViolationKind::Graph => {
                // A cycle names its files `a ↔ b`; reach names the target. Either is shown on
                // this file's edge into it, when the file imports it directly.
                subject
                    .split(" ↔ ")
                    .filter(|one| *one != self.file)
                    .find_map(|target| self.edge_to(target))
                    .map(|edge| self.range(edge.span))
            }
            ViolationKind::Structure | ViolationKind::Campaign | ViolationKind::Cargo => None,
        };
        (at.unwrap_or(whole), None)
    }

    /// An `exports` violation (`target#a,b`), on the names it is about, with the pack's rewrite
    /// when the plugin would offer it (`packages/oxlint/src/exports-rule.ts`).
    fn export(&self, violation: &Violation, subject: &str) -> (Range, Option<TextEdit>) {
        let whole = self.lines.first_line();
        let Some((target, symbols)) = subject.rsplit_once('#') else {
            return (whole, None);
        };
        let symbols: Vec<&str> = symbols.split(',').collect();
        let edge = self.sites.edges.iter().find(|edge| {
            edge.bindings
                .iter()
                .any(|binding| symbols.contains(&binding.symbol.as_str()))
                && self.target_of(edge).as_deref() == Some(target)
        });
        let Some(edge) = edge else {
            return (whole, None);
        };
        let offending: Vec<_> = edge
            .bindings
            .iter()
            .filter(|binding| symbols.contains(&binding.symbol.as_str()))
            .collect();
        let fix = self
            .policy
            .export_rules
            .iter()
            .find(|rule| rule.name == violation.rule_name)
            .and_then(|rule| rule.fix);
        let rewritable = edge.rewritable
            && fix == Some(ExportFix::SubpathNamespaceImport)
            && offending.len() == edge.bindings.len()
            && offending.iter().all(|one| one.kind == BindingKind::Named);
        if rewritable {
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
            return (range, Some(TextEdit::new(range, rewrite)));
        }
        let at = offending.first().map_or(edge.span, |binding| binding.span);
        (self.range(at), None)
    }

    fn unresolved(&self, edge: &UnresolvedEdge) -> Finding {
        let range = self
            .sites
            .edges
            .iter()
            .find(|one| one.specifier == edge.specifier)
            .map_or_else(|| self.lines.first_line(), |one| self.range(one.span));
        Finding {
            range,
            severity: DiagnosticSeverity::WARNING,
            code: UNRESOLVED.to_owned(),
            message: format!("{} does not resolve: {}", edge.specifier, edge.detail),
            rule_site: None,
            fingerprint: None,
            specifier: Some(edge.specifier.clone()),
            fix: None,
        }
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
