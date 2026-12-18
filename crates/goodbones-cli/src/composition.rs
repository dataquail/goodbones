//! This host's composition of a policy: the TypeScript and Rust packs, and the campaigns and
//! cargo families as extensions. Loading itself is the core's (`load_policy_file_use_case`).

use std::path::Path;
use std::rc::Rc;

use goodbones_campaigns::infrastructure::campaign_functions_live::CampaignFunctionsLive;
use goodbones_campaigns::infrastructure::report_source_live::ReportSourceLive;
use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_campaigns::modules::ledgers::domain::base_side::{BaseSide, EvaluatedBase};
use goodbones_campaigns::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::measure_commands_live::MeasureCommandsLive;
use goodbones_campaigns::modules::ledgers::infrastructure::repositories::live::{
    LedgerStore, ObjectiveLedgersLive, PlansLive, SectorRecordsLive,
};
use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::paths::resolve;
use goodbones_core::kernel::value::Value;
use goodbones_core::modules::policy::load::{LoadedPolicy, PolicyExtension};
use goodbones_core::modules::policy::use_cases::load_policy_file::{
    LoadPolicyFileInput, load_policy_file_use_case, load_policy_value_use_case,
    manifest_path_of as core_manifest_path_of,
};
use goodbones_core::ports::{FileSystem, Language};

use goodbones_cargo::CargoExtension;
use goodbones_js::{JsEngine, JsOptions};
use goodbones_rust::{RustLanguage, rust_language};
use goodbones_typescript::{TypescriptLanguage, typescript_language};

use crate::domain::CliFailure;
use crate::evaluation::{Tree, family_of};
use crate::host::Host;
use crate::infrastructure::{CargoWorkspaceLive, WatchedTree, WorkspaceLive};

/// The language packs this bin carries. The Rust pack reads its workspace index through the
/// file system it is handed, so it is built per tree.
pub struct Packs<'fs> {
    typescript: TypescriptLanguage,
    rust: RustLanguage<'fs>,
}

pub fn packs(file_system: &dyn FileSystem) -> Packs<'_> {
    Packs {
        typescript: typescript_language(),
        rust: rust_language(file_system),
    }
}

impl Packs<'_> {
    /// The packs, TypeScript first: the default of a manifest that names no language.
    pub fn languages(&self) -> [&dyn Language; 2] {
        [&self.typescript, &self.rust]
    }

    /// The workspace's manifests, read through the index the Rust pack holds.
    pub fn cargo_workspace(&self) -> CargoWorkspaceLive<'_> {
        CargoWorkspaceLive::new(self.rust.rust_extractor())
    }
}

/// The engine one policy load runs its JavaScript in: a module manifest and the `fn` terms. A
/// process of this bin loads a policy once or twice, so each engine has a quarantine of its own;
/// a host that lives long hands every one the same (`JsOptions::with_quarantine`).
pub fn js_engine(host: &Host<'_>) -> JsEngine {
    JsEngine::new(JsOptions::live(&host.repo_root, host.collation.locale()))
}

/// The files the campaigns keep, as the verbs save them.
pub struct Ledgers<'s> {
    ledgers: ObjectiveLedgersLive<'s>,
    sector_records: SectorRecordsLive<'s>,
    plans: PlansLive<'s>,
}

/// The ledgers a policy loaded its own from: under `ledger_dir`, repo-relative.
pub fn ledgers<'h>(host: &Host<'h>, ledger_dir: &str) -> Ledgers<'h> {
    let store = LedgerStore {
        file_system: host.file_system,
        repo_root: host.repo_root.as_str().into(),
        ledger_dir: ledger_dir.into(),
    };
    Ledgers {
        ledgers: ObjectiveLedgersLive(store.clone()),
        sector_records: SectorRecordsLive(store.clone()),
        plans: PlansLive(store),
    }
}

impl Ledgers<'_> {
    pub fn repositories(&self) -> LedgerRepositories<'_> {
        LedgerRepositories {
            ledgers: &self.ledgers,
            sector_records: &self.sector_records,
            plans: &self.plans,
        }
    }
}

/// The other programs the campaigns ask, each run in the repository.
struct Tools {
    reports: Rc<ReportSourceLive>,
    commands: Rc<MeasureCommandsLive>,
}

impl Tools {
    fn new(repo_root: &str) -> Self {
        Self {
            reports: Rc::new(ReportSourceLive::new(repo_root)),
            commands: Rc::new(MeasureCommandsLive::new(repo_root)),
        }
    }

    /// Whether any of them was not there to answer, or failed.
    fn faltered(&self) -> bool {
        self.reports.faltered() || self.commands.faltered()
    }
}

/// The campaigns family as this host composes it: its reports and commands run here, and the
/// matcher the TypeScript pack's files are parsed with.
fn campaigns(tools: &Tools) -> CampaignsExtension {
    CampaignsExtension::new()
        .with_reports(tools.reports.clone())
        .with_commands(tools.commands.clone())
        .with_matcher("typescript", Rc::new(AstGrepMatcher::typescript()))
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
pub fn manifest_path_of(host: &Host<'_>, config: Option<&str>) -> Result<String, CliFailure> {
    core_manifest_path_of(host.file_system, &host.repo_root, config)
        .map_err(|error| CliFailure::new(format!("ConfigInvalid: {error}")))
}

/// The policy the manifest at `config` (or the discovered one) states, and its absolute path.
pub fn load_policy_from_file<'h>(
    host: &Host<'h>,
    config: Option<&str>,
) -> Result<(LoadedPolicy<'h>, String), CliFailure> {
    load_policy_asking(host, config, &Tools::new(&host.repo_root), js_engine(host))
}

fn load_policy_asking<'h>(
    host: &Host<'h>,
    config: Option<&str>,
    tools: &Tools,
    engine: JsEngine,
) -> Result<(LoadedPolicy<'h>, String), CliFailure> {
    let engine = Rc::new(engine);
    let functions = Rc::new(CampaignFunctionsLive::new(Rc::clone(&engine)));
    let campaigns = campaigns(tools).with_functions(functions.clone());
    // The `fn` modules are imported once the manifest is read and before it is decoded, as the
    // TypeScript host imports them.
    let import_functions =
        |config_path: &str, files: &[String], manifest: &Value| -> Result<(), LoadError> {
            functions.load(config_path, files, manifest)
        };
    load_policy_file_use_case(&LoadPolicyFileInput {
        modules: Some(engine.as_ref()),
        screen: Some(&import_functions),
        ..input_of(host, config, &[&campaigns, &CargoExtension])
    })
    .map_err(|error| CliFailure::of_load(&error))
}

/// The campaigns evaluated over another tree on disk, at `root`, through the policy it holds: the
/// packs, the file system and the walker are built over it, so nothing there is read from here.
pub fn evaluate_base_tree(
    host: &Host<'_>,
    root: &str,
    roots: &[String],
) -> Result<EvaluatedBase, CliFailure> {
    let disk = FileSystemLive::new(root);
    let file_system = WatchedTree::new(&disk, root);
    let tools = Tools::new(root);
    let packs = packs(&file_system);
    let languages = packs.languages();
    let cargo = packs.cargo_workspace();
    let workspace = WorkspaceLive::new(root, host.collation);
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
    // A manifest named by an absolute path is this repository's, and so are the modules beside it.
    let config = there.config.as_deref();
    let own = config.is_none_or(|one| Path::new(&resolve(root, one)).starts_with(root));
    let engine = js_engine(if own { &there } else { host });
    let (policy, _) = load_policy_asking(&there, config, &tools, engine)?;
    let tree = Tree {
        policy: &policy,
        file_system: &file_system,
        workspace: &workspace,
        cargo: &cargo,
        collation: host.collation,
        roots,
    };
    let evaluations = match family_of(&policy) {
        Some(family) => tree.campaigns(family)?,
        None => Vec::new(),
    };
    Ok(EvaluatedBase {
        side: BaseSide::of(&evaluations),
        settled: own && !file_system.strayed() && !tools.faltered(),
    })
}

/// A manifest the host holds as a value, as if it were `architecture.yaml`. It has no file for a
/// `fn` term to resolve against, so one that names a function is refused.
pub fn load_policy_from_manifest<'h>(
    host: &Host<'h>,
    manifest: &Value,
) -> Result<LoadedPolicy<'h>, LoadError> {
    let campaigns = campaigns(&Tools::new(&host.repo_root));
    load_policy_value_use_case(
        &input_of(host, None, &[&campaigns, &CargoExtension]),
        manifest,
    )
}
