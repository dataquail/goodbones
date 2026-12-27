//! This host's composition of a policy: the TypeScript and Rust packs, and the campaigns and
//! cargo families as extensions. Loading itself is the core's (`load_policy_file_use_case`).

use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use goodbones_campaigns::infrastructure::campaign_functions_live::CampaignFunctionsLive;
use goodbones_campaigns::infrastructure::report_source_live::ReportSourceLive;
use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_campaigns::modules::ledgers::domain::base_side::BaseSide;
use goodbones_campaigns::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::measure_commands_live::MeasureCommandsLive;
use goodbones_campaigns::modules::ledgers::infrastructure::repositories::live::{
    LedgerStore, ObjectiveLedgersLive, PlansLive, SectorRecordsLive,
};
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::paths::{basename, resolve};
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::manifest::ManifestExtension;
use goodbones_core::modules::policy::load::LoadPolicyFileInput;
use goodbones_core::modules::policy::load::{LoadedPolicy, PolicyExtension};
use goodbones_core::modules::policy::use_cases::load_policy_file::{
    PolicyFile, load_policy_file_use_case, manifest_path_of as core_manifest_path_of,
};
use goodbones_core::modules::policy::use_cases::load_policy_value::load_policy_value_use_case;
use goodbones_core::ports::{FileSystem, Language};

use goodbones_cargo::CargoExtension;
use goodbones_js::{JsEngine, JsOptions, Quarantine};
use goodbones_rust::{RustLanguage, rust_language};
use goodbones_typescript::{Planted, TypescriptLanguage, typescript_language_over};

use crate::domain::CliFailure;
use crate::domain::manifest_files::holds_manifest;
use crate::evaluation::{Tree, family_of};
use crate::host::Host;
use crate::infrastructure::{CargoWorkspaceLive, FileSystemRecorded, WorkspaceLive};

/// The language packs this bin carries. The Rust pack reads its workspace index through the
/// file system it is handed, so it is built per tree.
pub(crate) struct Packs<'fs> {
    typescript: TypescriptLanguage,
    rust: RustLanguage<'fs>,
}

pub(crate) fn packs(file_system: &dyn FileSystem) -> Packs<'_> {
    packs_over(file_system, Planted::default())
}

/// The packs over a tree with files planted in it: `file_system` has them, and `planted` is the
/// same ones for the TypeScript resolver, which reads the disk past it.
pub(crate) fn packs_over(file_system: &dyn FileSystem, planted: Planted) -> Packs<'_> {
    Packs {
        typescript: typescript_language_over(planted),
        rust: rust_language(file_system),
    }
}

impl Packs<'_> {
    /// The packs, TypeScript first: the default of a manifest that names no language.
    pub(crate) fn languages(&self) -> [&dyn Language; 2] {
        [&self.typescript, &self.rust]
    }

    /// The workspace's manifests, read through the index the Rust pack holds.
    pub(crate) fn cargo_workspace(&self) -> CargoWorkspaceLive<'_> {
        CargoWorkspaceLive::new(self.rust.rust_extractor())
    }
}

/// The clock, in epoch milliseconds.
pub(crate) fn clock_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

/// The engine one policy load runs its JavaScript in: a module manifest and the `fn` terms. A
/// verb loads a policy once or twice, so each engine has a quarantine of its own; `browse`, which
/// lives long, hands every one the same (`JsOptions::with_quarantine`).
pub(crate) fn js_engine(host: &Host<'_>) -> JsEngine {
    JsEngine::new(js_options(host))
}

fn js_options(host: &Host<'_>) -> JsOptions {
    JsOptions::live(&host.repo_root, host.collation.locale())
}

/// The files the campaigns keep, as the verbs save them.
pub(crate) struct Ledgers<'s> {
    objectives: ObjectiveLedgersLive<'s>,
    sector_records: SectorRecordsLive<'s>,
    plans: PlansLive<'s>,
}

/// The ledgers a policy loaded its own from: under `ledger_dir`, repo-relative.
pub(crate) fn ledgers<'h>(host: &Host<'h>, ledger_dir: &str) -> Ledgers<'h> {
    let store = LedgerStore {
        file_system: host.file_system,
        repo_root: host.repo_root.as_str().into(),
        ledger_dir: ledger_dir.into(),
    };
    Ledgers {
        objectives: ObjectiveLedgersLive(store.clone()),
        sector_records: SectorRecordsLive(store.clone()),
        plans: PlansLive(store),
    }
}

impl Ledgers<'_> {
    pub(crate) fn repositories(&self) -> LedgerRepositories<'_> {
        LedgerRepositories {
            ledgers: &self.objectives,
            sector_records: &self.sector_records,
            plans: &self.plans,
        }
    }
}

/// The campaigns family as this host composes it: its reports and commands run here, and the
/// matcher the TypeScript pack's files are parsed with.
fn campaigns(host: &Host<'_>, reports: Rc<ReportSourceLive>) -> CampaignsExtension {
    CampaignsExtension::new()
        .with_reports(reports)
        .with_commands(Rc::new(MeasureCommandsLive::new(&host.repo_root)))
        .with_matcher("typescript", Rc::new(AstGrepMatcher::typescript()))
}

/// Every family this bin carries beside the core's own, the campaigns as the host composed them.
/// It is the one list of them: a load takes it, so a family added here is in each.
pub(crate) fn families(campaigns: &CampaignsExtension) -> [&dyn PolicyExtension; 2] {
    let [cargo] = families_of_rules();
    [campaigns, cargo]
}

/// Those that judge a tree by a rule, and not by a ledger: what `test` plants for.
fn families_of_rules() -> [&'static dyn PolicyExtension; 1] {
    [&CargoExtension]
}

/// The manifest without the campaigns, and their ids.
pub(crate) fn without_campaigns(manifest: &Value) -> (Value, BTreeSet<String>) {
    let fields = CampaignsExtension::new().manifest_fields();
    let object = manifest.as_object().cloned().unwrap_or_default();
    let campaigns = object.get("campaigns").and_then(Value::as_object);
    let ids = campaigns.map_or_default(|all| all.iter().map(|(id, _)| id.clone()).collect());
    let mut kept = Object::new();
    for (key, value) in object.iter() {
        if !fields.iter().any(|one| one.name == key.as_str()) {
            kept.insert(key.clone(), value.clone());
        }
    }
    (Value::Object(kept), ids)
}

/// What a policy is loaded from for a tree that is no host's own: the manifest as it was read,
/// without its campaigns, and the clock.
pub(crate) struct HeldManifest {
    pub manifest: Value,
    /// Absolute.
    pub config_path: String,
    pub now: Option<String>,
    pub clock: f64,
}

/// The policy over the tree at `repo_root`, which `file_system` and `languages` read.
pub(crate) fn load_held_policy<'h>(
    held: &HeldManifest,
    repo_root: &str,
    file_system: &dyn FileSystem,
    languages: &'h [&'h dyn Language],
) -> Result<LoadedPolicy<'h>, LoadError> {
    load_policy_value_use_case(
        &LoadPolicyFileInput {
            repo_root,
            config: Some(&held.config_path),
            languages,
            file_system,
            modules: None,
            extensions: &families_of_rules(),
            uninstalled: &[],
            screen: None,
            pinned_now: held.now.as_deref(),
            clock: held.clock,
        },
        &held.manifest,
    )
}

fn input_of<'i, 'h>(
    host: &'i Host<'h>,
    config: Option<&'i str>,
    extensions: &'i [&'i dyn PolicyExtension],
) -> LoadPolicyFileInput<'i, 'h> {
    LoadPolicyFileInput {
        repo_root: &host.repo_root,
        config,
        languages: host.languages,
        file_system: host.file_system,
        modules: None,
        extensions,
        uninstalled: &[],
        screen: None,
        pinned_now: host.now.as_deref(),
        clock: host.clock,
    }
}

/// The manifest's absolute path: named, or discovered.
pub(crate) fn manifest_path_of(
    host: &Host<'_>,
    config: Option<&str>,
) -> Result<String, CliFailure> {
    core_manifest_path_of(host.file_system, &host.repo_root, config)
        .map_err(|error| CliFailure::new(format!("ConfigInvalid: {error}")))
}

/// The policy the manifest at `config` (or the discovered one) states, with the manifest as it
/// was read.
pub(crate) fn load_policy_from_file<'h>(
    host: &Host<'h>,
    config: Option<&str>,
) -> Result<PolicyFile<'h>, CliFailure> {
    load_policy_running(host, config, js_engine(host)).policy
}

/// A load, and what is known of the manifest however it ended: what a host that loads it again
/// has to watch.
pub(crate) struct Loaded<'h> {
    pub policy: Result<PolicyFile<'h>, CliFailure>,
    /// The manifest's files the read got to, absolute, when it was refused.
    pub refused_at: Vec<String>,
    /// The manifest as it was read, when it was refused after that.
    pub refused: Option<Value>,
    engine: Rc<JsEngine>,
    reports: Rc<ReportSourceLive>,
}

impl Loaded<'_> {
    /// The modules asked for so far, whether or not each was there.
    pub(crate) fn module_files(&self) -> Vec<String> {
        self.engine.files().into_iter().map(|(at, _)| at).collect()
    }

    /// The files the `report` terms read so far, from the repository.
    pub(crate) fn report_files(&self) -> BTreeSet<String> {
        self.reports.files()
    }
}

/// [`load_policy_from_file`], for a host that watches.
pub(crate) fn load_policy_to_watch<'h>(host: &Host<'h>, quarantine: &Quarantine) -> Loaded<'h> {
    let engine = JsEngine::new(js_options(host).with_quarantine(quarantine));
    load_policy_running(host, host.config.as_deref(), engine)
}

fn load_policy_running<'h>(host: &Host<'h>, config: Option<&str>, engine: JsEngine) -> Loaded<'h> {
    let engine = Rc::new(engine);
    let functions = Rc::new(CampaignFunctionsLive::new(Rc::clone(&engine)));
    let reports = Rc::new(ReportSourceLive::new(&host.repo_root));
    let campaigns = campaigns(host, Rc::clone(&reports))
        .with_functions(Rc::<CampaignFunctionsLive>::clone(&functions));
    // The `fn` modules are imported once the manifest is read and before it is decoded, as the
    // TypeScript host imports them.
    let import_functions =
        |config_path: &str, files: &[String], manifest: &Value| -> Result<(), LoadError> {
            functions.load(config_path, files, manifest)
        };
    let loaded = load_policy_file_use_case(&LoadPolicyFileInput {
        modules: Some(engine.as_ref()),
        screen: Some(&import_functions),
        ..input_of(host, config, &families(&campaigns))
    });
    match loaded {
        Ok(read) => Loaded {
            policy: Ok(read),
            refused_at: Vec::new(),
            refused: None,
            engine,
            reports,
        },
        Err(refused) => Loaded {
            policy: Err(CliFailure::of_load(&refused.error)),
            refused_at: refused.files.into_vec(),
            refused: refused.read.map(|read| read.manifest),
            engine,
            reports,
        },
    }
}

/// What was read of a tree so far, absolute, there or not.
#[derive(Default)]
pub(crate) struct ReadSoFar {
    pub files: BTreeSet<String>,
    /// The folders whose names were read.
    pub listed: BTreeSet<String>,
    /// The paths that were looked for by the resolver alone.
    pub sought: BTreeSet<String>,
}

/// What a tree is read through, which keeps what it was asked.
pub(crate) struct Reader<'t> {
    root: &'t str,
    file_system: &'t FileSystemRecorded,
    typescript: &'t TypescriptLanguage,
    workspace: &'t WorkspaceLive<'t>,
}

impl Reader<'_> {
    /// The resolver looks for a `package.json` all the way up the disk, and in each package an
    /// import names. Those outside the repository, and what is installed, are left out; so is
    /// whatever else it only looked for out there.
    pub(crate) fn so_far(&self) -> ReadSoFar {
        let at = |one: &String| resolve(self.root, one);
        let is_ours = |one: &str| Path::new(one).starts_with(self.root);
        let is_installed = |one: &str| {
            let mut parts = Path::new(one).components();
            parts.any(|part| part.as_os_str() == "node_modules")
        };
        let is_kept =
            |one: &String| !is_installed(one) && (is_ours(one) || basename(one) != "package.json");
        let sought = self.typescript.resolver_sought().into_iter();
        let mut files: BTreeSet<String> = self.file_system.asked().iter().map(at).collect();
        files.extend(self.typescript.resolver_files().into_iter().filter(is_kept));
        files.extend(self.workspace.failed_at());
        // Each says what of its folder a strict one leaves out, there or not.
        let entered = self.workspace.entered();
        files.extend(entered.iter().map(|one| resolve(&at(one), ".gitignore")));
        ReadSoFar {
            files,
            sought: sought
                .filter(|one| !is_installed(one) && is_ours(one))
                .collect(),
            listed: self
                .file_system
                .listed()
                .iter()
                .chain(&entered)
                .map(at)
                .collect(),
        }
    }
}

/// `host` over the tree at `root` as it is now, with the packs, the file system and the walker
/// built over it afresh: nothing read before, or elsewhere, is answered from.
fn with_host_at<R>(
    host: &Host<'_>,
    root: &str,
    run: impl FnOnce(&Host<'_>, &Reader<'_>) -> R,
) -> R {
    let file_system = FileSystemRecorded::new(root);
    let packs = packs(&file_system);
    let languages = packs.languages();
    let cargo = packs.cargo_workspace();
    let workspace = WorkspaceLive::new(root, host.collation);
    let reader = Reader {
        root,
        file_system: &file_system,
        typescript: &packs.typescript,
        workspace: &workspace,
    };
    let there = Host {
        repo_root: root.to_owned(),
        languages: &languages,
        file_system: &file_system,
        workspace: &workspace,
        cargo: &cargo,
        config: host.config.clone(),
        now: host.now.clone(),
        ..*host
    };
    run(&there, &reader)
}

/// The repository as it is now, for a host that has read it before.
pub(crate) fn with_host_now<R>(
    host: &Host<'_>,
    run: impl FnOnce(&Host<'_>, &Reader<'_>) -> R,
) -> R {
    with_host_at(host, &host.repo_root, |fresh, reader| {
        let now = Host {
            repo_root: fresh.repo_root.clone(),
            config: fresh.config.clone(),
            now: fresh.now.clone(),
            clock: clock_now(),
            ..*fresh
        };
        run(&now, reader)
    })
}

/// The campaigns evaluated over another tree on disk, at `root`, through the policy it holds: the
/// packs, the file system and the walker are built over it, so nothing there is read from here. A
/// tree that holds no manifest is `None`: it has no campaigns, and the nudge judges each as added
/// since it.
pub(crate) fn evaluate_base_tree(
    host: &Host<'_>,
    root: &str,
    roots: &[String],
) -> Result<Option<BaseSide>, CliFailure> {
    let on_disk = FileSystemLive::new(root);
    if !holds_manifest(host.config.as_deref(), |name| {
        on_disk.exists(&resolve(root, name))
    }) {
        return Ok(None);
    }
    with_host_at(host, root, |there, _| {
        // A manifest named by an absolute path is this repository's, and so are the modules
        // beside it.
        let config = there.config.as_deref();
        let own = config.is_none_or(|one| Path::new(&resolve(root, one)).starts_with(root));
        let engine = js_engine(if own { there } else { host });
        let policy = load_policy_running(there, config, engine).policy?.policy;
        let tree = Tree {
            policy: &policy,
            file_system: there.file_system,
            workspace: there.workspace,
            cargo: there.cargo,
            collation: host.collation,
            roots,
        };
        let evaluations = match family_of(&policy) {
            Some(family) => tree.campaigns(family)?,
            None => Vec::new(),
        };
        Ok(Some(BaseSide::of(&evaluations)))
    })
}

/// A manifest the host holds as a value, as if it were `architecture.yaml`. It has no file for a
/// `fn` term to resolve against, so one that names a function is refused.
pub(crate) fn load_policy_from_manifest<'h>(
    host: &Host<'h>,
    manifest: &Value,
) -> Result<LoadedPolicy<'h>, LoadError> {
    let campaigns = campaigns(host, Rc::new(ReportSourceLive::new(&host.repo_root)));
    load_policy_value_use_case(&input_of(host, None, &families(&campaigns)), manifest)
}
