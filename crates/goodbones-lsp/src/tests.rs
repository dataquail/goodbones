//! The server, driven in-process over `lsp-server`'s channels, against a repository on disk.
//!
//! Parity: the set of published diagnostics equals what `check --json` reports for the same tree,
//! computed here through the same core path the CLI's `check` runs (`evaluate_tree_use_case`, then
//! `check_report_use_case`): every violation that is not baselined, by file and fingerprint, every
//! unresolved edge, by file and specifier, every stale baseline entry and unmet limit, by key, every
//! campaign hit, by file, fingerprint and whether its ledger carries it, and every campaign that
//! fails, by its id.
//! `check` is `ok` exactly when that set is empty, so the editor and `check` agree on pass/fail.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use goodbones_campaigns::infrastructure::campaign_functions_live::CampaignFunctionsLive;
use goodbones_campaigns::infrastructure::report_source_live::ReportSourceLive;
use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_campaigns::load::campaign_policy::campaigns_of;
use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_campaigns::modules::ledgers::domain::services::campaign_evaluation::{
    Readers, SeenFiles,
};
use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::campaign_failures_of;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::measure_commands_live::MeasureCommandsLive;
use goodbones_campaigns::modules::ledgers::use_cases::evaluate_campaigns::evaluate_campaigns_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::report_campaigns::{
    ReportedCampaigns, report_campaigns_use_case,
};
use goodbones_cargo::{CargoExtension, cargo_of, evaluate_manifests_use_case};
use goodbones_core::infrastructure::{
    FileSystemLive, list_entries, list_source_files, list_unreached_files,
};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::Value as ManifestValue;
use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;
use goodbones_core::modules::policy::domain::check::{CampaignsInput, CheckOutcome, ReportInput};
use goodbones_core::modules::policy::domain::report::{ReportedViolation, manifest_identity};
use goodbones_core::modules::policy::load::{LoadPolicyFileInput, PolicyExtension};
use goodbones_core::modules::policy::use_cases::check_report::check_report_use_case;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_entries::evaluate_entries_use_case;
use goodbones_core::modules::policy::use_cases::evaluate_tree::{
    FactsCache, evaluate_tree_use_case,
};
use goodbones_core::modules::policy::use_cases::load_policy_file::load_policy_file_use_case;
use goodbones_core::ports::Language;
use goodbones_js::bounds::Bounds;
use goodbones_js::infrastructure::StopwatchLive;
use goodbones_js::ports::{Console, Stopwatch};
use goodbones_js::testing::ConsoleFake;
use goodbones_js::{JsEngine, JsOptions};
use goodbones_typescript::typescript_language;
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    CodeActionOrCommand, Diagnostic, DiagnosticSeverity, FileChangeType, GotoDefinitionResponse,
    Hover, HoverContents, Position, PublishDiagnosticsParams, Range,
};
use serde_json::{Value, json};

use crate::ratchets::{Place, ratchets_of};
use crate::rust_pack::RustPack;
use crate::scripts::PATIENCE;
use crate::server::{self, Environment, SOURCE};
use crate::text::{path_of, uri_of};

pub(crate) fn write(root: &Path, file: &str, text: &str) {
    let at = root.join(file);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

/// e2e's every-family fixture, with an `exports` fix and an unresolved edge.
const MANIFEST: &str = r#"resolve:
  scopes:
    - files: ""
      language: typescript
      options:
        tsconfig: tsconfig.json
graph:
  cycles:
    - name: no-cycles
      message: These files import each other.
      within: lib/**
  orphans:
    - name: no-orphans
      message: Nothing imports this file.
      within: lib/**
      entry: [lib/main.ts]
  reach:
    - name: pure-reaches-no-adapter
      message: The pure tier reaches no adapter.
      from: src/pure/**
      to: src/adapters/**
exports:
  - name: no-factories
    message: A factory is built at a composition root.
    module: lib/**
    symbols: [makeBus]
    fix: subpath-namespace-import
tree:
  src/:
    message: src/ admits pure/, adapters/, ports/ and a view.
    imports:
      message: src/ may reach only itself.
      allow: ["src/**"]
    children:
      pure/: { layout: open, children: {} }
      adapters/: { layout: open, children: {} }
      ports/:
        message: ports/ holds a *.repository.ts beside its -live.ts.
        children:
          "*.repository.ts":
            message: A port needs its adapter.
            requires: ["{base}-live.ts"]
            members:
              - message: Port method "{name}" is not in the vocabulary.
                subject: members
                declares: [type]
                in: "*RepositoryShape"
                allow: [findOne]
          "*-live.ts": {}
      "*.view.ts":
        surface:
          - message: A view exports nothing named.
            kinds: [named]
        members:
          - message: "`{name}` puts state in the View."
            subject: calls
            match: use[A-Z]*
            allow: [useAtomValue]
"#;

const VIEW: &str =
    "import { useState } from \"./pure/react.ts\";\nexport const V = () => useState();\n";

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    // The resolver realpaths its answers; macOS's temp folder is behind a link.
    let root = dir.path().canonicalize().unwrap();
    write(
        &root,
        "tsconfig.json",
        "{\n  \"compilerOptions\": {\n    \"baseUrl\": \".\"\n  }\n}\n",
    );
    write(&root, "architecture.yaml", MANIFEST);
    write(
        &root,
        "src/pure/calc.ts",
        "import { db } from \"../adapters/db.ts\";\nexport const calc = db;\n",
    );
    write(
        &root,
        "src/pure/react.ts",
        "export const useState = () => 1;\n",
    );
    write(
        &root,
        "src/pure/broken.ts",
        "import { gone } from \"./missing.ts\";\nexport const broken = gone;\n",
    );
    write(&root, "src/adapters/db.ts", "export const db = 1;\n");
    write(
        &root,
        "src/ports/thing.repository.ts",
        "import { makeBus } from \"../../lib/bus.ts\";\nexport type ThingRepositoryShape = {\n  findOneById: () => void;\n};\nexport const bus = makeBus;\n",
    );
    write(&root, "src/ports/stray.ts", "export const stray = 1;\n");
    write(&root, "src/thing.view.ts", VIEW);
    write(
        &root,
        "lib/main.ts",
        "import { a } from \"./a.ts\";\nexport const main = a;\n",
    );
    write(
        &root,
        "lib/a.ts",
        "import { b } from \"./b.ts\";\nexport const a = b;\n",
    );
    write(
        &root,
        "lib/b.ts",
        "import { a } from \"./a.ts\";\nexport const b = a;\n",
    );
    write(&root, "lib/orphan.ts", "export const orphan = 1;\n");
    write(&root, "lib/bus.ts", "export const makeBus = () => 1;\n");
    dir
}

pub(crate) fn root_of(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().canonicalize().unwrap()
}

/// What `check --json` reports, keyed as the server's diagnostics are.
pub(crate) fn expected(root: &Path, roots: &[String]) -> BTreeSet<(String, String)> {
    let repo_root = root.to_string_lossy().into_owned();
    let file_system = FileSystemLive::new(&repo_root);
    let typescript = typescript_language();
    let rust = RustPack::new(&file_system);
    let languages: [&dyn Language; 2] = [&typescript, &rust];
    // As the CLI composes them: every program is run where it is asked for.
    let engine = Rc::new(JsEngine::new(JsOptions::live(&repo_root, None)));
    let functions = Rc::new(CampaignFunctionsLive::new(Rc::clone(&engine)));
    let import = |config_path: &str, files: &[String], manifest: &ManifestValue| {
        functions.load(config_path, files, manifest)
    };
    let family = CampaignsExtension::new()
        .with_functions(Rc::<CampaignFunctionsLive>::clone(&functions))
        .with_reports(Rc::new(ReportSourceLive::new(&repo_root)))
        .with_commands(Rc::new(MeasureCommandsLive::new(&repo_root)))
        .with_matcher("typescript", Rc::new(AstGrepMatcher::typescript()));
    let extensions: [&dyn PolicyExtension; 2] = [&family, &CargoExtension];
    let loaded = load_policy_file_use_case(&LoadPolicyFileInput {
        repo_root: &repo_root,
        config: None,
        languages: &languages,
        file_system: &file_system,
        modules: Some(engine.as_ref()),
        extensions: &extensions,
        uninstalled: &[],
        screen: Some(&import),
        pinned_now: Some(NOW),
        clock: 0.0,
    })
    .ok()
    .unwrap();
    let (policy, config_path) = (loaded.policy, loaded.config_path);
    let walked = list_source_files(root, roots, &policy.languages, &[]).unwrap();
    let mut evaluated = evaluate_tree_use_case(
        &policy,
        &file_system,
        walked.clone(),
        &config_path,
        CollectOptions::default(),
    )
    .unwrap();
    let unreached = list_unreached_files(root, roots, policy.walked_for_unread()).unwrap();
    evaluated.findings.unread = policy.unread_among(
        evaluated.files.iter().chain(&unreached),
        &evaluated.findings.unparsed,
    );
    let entries = list_entries(root, roots, &policy.structure.strict_folders(), &|folder| {
        policy.structure.refuses_unentered(folder)
    })
    .unwrap();
    let strays = evaluate_entries_use_case(&policy, &entries.found, &evaluated.files);
    evaluated.findings.violations.extend(strays);
    if let Some(cargo) = cargo_of(&policy) {
        let found = evaluate_manifests_use_case(cargo, &rust, &file_system).unwrap();
        evaluated.findings.violations.extend(found.violations);
    }

    let family = policy
        .extensions
        .iter()
        .find_map(|(_, value)| campaigns_of(value.as_ref()))
        .unwrap();
    let seen =
        list_source_files(root, roots, &policy.languages, &family.widened_extensions()).unwrap();
    let cache = FactsCache::new(&policy, &file_system);
    let collation = Collation::from_env(None, None, None);
    let evaluations = evaluate_campaigns_use_case(
        &policy,
        family,
        SeenFiles {
            walked: &walked,
            widened: &seen,
        },
        &Readers {
            text_of: &|file| cache.text_of(file),
            as_is_of: &|file| cache.text_of(file),
            facts_of: &|file| cache.facts_of(file),
            is_unparsed: &|file| cache.is_unparsed(file),
            is_unsure: &|file| cache.is_unsure(file),
            file_system: &file_system,
            collation: &collation,
        },
        &|| Ok(Vec::new()),
    )
    .unwrap();
    let campaigns = report_campaigns_use_case(family, policy.now, &evaluations);

    let manifest = manifest_identity(
        &paths::relative(&repo_root, &config_path),
        std::fs::read(&config_path).ok().as_deref(),
    );
    let outcome = check_report_use_case(
        &policy,
        &BaselineRepositoryLive::new(&file_system, &repo_root),
        &evaluated.findings,
        ReportInput {
            roots,
            files: &evaluated.files,
            manifest: &manifest,
            campaigns: &CampaignsInput {
                failures: campaigns.failures.len(),
                ..CampaignsInput::default()
            },
        },
    )
    .unwrap();
    keyed_as_diagnostics(
        &repo_root,
        &config_path,
        policy.config.baseline.as_deref(),
        &outcome,
        &campaigns,
    )
}

/// The check's findings keyed as the server's diagnostics are: by absolute file, then key.
fn keyed_as_diagnostics(
    repo_root: &str,
    config_path: &str,
    baseline: Option<&str>,
    outcome: &CheckOutcome,
    campaigns: &ReportedCampaigns<'_>,
) -> BTreeSet<(String, String)> {
    let absolute = |file: &str| paths::resolve(repo_root, file);
    let mut out: BTreeSet<(String, String)> = outcome
        .report
        .violations
        .iter()
        .filter(|one| !one.baselined)
        .map(|one| (absolute(&one.file), one.fingerprint.clone()))
        .collect();
    out.extend(
        outcome
            .report
            .unresolved
            .iter()
            .map(|one| (absolute(&one.file), format!("unresolved:{}", one.specifier))),
    );
    let ratchets = ratchets_of(outcome);
    assert_eq!(
        ratchets.len(),
        outcome.report.stale.len()
            + outcome.report.unread.len()
            + outcome.shortfalls.len()
            + outcome.overruns.len()
            + outcome.excesses.len()
    );
    let baseline = baseline.map(absolute);
    out.extend(ratchets.into_iter().map(|one| {
        let file = match one.place {
            Place::Baseline(_) => baseline.clone().unwrap(),
            Place::Manifest(_) | Place::Rule(_) => config_path.to_owned(),
        };
        (file, one.key)
    }));
    for report in &campaigns.reports {
        if !campaign_failures_of(std::slice::from_ref(report)).is_empty() {
            out.insert((config_path.to_owned(), format!("campaign/{}", report.id)));
        }
    }
    assert_eq!(outcome.report.ok, out.is_empty(), "{out:?}");
    out.extend(campaigns.hits.iter().map(|one| {
        let fingerprint = ReportedViolation::of(&one.hit.violation, false).fingerprint;
        let carried = if one.ledgered { LEDGERED } else { "" };
        (
            absolute(&one.hit.violation.file),
            format!("{carried}{fingerprint}"),
        )
    }));
    out
}

/// Marks a hit its ledger carries, which `check` passes.
pub(crate) const LEDGERED: &str = "ledgered:";

const NOW: &str = "2026-12-18T00:00:00.000Z";

/// The client end: what it last heard for each file.
pub(crate) struct Client {
    connection: Connection,
    next: i32,
    diagnostics: HashMap<String, Vec<Diagnostic>>,
    /// What the server asked to be shown.
    pub shown: Vec<String>,
    /// What it last registered under each id, less what it took back.
    pub registered: HashMap<String, Value>,
}

impl Client {
    fn take(&mut self, notification: Notification) {
        if notification.method == "textDocument/publishDiagnostics" {
            let params: PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            self.diagnostics
                .insert(path_of(&params.uri).unwrap(), params.diagnostics);
        } else if notification.method == "window/showMessage" {
            let message = notification.params["message"].as_str().unwrap();
            self.shown.push(message.to_owned());
        }
    }

    fn registration(&mut self, request: &Request) {
        let id = |one: &Value| one["id"].as_str().unwrap().to_owned();
        for one in request.params["registrations"]
            .as_array()
            .into_iter()
            .flatten()
        {
            self.registered
                .insert(id(one), one["registerOptions"].clone());
        }
        for one in request.params["unregisterations"]
            .as_array()
            .into_iter()
            .flatten()
        {
            self.registered.remove(&id(one));
        }
    }

    pub(crate) fn request(&mut self, method: &str, params: Value) -> Response {
        self.next += 1;
        let id = RequestId::from(self.next);
        self.connection
            .sender
            .send(Message::Request(Request::new(
                id.clone(),
                method.to_owned(),
                params,
            )))
            .unwrap();
        loop {
            match self.connection.receiver.recv().unwrap() {
                Message::Response(response) if response.id == id => return response,
                Message::Notification(notification) => self.take(notification),
                Message::Request(request) => {
                    // `client/registerCapability`, or its opposite: accept it.
                    self.registration(&request);
                    self.connection
                        .sender
                        .send(Message::Response(Response::new_ok(request.id, Value::Null)))
                        .unwrap();
                }
                Message::Response(_) => {}
            }
        }
    }

    pub(crate) fn notify(&self, method: &str, params: Value) {
        self.connection
            .sender
            .send(Message::Notification(Notification::new(
                method.to_owned(),
                params,
            )))
            .unwrap();
    }

    /// Waits until the server has handled everything sent before: it evaluates and publishes
    /// before it answers any request.
    pub(crate) fn sync(&mut self) {
        let _ = self.request("goodbones/sync", Value::Null);
    }

    /// Every violation and unresolved edge published, keyed as [`expected`] keys them.
    pub(crate) fn published(&self) -> BTreeSet<(String, String)> {
        let mut out = BTreeSet::new();
        for (file, diagnostics) in &self.diagnostics {
            for diagnostic in diagnostics {
                let Some(data) = &diagnostic.data else {
                    continue;
                };
                if let Some(fingerprint) = data.get("fingerprint").and_then(Value::as_str) {
                    let carried = if data.get("ledgered").is_some() {
                        LEDGERED
                    } else {
                        ""
                    };
                    out.insert((file.clone(), format!("{carried}{fingerprint}")));
                }
                if let Some(specifier) = data.get("specifier").and_then(Value::as_str) {
                    out.insert((file.clone(), format!("unresolved:{specifier}")));
                }
                if let Some(ratchet) = data.get("ratchet").and_then(Value::as_str) {
                    out.insert((file.clone(), ratchet.to_owned()));
                }
            }
        }
        out
    }

    pub(crate) fn at(&self, root: &Path, file: &str) -> &[Diagnostic] {
        self.diagnostics
            .get(&root.join(file).to_string_lossy().into_owned())
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn uri(root: &Path, file: &str) -> String {
        uri_of(&root.join(file).to_string_lossy())
            .unwrap()
            .as_str()
            .to_owned()
    }
}

/// Runs the server over `root`, hands the client to `body`, and shuts the server down.
pub(crate) fn serve(root: &Path, roots: &[&str], body: impl FnOnce(&mut Client)) {
    serve_with(root, &json!({ "roots": roots }), body);
}

pub(crate) fn serve_with(root: &Path, options: &Value, body: impl FnOnce(&mut Client)) {
    let watched = json!({ "dynamicRegistration": true });
    serve_as(root, options, &watched, body);
}

/// `watched` is what the client says it can do with files it is asked to watch.
pub(crate) fn serve_as(
    root: &Path,
    options: &Value,
    watched: &Value,
    body: impl FnOnce(&mut Client),
) {
    serve_scripted(root, options, watched, JavaScript::default(), body);
}

/// What the server runs the policy's JavaScript with.
pub(crate) struct JavaScript {
    pub bounds: Bounds,
    pub patience: Duration,
    pub console: Arc<dyn Console>,
    pub stopwatch: Arc<dyn Stopwatch>,
}

impl Default for JavaScript {
    fn default() -> Self {
        Self {
            bounds: Bounds::default(),
            patience: PATIENCE,
            console: Arc::new(ConsoleFake::default()),
            stopwatch: Arc::new(StopwatchLive),
        }
    }
}

pub(crate) fn serve_scripted(
    root: &Path,
    options: &Value,
    watched: &Value,
    javascript: JavaScript,
    body: impl FnOnce(&mut Client),
) {
    let JavaScript {
        bounds,
        patience,
        console,
        stopwatch,
    } = javascript;
    let (server_end, client_end) = Connection::memory();
    std::thread::scope(|scope| {
        let server = scope.spawn(move || {
            server::run(
                &server_end,
                Environment {
                    cwd: String::new(),
                    config: None,
                    now: Some(NOW.to_owned()),
                    clock: || 0.0,
                    collation: Collation::from_env(None, None, None),
                    bounds,
                    patience,
                    console,
                    stopwatch,
                },
            )
        });
        let mut client = Client {
            connection: client_end,
            next: 0,
            diagnostics: HashMap::new(),
            shown: Vec::new(),
            registered: HashMap::new(),
        };
        let initialized = client.request(
            "initialize",
            json!({
                "capabilities": {
                    "workspace": { "didChangeWatchedFiles": watched },
                },
                "workspaceFolders": [{
                    "uri": uri_of(&root.to_string_lossy()).unwrap().as_str(),
                    "name": "fixture",
                }],
                "initializationOptions": options,
            }),
        );
        assert!(initialized.response_result.is_ok(), "{initialized:?}");
        client.notify("initialized", json!({}));
        client.sync();

        body(&mut client);

        let _ = client.request("shutdown", Value::Null);
        client.notify("exit", Value::Null);
        server.join().unwrap().unwrap();
    });
}

pub(crate) fn watched(client: &Client, root: &Path, file: &str, change: FileChangeType) {
    client.notify(
        "workspace/didChangeWatchedFiles",
        json!({ "changes": [{ "uri": Client::uri(root, file), "type": change }] }),
    );
}

const ROOTS: [&str; 2] = ["src", "lib"];

pub(crate) fn owned(roots: &[&str]) -> Vec<String> {
    roots.iter().map(|one| (*one).to_owned()).collect()
}

#[test]
fn publishes_what_check_reports_over_every_family() {
    let dir = fixture();
    let root = root_of(&dir);
    // One violation carried by the baseline: it is not published, as `check` does not fail on it.
    let mut manifest = MANIFEST.replace("graph:\n", "baseline: baseline.json\ngraph:\n");
    manifest.push('\n');
    write(&root, "architecture.yaml", &manifest);
    write(
        &root,
        "baseline.json",
        "{\n  \"version\": 1,\n  \"entries\": [\n    \"graph|no-orphans|lib/orphan.ts|\"\n  ]\n}\n",
    );
    let expected = expected(&root, &owned(&ROOTS));
    assert!(expected.len() >= 10, "{expected:?}");
    assert!(!expected.iter().any(|(_, key)| key.contains("no-orphans")));

    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);

        // Each violation carries its rule, and points at the manifest node that states it.
        let view = client.at(&root, "src/thing.view.ts");
        let surface = view
            .iter()
            .find(|one| one.message.starts_with("[src/*.view.ts/surface-0]"))
            .unwrap();
        assert_eq!(surface.source.as_deref(), Some(SOURCE));
        assert_eq!(surface.range.start.line, 1);
        let related = surface.related_information.as_ref().unwrap();
        let stated = &related[0].location;
        assert_eq!(
            path_of(&stated.uri).unwrap(),
            root.join("architecture.yaml").to_string_lossy()
        );
        let lines: Vec<&str> = manifest.lines().collect();
        // The rule is the node's first `surface` entry.
        assert!(
            lines[stated.range.start.line as usize].contains("A view exports nothing named."),
            "{:?}",
            lines[stated.range.start.line as usize]
        );

        // A graph finding is shown on the edge it names; an unresolved edge on its import.
        let cycle = client
            .at(&root, "lib/a.ts")
            .iter()
            .find(|one| one.message.starts_with("[no-cycles]"))
            .unwrap();
        assert_eq!(
            (cycle.range.start.line, cycle.range.start.character),
            (0, 0)
        );
        assert!(cycle.range.end.character > 20);
        let broken = &client.at(&root, "src/pure/broken.ts");
        assert!(
            broken
                .iter()
                .any(|one| one.severity == Some(DiagnosticSeverity::WARNING))
        );
    });
}

#[test]
fn a_name_on_a_file_key_is_published_as_check_reports_it() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }], unresolved: off }\n\
         tree:\n  src/ports/:\n    layout: open\n    name: { regex: \"^[a-z.]+$\", whole: true }\n    children:\n      \"*.repository.ts\": { name: PascalCase }\n      \"stray.ts\": { name: off }\n",
    );
    let expected = expected(&root, &owned(&ROOTS));
    assert_eq!(expected.len(), 1, "{expected:?}");
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/ports/thing.repository.ts");
        assert!(
            shown[0]
                .message
                .starts_with("[src-ports/*.repository.ts/naming]")
        );
    });
}

#[test]
fn an_edit_moves_the_diagnostics_without_touching_the_disk() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        let uri = Client::uri(&root, "src/thing.view.ts");
        assert_eq!(client.at(&root, "src/thing.view.ts").len(), 2);
        client.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": uri, "languageId": "typescript", "version": 1, "text": VIEW } }),
        );
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{ "text": "export default 1;\n" }],
            }),
        );
        client.sync();
        assert!(client.at(&root, "src/thing.view.ts").is_empty());
        assert_eq!(
            std::fs::read_to_string(root.join("src/thing.view.ts")).unwrap(),
            VIEW
        );

        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert_eq!(client.at(&root, "src/thing.view.ts").len(), 2);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_manifest_change_reloads_the_policy_and_a_broken_one_is_shown_where_it_breaks() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        let had_export = |client: &Client| {
            client
                .published()
                .iter()
                .any(|(_, key)| key.starts_with("export|no-factories"))
        };
        assert!(had_export(client));

        let without = MANIFEST.replace("    symbols: [makeBus]\n", "    symbols: [makeNothing]\n");
        write(&root, "architecture.yaml", &without);
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        let manifest = client.at(&root, "architecture.yaml");
        // Either the rule is gone or the manifest says why it does not load; here it loads.
        assert!(
            manifest
                .iter()
                .all(|one| one.severity != Some(DiagnosticSeverity::ERROR)),
            "{manifest:?}"
        );
        assert!(!had_export(client));
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        // A manifest that does not decode: an error at the line, and no stale source findings.
        let broken = MANIFEST.replace(
            "    within: lib/**\n  orphans:",
            "    within: 7\n  orphans:",
        );
        write(&root, "architecture.yaml", &broken);
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        let errors: Vec<&Diagnostic> = client
            .at(&root, "architecture.yaml")
            .iter()
            .filter(|one| one.severity == Some(DiagnosticSeverity::ERROR))
            .collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let line = broken
            .lines()
            .nth(errors[0].range.start.line as usize)
            .unwrap();
        assert!(line.contains("within: 7"), "{line:?} {:?}", errors[0]);
        assert!(client.published().is_empty());

        write(&root, "architecture.yaml", MANIFEST);
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_rule_that_does_not_report_its_probe_is_shown_on_its_node() {
    let dir = fixture();
    let root = root_of(&dir);
    // A members rule whose authored probe declares no site of the name it is about.
    let vacuous = MANIFEST.replace(
        "                allow: [findOne]\n",
        "                allow: [findOne]\n                probe:\n                  source: \"export const x = 1;\"\n                  name: findOneById\n",
    );
    write(&root, "architecture.yaml", &vacuous);
    serve(&root, &ROOTS, |client| {
        let errors: Vec<&Diagnostic> = client
            .at(&root, "architecture.yaml")
            .iter()
            .filter(|one| one.severity == Some(DiagnosticSeverity::ERROR))
            .collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let line = vacuous
            .lines()
            .nth(errors[0].range.start.line as usize)
            .unwrap();
        assert!(
            line.contains("- message: Port method"),
            "{line:?} {:?}",
            errors[0].message
        );
    });
}

#[test]
fn a_deleted_file_clears_its_diagnostics_and_moves_the_graph() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        let cycles = |client: &Client| {
            client
                .published()
                .iter()
                .any(|(_, key)| key.starts_with("graph|no-cycles"))
        };
        assert!(cycles(client));
        std::fs::remove_file(root.join("lib/b.ts")).unwrap();
        watched(client, &root, "lib/b.ts", FileChangeType::DELETED);
        client.sync();
        assert!(client.at(&root, "lib/b.ts").is_empty());
        assert!(!cycles(client));
        let now = client.published();
        assert_eq!(now, expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_baseline_written_since_is_read() {
    let dir = fixture();
    let root = root_of(&dir);
    let manifest = MANIFEST.replace("graph:\n", "baseline: baseline.json\ngraph:\n");
    write(&root, "architecture.yaml", &manifest);
    serve(&root, &ROOTS, |client| {
        assert!(!client.at(&root, "lib/orphan.ts").is_empty());
        write(
            &root,
            "baseline.json",
            "{\n  \"version\": 1,\n  \"entries\": [\n    \"graph|no-orphans|lib/orphan.ts|\"\n  ]\n}\n",
        );
        watched(client, &root, "baseline.json", FileChangeType::CREATED);
        client.sync();
        assert!(client.at(&root, "lib/orphan.ts").is_empty());
    });
}

#[test]
fn hover_explains_definition_goes_to_the_rule_and_the_fix_is_offered() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        let calc = Client::uri(&root, "src/pure/calc.ts");
        let hover = client.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": calc }, "position": { "line": 0, "character": 25 } }),
        );
        let hover: Hover = serde_json::from_value(hover.response_result.unwrap()).unwrap();
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markdown")
        };
        assert!(
            markup
                .value
                .contains("`../adapters/db.ts` → `src/adapters/db.ts` (local)")
        );
        assert!(markup.value.contains("`src/imports`"), "{}", markup.value);
        assert!(markup.value.contains("pure-reaches-no-adapter"));

        let view = Client::uri(&root, "src/thing.view.ts");
        let definition = client.request(
            "textDocument/definition",
            json!({ "textDocument": { "uri": view }, "position": { "line": 1, "character": 14 } }),
        );
        let definition: GotoDefinitionResponse =
            serde_json::from_value(definition.response_result.unwrap()).unwrap();
        let locations = match definition {
            GotoDefinitionResponse::Scalar(one) => vec![one],
            GotoDefinitionResponse::Array(many) => many,
            GotoDefinitionResponse::Link(_) => panic!("links"),
        };
        let lines: Vec<&str> = MANIFEST.lines().collect();
        let stated: Vec<&str> = locations
            .iter()
            .map(|one| lines[one.range.start.line as usize].trim())
            .collect();
        assert!(
            stated
                .iter()
                .any(|one| one.contains("A view exports nothing named.")),
            "{stated:?}"
        );

        let repository = Client::uri(&root, "src/ports/thing.repository.ts");
        let actions = client.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": repository },
                "range": { "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 3 } },
                "context": { "diagnostics": [] },
            }),
        );
        let actions: Vec<CodeActionOrCommand> =
            serde_json::from_value(actions.response_result.unwrap()).unwrap();
        assert_eq!(actions.len(), 1, "{actions:?}");
        let CodeActionOrCommand::CodeAction(action) = &actions[0] else {
            panic!("an action")
        };
        let edits: Vec<_> = action
            .edit
            .as_ref()
            .unwrap()
            .changes
            .as_ref()
            .unwrap()
            .values()
            .flatten()
            .collect();
        assert_eq!(
            edits[0].new_text,
            "import * as makeBus from \"../../lib/bus.ts/makeBus\";"
        );
        assert_eq!(edits[0].range.start.line, 0);
        assert_eq!(edits[0].range.start.character, 0);
    });
}

/// What git would not hold of a folder of the repository: built, installed or downloaded.
#[cfg(unix)]
const NOT_SOURCES: [&str; 3] = ["node_modules", "build", ".astro"];

#[cfg(unix)]
fn copy_of_sources(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let (at, name) = entry.map(|one| (one.path(), one.file_name())).unwrap();
        if !at.is_dir() {
            std::fs::copy(&at, to.join(name)).unwrap();
        } else if NOT_SOURCES.iter().all(|one| name != *one) {
            copy_of_sources(&at, &to.join(name));
        }
    }
}

/// The repository has no finding, so one is planted in each of its languages: two empty answers
/// would agree about anything.
#[cfg(unix)]
#[test]
fn publishes_what_check_reports_over_this_repository_in_both_its_languages() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    for folder in ["crates", "browser", ".architecture-campaigns"] {
        copy_of_sources(&workspace.join(folder), &root.join(folder));
    }
    for file in [
        "architecture.yaml",
        "Cargo.toml",
        "Cargo.lock",
        "tsconfig.base.json",
    ] {
        std::fs::copy(workspace.join(file), root.join(file)).unwrap();
    }
    // The page's imports resolve through its installed packages.
    for packages in ["node_modules", "browser/node_modules"] {
        std::os::unix::fs::symlink(workspace.join(packages), root.join(packages)).unwrap();
    }
    let planted = [
        (
            "crates/goodbones-core/src/kernel/planted.rs",
            "use crate::infrastructure::FileSystemLive;\n",
        ),
        (
            "browser/src/components/campaigns/planted.ts",
            "import { useFeed } from \"../lib/data.js\";\nexport const planted = useFeed;\n",
        ),
    ];
    for (file, text) in planted {
        write(&root, file, text);
    }

    let roots = ["crates", "browser"];
    let expected = expected(&root, &owned(&roots));
    for (file, _) in planted {
        let at = root.join(file).to_string_lossy().into_owned();
        assert!(expected.iter().any(|(file, _)| *file == at), "{expected:?}");
    }
    serve(&root, &roots, |client| {
        assert_eq!(client.published(), expected);
        // Every rule a violation names is placed in the manifest.
        for (file, diagnostics) in &client.diagnostics {
            for diagnostic in diagnostics {
                if diagnostic
                    .data
                    .as_ref()
                    .is_some_and(|one| one.get("fingerprint").is_some())
                {
                    assert!(
                        diagnostic.related_information.is_some(),
                        "{file}: {diagnostic:?}"
                    );
                }
            }
        }

        // Without them there is nothing to say, of the load either.
        for (file, _) in planted {
            std::fs::remove_file(root.join(file)).unwrap();
            watched(client, &root, file, FileChangeType::DELETED);
        }
        client.sync();
        // But for what the ledger of a campaign holds, which is owed and no finding.
        let said: Vec<_> = client
            .diagnostics
            .values()
            .flatten()
            .filter(|one| {
                !matches!(&one.code, Some(lsp_types::NumberOrString::String(rule))
                    if rule.starts_with("campaign/") && one.severity != Some(DiagnosticSeverity::ERROR))
            })
            .collect();
        assert!(said.is_empty(), "{said:?}");
    });
}

#[test]
fn a_stale_baseline_entry_and_an_unmet_limit_fail_as_check_fails() {
    let dir = fixture();
    let root = root_of(&dir);
    // lib/ is under no import rule, so imports coverage is under a floor of 1.
    let manifest = MANIFEST.replace(
        "graph:\n",
        "baseline: baseline.json\nlimits:\n  coverage: { imports: 1 }\ngraph:\n",
    );
    write(&root, "architecture.yaml", &manifest);
    let entries = "{\n  \"version\": 1,\n  \"entries\": [\n    \"graph|no-orphans|lib/orphan.ts|\",\n    \"graph|no-orphans|lib/fixed.ts|\"\n  ]\n}\n";
    write(&root, "baseline.json", entries);
    let expected = expected(&root, &owned(&ROOTS));
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);

        let stale = client.at(&root, "baseline.json");
        assert_eq!(stale.len(), 1, "{stale:?}");
        assert_eq!(stale[0].severity, Some(DiagnosticSeverity::ERROR));
        let line = entries
            .lines()
            .nth(stale[0].range.start.line as usize)
            .unwrap();
        assert!(line.contains("lib/fixed.ts"), "{line:?}");

        let lines: Vec<&str> = manifest.lines().collect();
        let limit = client
            .at(&root, "architecture.yaml")
            .iter()
            .find(|one| one.message.starts_with("coverage is below the floor"))
            .unwrap();
        assert!(
            lines[limit.range.start.line as usize].contains("coverage: { imports: 1 }"),
            "{limit:?}"
        );
    });
}

#[test]
fn a_manifest_include_that_does_not_read_is_shown_in_it_and_mended_from_outside() {
    let dir = fixture();
    let root = root_of(&dir);
    let exports = "  - name: no-factories\n    message: A factory is built at a composition root.\n    module: lib/**\n    symbols: [makeBus]\n    fix: subpath-namespace-import\n";
    let included = "- name: no-factories\n  message: A factory is built at a composition root.\n  module: lib/**\n  symbols: [makeBus]\n  fix: subpath-namespace-import\n";
    let manifest = MANIFEST.replace(
        &format!("exports:\n{exports}"),
        "exports:\n  include: rules/exports.yaml\n",
    );
    assert_ne!(manifest, MANIFEST);
    write(&root, "architecture.yaml", &manifest);
    let errors = |client: &Client, file: &str| -> Vec<Diagnostic> {
        client
            .at(&root, file)
            .iter()
            .filter(|one| one.severity == Some(DiagnosticSeverity::ERROR))
            .cloned()
            .collect()
    };
    serve(&root, &ROOTS, |client| {
        // The include names a file that is not there: said on the manifest, at the key that
        // holds the include, where the core places it.
        let missing = errors(client, "architecture.yaml");
        assert_eq!(missing.len(), 1, "{missing:?}");
        let line = manifest
            .lines()
            .nth(missing[0].range.start.line as usize)
            .unwrap();
        assert_eq!(line, "exports:", "{:?}", missing[0].message);
        assert!(missing[0].message.contains("rules/exports.yaml"));

        // Written from outside the editor, and not parsing: said in the included file, at its
        // line, and not on the manifest's line of the same number.
        let broken = included.replace("  module: lib/**\n", "  module: [lib/**\n");
        write(&root, "rules/exports.yaml", &broken);
        watched(client, &root, "rules/exports.yaml", FileChangeType::CREATED);
        client.sync();
        assert!(errors(client, "architecture.yaml").is_empty());
        let unparsed = errors(client, "rules/exports.yaml");
        assert!(!unparsed.is_empty(), "{:?}", client.diagnostics);
        assert!((unparsed[0].range.start.line as usize) < included.lines().count());

        // Mended from outside: the policy loads again.
        write(&root, "rules/exports.yaml", included);
        watched(client, &root, "rules/exports.yaml", FileChangeType::CHANGED);
        client.sync();
        assert!(errors(client, "rules/exports.yaml").is_empty());
        assert!(errors(client, "architecture.yaml").is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn the_same_finding_twice_in_a_file_is_shown_at_each_site() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        "src/thing.view.ts",
        "import { useState } from \"./pure/react.ts\";\nexport const V = () => useState();\n\nexport const W = () => useState();\n",
    );
    write(
        &root,
        "src/pure/broken.ts",
        "import { gone } from \"./missing.ts\";\nimport { left } from \"./missing.ts\";\nexport const broken = [gone, left];\n",
    );
    serve(&root, &ROOTS, |client| {
        let lines = |file: &str, code: &str| -> Vec<u32> {
            let mut out: Vec<u32> = client
                .at(&root, file)
                .iter()
                .filter(|one| one.code == Some(lsp_types::NumberOrString::String(code.to_owned())))
                .map(|one| one.range.start.line)
                .collect();
            out.sort_unstable();
            out
        };
        assert_eq!(
            lines("src/thing.view.ts", "src/*.view.ts/members-0"),
            vec![1, 3]
        );
        // `check` reports a specifier that does not resolve once per file; it is shown on each
        // import of it.
        assert_eq!(lines("src/pure/broken.ts", "unresolved"), vec![0, 1]);
    });
}

#[test]
fn a_file_that_owes_another_is_shown_with_the_entry_that_asks_for_it() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }], unresolved: off }\n\
         tree:\n  src/:\n    layout: open\n    requires:\n\
         \x20     - { message: A port owes a page., files: \"ports/{port}.repository.ts\", paths: [\"docs/{port}.md\"] }\n\
         \x20     - { id: adapter, message: A port owes its adapter., files: \"ports/{port}.repository.ts\", paths: [\"{dir}/{port}-live.ts\"] }\n",
    );
    let expected = expected(&root, &owned(&ROOTS));
    assert_eq!(expected.len(), 2, "{expected:?}");
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);
        let port = "src/ports/thing.repository.ts";
        let mut stated: Vec<(String, u32)> = client
            .at(&root, port)
            .iter()
            .map(|one| {
                let entry = &one.related_information.as_ref().unwrap()[0].location;
                (one.message.clone(), entry.range.start.line)
            })
            .collect();
        stated.sort();
        assert!(stated[0].0.starts_with("[adapter]"), "{stated:?}");
        assert!(stated[1].0.starts_with("[src/requires-0]"), "{stated:?}");
        assert_eq!((stated[0].1, stated[1].1), (6, 5));

        let hover = client.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": Client::uri(&root, port) }, "position": { "line": 0, "character": 25 } }),
        );
        let hover: Hover = serde_json::from_value(hover.response_result.unwrap()).unwrap();
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markdown")
        };
        assert!(
            markup
                .value
                .contains("- `src/ports/thing-live.ts`, by `adapter`: A port owes its adapter."),
            "{}",
            markup.value
        );

        // The adapter appears, and the finding goes.
        write(&root, "src/ports/thing-live.ts", "export {};\n");
        watched(
            client,
            &root,
            "src/ports/thing-live.ts",
            FileChangeType::CREATED,
        );
        client.sync();
        assert_eq!(client.at(&root, port).len(), 1);
    });
}

#[test]
fn entries_that_share_an_id_are_one_finding_shown_at_each_site_with_the_entry_that_made_it() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }], unresolved: off }\n\
         tree:\n  src/:\n    layout: open\n    members:\n\
         \x20     - { id: no-hooks, message: No hooks., subject: calls, match: \"zz*\" }\n\
         \x20     - { id: no-hooks, message: No hooks., subject: calls, match: \"use*\" }\n",
    );
    write(
        &root,
        "src/thing.view.ts",
        "import { useState } from \"./pure/react.ts\";\nexport const V = () => useState();\n\nexport const W = () => useState();\n",
    );
    let expected = expected(&root, &owned(&ROOTS));
    assert_eq!(expected.len(), 1, "{expected:?}");
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/thing.view.ts");
        let mut lines: Vec<u32> = shown.iter().map(|one| one.range.start.line).collect();
        lines.sort_unstable();
        assert_eq!(lines, [1, 3]);
        for one in shown {
            let stated = &one.related_information.as_ref().unwrap()[0].location;
            assert_eq!(stated.range.start.line, 6, "the entry that matches");
        }
    });
}

pub(crate) fn errors_at(client: &Client, root: &Path, file: &str) -> Vec<Diagnostic> {
    client
        .at(root, file)
        .iter()
        .filter(|one| one.severity == Some(DiagnosticSeverity::ERROR))
        .cloned()
        .collect()
}

pub(crate) fn opened(client: &Client, uri: &str, text: &str) {
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "typescript", "version": 1, "text": text } }),
    );
}

#[cfg(unix)]
#[test]
fn what_the_walk_cannot_read_is_said_and_the_rest_is_still_evaluated() {
    let dir = fixture();
    let root = root_of(&dir);
    let rest = expected(&root, &owned(&ROOTS));
    std::os::unix::fs::symlink("/nowhere/x", root.join("src/dangling")).unwrap();
    serve(&root, &["src", "lib", "apps"], |client| {
        assert_eq!(client.published(), rest);
        let said = errors_at(client, &root, "architecture.yaml");
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].message.contains("ENOENT"));
        assert!(said[0].message.contains("/apps'"));
        assert!(said[1].message.contains("/src/dangling'"));

        // Either mended from outside, the folder by an event that names only it.
        std::fs::remove_file(root.join("src/dangling")).unwrap();
        watched(client, &root, "src/dangling", FileChangeType::DELETED);
        std::fs::create_dir(root.join("apps")).unwrap();
        watched(client, &root, "apps", FileChangeType::CREATED);
        client.sync();
        assert!(errors_at(client, &root, "architecture.yaml").is_empty());
    });
}

#[cfg(unix)]
#[test]
fn a_repository_opened_through_a_link_is_evaluated_as_it_is_and_named_as_opened() {
    let dir = fixture();
    let root = root_of(&dir);
    let beside = tempfile::tempdir().unwrap();
    let link = root_of(&beside).join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let (real, named) = (root.to_string_lossy(), link.to_string_lossy());
    let expected: BTreeSet<(String, String)> = expected(&root, &owned(&ROOTS))
        .into_iter()
        .map(|(file, key)| (file.replacen(&*real, &named, 1), key))
        .collect();
    serve(&link, &ROOTS, |client| {
        assert_eq!(client.published(), expected);
        // The related location is named so too, and a document opened by that name is the file.
        let view = &client.at(&link, "src/thing.view.ts")[0];
        let stated = &view.related_information.as_ref().unwrap()[0].location;
        assert!(path_of(&stated.uri).unwrap().starts_with(&*named));
        opened(
            client,
            &Client::uri(&link, "src/thing.view.ts"),
            "export default 1;\n",
        );
        client.sync();
        assert!(client.at(&link, "src/thing.view.ts").is_empty());
    });
}

#[test]
fn a_site_the_rule_does_not_report_is_not_where_its_finding_is_shown() {
    let dir = fixture();
    let root = root_of(&dir);
    // `useState` is declared before it is called, and the rule is about calls; a default export
    // and an allowed kind stand before the named one.
    write(
        &root,
        "src/thing.view.ts",
        "type Port = { useState(): void };\nimport { useState } from \"./pure/react.ts\";\nconst a = useState();\n\nconst b = useState();\nexport default [a, b] as unknown as Port;\n",
    );
    serve(&root, &ROOTS, |client| {
        let lines: Vec<u32> = client
            .at(&root, "src/thing.view.ts")
            .iter()
            .filter(|one| one.message.contains("puts state in the View"))
            .map(|one| one.range.start.line)
            .collect();
        assert_eq!(lines, [2, 4]);
    });
}

#[test]
fn a_name_built_from_a_capture_is_shown_at_the_site_that_breaks_it() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }], unresolved: off }\n\
         tree:\n  \"src/{module}/\":\n    layout: open\n    surface:\n\
         \x20     - { id: root, message: \"Not `{name}`.\", match: \"*Root\", allow: \"{module|pascal}Root\" }\n\
         \x20   members:\n\
         \x20     - { id: reset, message: No resets., subject: calls, match: \"{module|camel}Reset\" }\n",
    );
    write(
        &root,
        "src/todo_item/root.ts",
        "declare const f: () => void;\nexport class TodoItemRoot {}\nexport class TagRoot {}\nexport const otherReset = f, todoItemReset = f;\notherReset();\ntodoItemReset();\n",
    );
    let expected = expected(&root, &owned(&ROOTS));
    assert_eq!(expected.len(), 2, "{expected:?}");
    serve(&root, &ROOTS, |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/todo_item/root.ts");
        let mut lines: Vec<u32> = shown.iter().map(|one| one.range.start.line).collect();
        lines.sort_unstable();
        assert_eq!(lines, [2, 5]);
    });
}

#[test]
fn an_item_and_a_name_in_test_code_are_shown_where_they_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree:\n  \"src/\":\n    layout: open\n    surface:\n\
         \x20     - { id: only-uses, message: \"Not `{name}`.\", itemsNot: [use], tests: true }\n\
         \x20   members:\n\
         \x20     - { id: no-calls, message: No calls., subject: calls, kinds: [method], tests: true }\n",
    );
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(
        &root,
        "src/lib.rs",
        "pub use std::fmt;\n\nimpl Zz {}\n#[cfg(test)]\nmod tests {\n    fn f() {\n        g();\n        x.h();\n    }\n}\n",
    );
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 3, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/lib.rs");
        let mut lines: Vec<u32> = shown.iter().map(|one| one.range.start.line).collect();
        lines.sort_unstable();
        assert_eq!(lines, [2, 4, 7]);
    });
}

#[test]
fn a_keyword_and_an_attribute_are_shown_where_they_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree:\n  \"src/\":\n    layout: open\n    members:\n\
         \x20     - { id: no-unsafe, message: No., subject: keywords, match: unsafe, tests: true }\n\
         \x20     - { id: doc-alone, message: No., subject: attributes, allow: doc, files: \"*.rs\", except: src/main.rs }\n",
    );
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(
        &root,
        "src/lib.rs",
        "/// Doc.\n#[a::b]\nfn f() {}\nmacro_rules! m {\n    () => { unsafe {} };\n}\n",
    );
    write(&root, "src/main.rs", "#[a]\nfn main() {}\n");
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 2, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/lib.rs");
        let mut starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        starts.sort_unstable();
        assert_eq!(starts, [(1, 2), (4, 12)]);
    });
}

/// The finding of a value comes after those of the calls of that name, wherever each is written.
#[test]
fn a_value_and_a_call_of_one_name_are_each_shown_where_they_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree:\n  \"src/\":\n    layout: open\n    members:\n\
         \x20     - { message: No., subject: calls, kinds: [method, path, macro, value], match: unwrap, files: a.rs }\n\
         \x20     - { message: No., subject: calls, match: unwrap, files: b.rs }\n",
    );
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    let text = "fn f() {\n    x.map(Option::unwrap);\n    x.unwrap();\n}\n";
    write(&root, "src/a.rs", text);
    write(&root, "src/b.rs", text);
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 2, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let starts = |file: &str| {
            let shown = client.at(&root, file);
            let mut starts: Vec<(u32, u32)> = shown
                .iter()
                .map(|one| (one.range.start.line, one.range.start.character))
                .collect();
            starts.sort_unstable();
            starts
        };
        assert_eq!(starts("src/a.rs"), [(1, 18), (2, 6)]);
        assert_eq!(starts("src/b.rs"), [(2, 6)]);
    });
}

/// A call in a `quote!` is of where it is expanded, and the `unsafe` there is shown.
#[test]
fn a_quote_is_silent_but_for_its_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree:\n  \"src/\":\n    layout: open\n    imports: { message: No., allow: [std] }\n    members:\n\
         \x20     - { id: no-unsafe, message: No., subject: keywords, match: unsafe }\n\
         \x20     - { id: no-unwrap, message: No., subject: calls, match: unwrap }\n",
    );
    let manifest = "[package]\nname = \"a\"\n[dependencies]\nother = \"1\"\n";
    write(&root, "Cargo.toml", manifest);
    let text = "fn f() {\n    quote!(other::a().unwrap(), unsafe { 1 });\n    x.unwrap();\n}\n";
    write(&root, "src/a.rs", text);
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 2, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/a.rs");
        let mut starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        starts.sort_unstable();
        assert_eq!(starts, [(1, 32), (2, 6)]);
    });
}

/// In the arguments of a macro that are no expressions too, each at its name.
#[test]
fn a_call_in_a_macro_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree:\n  \"src/\":\n    layout: open\n    members:\n\
         \x20     - { message: No., subject: calls, match: unwrap }\n\
         \x20     - { message: No panic., subject: calls, match: \"panic!\" }\n",
    );
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    let text = "fn f() {\n    select! {\n        v = é.g() => { v.unwrap(); }\n        _ = é.h() => panic!(),\n    }\n}\n";
    write(&root, "src/a.rs", text);
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 2, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/a.rs");
        let mut starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        starts.sort_unstable();
        assert_eq!(starts, [(2, 25), (3, 21)]);
    });
}

/// At the path of the attribute, and not at the `use` beneath it, which is legal.
#[test]
fn the_path_of_an_attribute_on_a_use_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree: { src/: { layout: open, imports: { message: No., allow: [std] } } }\n",
    );
    let manifest = "[package]\nname = \"a\"\n[dependencies]\nother = \"1\"\n";
    write(&root, "Cargo.toml", manifest);
    let text = "#[rustfmt::skip]\nuse std::io;\n#[cfg_attr(unix, other::a)]\nuse std::fmt;\n";
    write(&root, "src/a.rs", text);
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 1, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/a.rs");
        let starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        assert_eq!(starts, [(2, 17)]);
    });
}

/// Where its item or a generic parameter has the name of the crate, too.
#[test]
fn the_path_of_an_attribute_that_a_name_hid_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree: { src/: { layout: open, imports: { message: No., allow: [std] } } }\n",
    );
    let manifest = "[package]\nname = \"a\"\n[dependencies]\nother = \"1\"\n";
    write(&root, "Cargo.toml", manifest);
    let text = "#[other::a]\nmod other {}\nfn f<other>() {\n    #[other::a]\n    use std::fmt;\n    other::x();\n}\n";
    write(&root, "src/a.rs", text);
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));
        let shown = client.at(&root, "src/a.rs");
        let starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        assert_eq!(starts, [(0, 2)]);
    });
}

/// At each path in the arguments of a macro that are no expressions, and at the `crate` of a `$crate`.
#[test]
fn a_path_in_the_body_of_a_macro_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree: { src/: { layout: open, imports: { message: No., allow: [std] } } }\n",
    );
    let manifest = "[package]\nname = \"a\"\n[dependencies]\nother = \"1\"\nlog = \"1\"\n";
    write(&root, "Cargo.toml", manifest);
    write(&root, "src/lib.rs", "");
    let text = "m! { x => std::fmt }\nm! {\n    \"\u{1f600}\" => other::a::<log::B>()\n}\nmacro_rules! n { () => { $crate::z } }\n";
    write(&root, "src/a.rs", text);
    let expected = expected(&root, &owned(&["src"]));
    assert_eq!(expected.len(), 3, "{expected:?}");
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected);
        let shown = client.at(&root, "src/a.rs");
        let mut starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        starts.sort_unstable();
        assert_eq!(starts, [(2, 12), (2, 23), (4, 26)]);
    });
}

#[test]
fn a_path_through_a_use_in_the_body_of_a_macro_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }] }\n\
         tree: { src/: { layout: open, imports: { unrestricted: true, deny: [{ id: d, message: No., builtin: [std], symbols: [\"time::SystemTime\"] }] } } }\n",
    );
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(&root, "src/lib.rs", "mod a;\n");
    let text = "use std::time;\nm! { @ time::SystemTime::now() }\n";
    write(&root, "src/a.rs", text);
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));
        let shown = client.at(&root, "src/a.rs");
        let starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        assert_eq!(starts, [(1, 7)]);
    });
}

#[test]
fn a_leaf_beside_the_function_alloc_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree: { src/: { layout: open, imports: { unrestricted: true, deny: [{ id: d, message: No., builtin: [alloc], symbols: [\"alloc::dealloc\"] }] } } }\n",
    );
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(&root, "src/lib.rs", "extern crate alloc;\nmod a;\n");
    let text = "use alloc::alloc::{alloc, dealloc};\nuse alloc::vec::Vec;\n";
    write(&root, "src/a.rs", text);
    serve(&root, &["src"], |client| {
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));
        let shown = client.at(&root, "src/a.rs");
        let starts: Vec<(u32, u32)> = shown
            .iter()
            .map(|one| (one.range.start.line, one.range.start.character))
            .collect();
        assert_eq!(starts, [(0, 26)]);
    });
}

#[test]
fn a_denied_name_is_shown_where_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\\\\.rs$\", language: rust }, { files: \"\\\\.ts$\", language: typescript, options: { tsconfig: tsconfig.json } }], unresolved: off }\n\
         tree:\n  \"rs/\":\n    layout: open\n    imports:\n      unrestricted: true\n      deny:\n\
         \x20       - { id: io, message: No., builtin: [std], symbols: [\"fs::**\", \"time::Instant::now\"] }\n\
         \x20 \"ts/\":\n    layout: open\n    imports:\n      unrestricted: true\n      deny:\n\
         \x20       - { id: node, message: No., builtin: [\"node:fs\"], symbols: [readFile] }\n",
    );
    write(&root, "tsconfig.json", "{}");
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"a\"\n[lib]\npath = \"rs/lib.rs\"\n",
    );
    write(
        &root,
        "rs/lib.rs",
        "use std::{fmt, time};\nfn f() {\n    time::Instant::now();\n    std::fs::read(\"\");\n}\n",
    );
    write(
        &root,
        "ts/a.ts",
        "import { writeFile, readFile } from \"node:fs\";\nimport \"node:fs\";\n",
    );
    let expected = expected(&root, &owned(&["rs", "ts"]));
    assert_eq!(expected.len(), 4, "{expected:?}");
    serve(&root, &["rs", "ts"], |client| {
        assert_eq!(client.published(), expected);
        let starts = |file: &str| {
            let shown = client.at(&root, file);
            let starts = shown.iter().map(|one| one.range.start);
            let mut starts: Vec<(u32, u32)> = starts.map(|one| (one.line, one.character)).collect();
            starts.sort_unstable();
            starts
        };
        assert_eq!(starts("rs/lib.rs"), [(2, 4), (3, 4)]);
        assert_eq!(starts("ts/a.ts"), [(0, 20), (1, 0)]);
    });
}

#[test]
fn a_predicate_and_a_triple_are_shown_where_they_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         tree:\n  \"app/\":\n    layout: open\n\
         \x20   members: [{ id: one-host, message: No., subject: cfg, match: target_os }]\n\
         \x20   cargo: { cfg: [{ id: one-host, message: No., forbid: [target_os], triples: true }] }\n",
    );
    write(&root, "Cargo.toml", "[workspace]\nmembers = [\"app\"]\n");
    write(
        &root,
        "app/Cargo.toml",
        "[package]\nname = \"a\"\n\n[target.'cfg(target_os = \"x\")'.dependencies]\n\
         [target.\"wasm32-unknown-unknown\".dependencies]\n",
    );
    write(
        &root,
        "app/src/lib.rs",
        "#[cfg(not(target_os = \"x\"))]\nfn f() {}\n",
    );
    let expected = expected(&root, &owned(&["app"]));
    assert_eq!(expected.len(), 3, "{expected:?}");
    serve(&root, &["app"], |client| {
        assert_eq!(client.published(), expected);
        for (file, places) in [
            ("app/src/lib.rs", vec![(0, 10)]),
            ("app/Cargo.toml", vec![(3, 0), (4, 0)]),
        ] {
            let shown = client.at(&root, file);
            let starts: Vec<(u32, u32)> = shown
                .iter()
                .map(|one| (one.range.start.line, one.range.start.character))
                .collect();
            assert_eq!(starts, places, "{file}");
        }
    });
}

#[test]
fn an_orphan_goes_as_its_mod_is_typed_and_as_a_cargo_toml_makes_it_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\n\
         graph: { orphans: [{ name: declared, message: No., within: \"a/**\", buildTargets: true }] }\n\
         tree: { \"a/\": { layout: open, children: {} } }\n",
    );
    let package = "[package]\nname = \"a\"\nedition = \"2024\"\n";
    write(&root, "Cargo.toml", "[workspace]\nmembers = [\"a\"]\n");
    write(&root, "a/Cargo.toml", package);
    write(&root, "a/src/lib.rs", "");
    write(&root, "a/src/x.rs", "fn main() {}\n");
    let roots = owned(&["a"]);
    assert_eq!(expected(&root, &roots).len(), 1);
    serve(&root, &["a"], |client| {
        let orphans = |client: &mut Client| {
            client.sync();
            client.at(&root, "a/src/x.rs").len()
        };
        assert_eq!(client.published(), expected(&root, &roots));
        assert_eq!(orphans(client), 1);

        let lib = Client::uri(&root, "a/src/lib.rs");
        for declares in ["mod x;\n", "cfg_if! { if #[cfg(unix)] { mod x; } }\n"] {
            opened(client, &lib, declares);
            assert_eq!(orphans(client), 0, "{declares}");
            client.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": lib } }),
            );
            assert_eq!(orphans(client), 1);
        }

        let bin = "[[bin]]\nname = \"x\"\npath = \"src/x.rs\"\n";
        write(&root, "a/Cargo.toml", &format!("{package}{bin}"));
        watched(client, &root, "a/Cargo.toml", FileChangeType::CHANGED);
        assert_eq!(orphans(client), 0);
        assert_eq!(client.published(), expected(&root, &roots));
    });
}

#[test]
fn a_document_that_does_not_parse_keeps_its_last_facts_while_it_is_open() {
    let dir = fixture();
    let root = root_of(&dir);
    // Imported by lib/main.ts alone: an orphan the moment its facts go.
    write(&root, "lib/only.ts", "export const only = 1;\n");
    write(
        &root,
        "lib/main.ts",
        "import { only } from \"./only.ts\";\nexport const main = only;\n",
    );
    serve(&root, &ROOTS, |client| {
        let before = client.published();
        assert!(client.at(&root, "lib/only.ts").is_empty());
        let uri = Client::uri(&root, "lib/main.ts");
        let typing = "import { only } from \"./only.ts\";\nimport { x\nexport const main = only;\n";
        opened(client, &uri, typing);
        client.sync();
        // lib/only.ts is still imported, by the facts the disk's text had.
        assert_eq!(client.published(), before);

        // Saved so and closed, the file is what the disk says, as `check` reads it.
        write(&root, "lib/main.ts", typing);
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert!(!client.at(&root, "lib/only.ts").is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_file_of_another_kind_an_import_resolves_to_moves_the_diagnostics() {
    let dir = fixture();
    let root = root_of(&dir);
    write(
        &root,
        "src/pure/broken.ts",
        "import old from \"./legacy.js\";\nimport data from \"./data.json\";\nexport const broken = [old, data];\n",
    );
    serve(&root, &ROOTS, |client| {
        let unresolved = |client: &Client| client.at(&root, "src/pure/broken.ts").len();
        assert_eq!(unresolved(client), 2);
        write(&root, "src/pure/legacy.js", "export default 1;\n");
        watched(client, &root, "src/pure/legacy.js", FileChangeType::CREATED);
        client.sync();
        assert_eq!(unresolved(client), 1);
        write(&root, "src/pure/data.json", "{}\n");
        watched(client, &root, "src/pure/data.json", FileChangeType::CREATED);
        client.sync();
        assert_eq!(unresolved(client), 0);
        std::fs::remove_file(root.join("src/pure/legacy.js")).unwrap();
        watched(client, &root, "src/pure/legacy.js", FileChangeType::DELETED);
        client.sync();
        assert_eq!(unresolved(client), 1);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_stray_javascript_file_is_judged_until_git_leaves_it_out() {
    let dir = fixture();
    let root = root_of(&dir);
    let stray = "import { db } from \"../adapters/db.ts\";\nexport const view = <b>{db}</b>;\n";
    write(&root, "src/pure/stray.js", stray);
    serve(&root, &ROOTS, |client| {
        let is_judged = |client: &Client| !client.at(&root, "src/pure/stray.js").is_empty();
        assert!(is_judged(client));
        for (ignored, expects) in [("*.js\n", false), ("", true)] {
            write(&root, ".gitignore", ignored);
            watched(client, &root, ".gitignore", FileChangeType::CHANGED);
            client.sync();
            assert_eq!(is_judged(client), expects, "{ignored}");
            assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
        }
    });
}

#[test]
fn a_file_no_pack_reads_is_shown_on_the_rule_stated_over_it() {
    let dir = fixture();
    let root = root_of(&dir);
    let file = "src/pure/native.rs";
    write(&root, file, "pub fn native() {}\n");
    serve(&root, &ROOTS, |client| {
        let unread = |client: &Client| -> Vec<Diagnostic> {
            let all = client.at(&root, "architecture.yaml").iter();
            all.filter(|one| one.message.contains(file))
                .cloned()
                .collect()
        };
        let shown = unread(client);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].message.contains("under src/imports"));
        let line = MANIFEST
            .lines()
            .position(|one| one == "      message: src/ may reach only itself.")
            .unwrap();
        // The rule is the node's, and its `imports` begins the line above.
        assert!(shown[0].range.start.line as usize <= line);
        assert!(shown[0].range.start.line > 0);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        std::fs::remove_file(root.join(file)).unwrap();
        watched(client, &root, file, FileChangeType::DELETED);
        client.sync();
        assert!(unread(client).is_empty());

        write(&root, file, "pub fn native() {}\n");
        watched(client, &root, file, FileChangeType::CREATED);
        client.sync();
        assert_eq!(unread(client).len(), 1);
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));

        // Generated, as far as this manifest can tell.
        write(&root, ".gitignore", "*.rs\n");
        watched(client, &root, ".gitignore", FileChangeType::CHANGED);
        client.sync();
        assert!(unread(client).is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_gitignore_in_a_root_the_walk_enters_only_by_name_is_heard() {
    let dir = fixture();
    let root = root_of(&dir);
    write(&root, "lib/bus.ts", "export const makeBus = () => 1;\n");
    let stray = "import { makeBus } from \"../lib/bus.ts\";\nmakeBus();\n";
    write(&root, "dist/stray.js", stray);
    let roots = ["src", "lib", "dist"];
    serve(&root, &roots, |client| {
        assert!(!client.at(&root, "dist/stray.js").is_empty());
        write(&root, "dist/.gitignore", "*.js\n");
        watched(client, &root, "dist/.gitignore", FileChangeType::CREATED);
        client.sync();
        assert!(client.at(&root, "dist/stray.js").is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&roots)));
    });
}

#[test]
fn a_deleted_folder_is_one_event_for_every_file_in_it() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        assert!(!client.at(&root, "src/ports/stray.ts").is_empty());
        std::fs::remove_dir_all(root.join("src/ports")).unwrap();
        watched(client, &root, "src/ports", FileChangeType::DELETED);
        client.sync();
        assert!(client.at(&root, "src/ports/stray.ts").is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn only_what_could_move_a_diagnostic_reads_the_tree_again() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &["./src", "lib"], |client| {
        // Changed on disk with no event: seen only if the whole tree is read again.
        let view = |client: &Client| client.at(&root, "src/thing.view.ts").len();
        assert_eq!(view(client), 2);
        write(&root, "src/thing.view.ts", "export default 1;\n");

        for file in [
            "src/.next/types/x.ts",
            "src/dist/y.ts",
            "src/notes.txt",
            ".github/workflows/ci.yml",
        ] {
            write(&root, file, "export {};\n");
            watched(client, &root, file, FileChangeType::CREATED);
            client.notify(
                "textDocument/didSave",
                json!({ "textDocument": { "uri": Client::uri(&root, file) } }),
            );
        }
        client.sync();
        assert_eq!(view(client), 2);

        // The same file, by its own event, under a root named `./src`.
        watched(client, &root, "src/thing.view.ts", FileChangeType::CHANGED);
        client.sync();
        assert_eq!(view(client), 0);

        // A saved manifest is read again, by a client that watches nothing.
        write(&root, "architecture.yaml", "tree: 7\n");
        client.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": Client::uri(&root, "architecture.yaml") } }),
        );
        client.sync();
        assert!(!errors_at(client, &root, "architecture.yaml").is_empty());
    });
}

#[test]
fn two_manifests_or_none_is_said_as_check_refuses_it() {
    let dir = fixture();
    let root = root_of(&dir);
    serve(&root, &ROOTS, |client| {
        write(&root, "architecture.json", "{}");
        watched(client, &root, "architecture.json", FileChangeType::CREATED);
        client.sync();
        for file in ["architecture.yaml", "architecture.json"] {
            let said = errors_at(client, &root, file);
            assert_eq!(said.len(), 1, "{file}: {said:?}");
            assert!(
                said[0]
                    .message
                    .contains("more than one architecture manifest")
            );
        }

        for file in ["architecture.yaml", "architecture.json"] {
            std::fs::remove_file(root.join(file)).unwrap();
            watched(client, &root, file, FileChangeType::DELETED);
        }
        client.sync();
        assert!(errors_at(client, &root, "architecture.json").is_empty());
        let said = errors_at(client, &root, "architecture.yaml");
        assert!(said[0].message.contains("no architecture manifest found"));

        write(&root, "architecture.yaml", MANIFEST);
        watched(client, &root, "architecture.yaml", FileChangeType::CREATED);
        client.sync();
        assert_eq!(client.published(), expected(&root, &owned(&ROOTS)));
    });
}

#[test]
fn a_uri_with_raw_brackets_names_its_file() {
    let dir = fixture();
    let root = root_of(&dir);
    write(&root, "src/[slug].view.ts", "export default 1;\n");
    serve(&root, &ROOTS, |client| {
        assert!(client.at(&root, "src/[slug].view.ts").is_empty());
        let raw = format!("file://{}/src/[slug].view.ts", root.to_string_lossy());
        opened(client, &raw, "export const named = 1;\n");
        client.sync();
        assert_eq!(client.at(&root, "src/[slug].view.ts").len(), 1);
    });
}

/// A ceiling on lines, and a file that no pack walks, which each module owes with some text in it.
const TEXTS: &str = r#"resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
tree:
  src/:
    layout: open
    lines: [{ id: short, message: Split it., max: 2 }]
    requires:
      - { id: says-why, message: Say why., files: "{m}/index.ts", paths: ["{dir}/WHY.md"], content: { regex: "^because", flags: i } }
"#;

fn texts() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "architecture.yaml", TEXTS);
    write(root, "tsconfig.json", "{}");
    write(root, "src/a/index.ts", "export const a = 1;\n");
    write(root, "src/a/WHY.md", "Because.\n");
    dir
}

#[test]
fn a_file_over_its_ceiling_is_shown_on_the_first_line_past_it_as_it_is_typed() {
    let dir = texts();
    let root = root_of(&dir);
    let file = "src/a/index.ts";
    serve(&root, &["src"], |client| {
        assert!(client.published().is_empty(), "{:?}", client.published());
        let uri = Client::uri(&root, file);
        opened(
            client,
            &uri,
            "const a = 1;\nconst b = 2;\nconst c = 3;\n// d\n",
        );
        client.sync();
        let shown = client.at(&root, file);
        assert_eq!(shown.len(), 1);
        assert_eq!(
            shown[0].range,
            Range::new(Position::new(2, 0), Position::new(2, 12))
        );
        assert!(
            shown[0]
                .message
                .contains("Split it. (4 lines, and the most is 2)"),
            "{}",
            shown[0].message
        );
        opened(client, &uri, "const a = 1;\nconst b = 2;\n");
        client.sync();
        assert!(client.at(&root, file).is_empty());
    });
}

#[test]
fn a_required_file_that_no_pack_walks_is_followed_on_the_disk_and_as_it_is_typed() {
    let dir = texts();
    let root = root_of(&dir);
    let why = "src/a/WHY.md";
    let index = "src/a/index.ts";
    serve(&root, &["src"], |client| {
        // Only its appearing and its going are heard of without this.
        let patterns = client.registered["goodbones-campaign-files"]["watchers"].to_string();
        assert!(patterns.contains("**/*.md"), "{patterns}");

        write(&root, why, "No reason.\n");
        watched(client, &root, why, FileChangeType::CHANGED);
        client.sync();
        assert_eq!(client.at(&root, why).len(), 1);
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));

        let uri = Client::uri(&root, why);
        opened(client, &uri, "because I say so\n");
        client.sync();
        assert!(client.at(&root, why).is_empty());
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert_eq!(client.at(&root, why).len(), 1);

        std::fs::remove_file(root.join(why)).unwrap();
        watched(client, &root, why, FileChangeType::DELETED);
        client.sync();
        assert!(client.at(&root, why).is_empty());
        assert_eq!(client.at(&root, index).len(), 1);
        write(&root, why, "Because.\n");
        watched(client, &root, why, FileChangeType::CREATED);
        client.sync();
        assert!(client.published().is_empty(), "{:?}", client.published());
    });
}

/// Two messages, whose groups are outside the root that is walked.
fn groups() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let manifest = r#"resolve: { scopes: [{ files: "", language: rust }], unresolved: off }
tree:
  src/:
    layout: open
    members:
      - { id: listed, message: Lost., files: "{side}/**", subject: implementations, in: Message, listedIn: { file: "lists/{side}.rs", subject: macroNames, in: "*_group" } }
"#;
    write(dir.path(), "architecture.yaml", manifest);
    write(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"a\"\nedition = \"2024\"\n",
    );
    write(dir.path(), "src/lib.rs", "");
    write(
        dir.path(),
        "src/s/a.rs",
        "struct A;\nimpl Message for A {}\n",
    );
    write(dir.path(), "lists/s.rs", "my_group! { A }\n");
    dir
}

#[test]
fn a_list_outside_the_walk_is_followed_on_the_disk_and_as_it_is_typed() {
    let dir = groups();
    let root = root_of(&dir);
    let (list, file) = ("lists/s.rs", "src/s/a.rs");
    let roots = owned(&["src"]);
    serve(&root, &["src"], |client| {
        assert!(client.published().is_empty(), "{:?}", client.published());

        write(&root, list, "my_group! { B }\n");
        watched(client, &root, list, FileChangeType::CHANGED);
        client.sync();
        assert_eq!(client.published(), expected(&root, &roots));
        let shown = client.at(&root, file);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].range.start.line, 1);
        assert!(shown[0].message.contains("(lists/s.rs does not list it)"));

        let uri = Client::uri(&root, list);
        opened(client, &uri, "my_group! { B, A }\n");
        client.sync();
        assert!(client.at(&root, file).is_empty());
        // What does not parse as it is typed lists what it last did.
        opened(client, &uri, "my_group! { B, A, \n");
        client.sync();
        assert!(client.at(&root, file).is_empty());
        opened(client, &uri, "my_group! { B, }\n");
        client.sync();
        assert_eq!(client.at(&root, file).len(), 1);
        opened(client, &uri, "my_group! { A }\n");
        client.sync();
        assert!(client.at(&root, file).is_empty());
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert_eq!(client.at(&root, file).len(), 1);

        // Saved as it does not parse, and closed: it is what the disk says, as `check` reads it.
        opened(client, &uri, "my_group! { A }\n");
        client.sync();
        opened(client, &uri, "my_group! { A\n");
        client.sync();
        write(&root, list, "my_group! { A\n");
        watched(client, &root, list, FileChangeType::CHANGED);
        client.sync();
        assert!(client.at(&root, file).is_empty());
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();
        assert!(client.at(&root, file)[0].message.contains("does not parse"));
        assert_eq!(client.published(), expected(&root, &roots));

        // Nor is what it last listed kept where it is opened again before anything asks for it.
        opened(client, &uri, "my_group! { A }\n");
        client.sync();
        opened(client, &uri, "my_group! { A\n");
        client.sync();
        assert!(client.at(&root, file).is_empty());
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        opened(client, &uri, "my_group! { A\n");
        client.sync();
        assert!(client.at(&root, file)[0].message.contains("does not parse"));
        client.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
        client.sync();

        std::fs::remove_file(root.join(list)).unwrap();
        watched(client, &root, list, FileChangeType::DELETED);
        client.sync();
        assert!(
            client.at(&root, file)[0]
                .message
                .contains("there is no lists/s.rs")
        );
        assert_eq!(client.published(), expected(&root, &roots));
        write(&root, list, "my_group! { A }\n");
        watched(client, &root, list, FileChangeType::CREATED);
        client.sync();
        assert!(client.published().is_empty(), "{:?}", client.published());
    });
}

#[test]
fn an_end_state_reads_a_required_file_that_no_pack_walks() {
    let dir = texts();
    let root = root_of(&dir);
    let manifest = r#"resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
tree: { src/: { layout: open } }
campaigns:
  explained:
    why: w
    how: h
    scope: ["src/**"]
    perimeter: { glob: "src/*/" }
    objectives: {}
    endState:
      "~/":
        layout: open
        requires: [{ message: Say why., files: index.ts, paths: ["~/WHY.md"], content: { regex: "^because", flags: i } }]
"#;
    write(&root, "architecture.yaml", manifest);
    serve(&root, &["src"], |client| {
        assert!(client.published().is_empty(), "{:?}", client.published());
        write(&root, "src/a/WHY.md", "No reason.\n");
        watched(client, &root, "src/a/WHY.md", FileChangeType::CHANGED);
        client.sync();
        assert!(!client.published().is_empty());
        assert_eq!(client.published(), expected(&root, &owned(&["src"])));
    });
}

#[test]
fn a_file_of_any_ending_is_shown_as_it_comes_to_a_strict_folder_and_goes() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    let manifest = r#"resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
tree: { src/: { layout: strict, message: Not here., children: { a.ts: {}, "part/": {} } } }
"#;
    write(&root, "architecture.yaml", manifest);
    write(&root, "tsconfig.json", "{}");
    write(&root, "src/a.ts", "export const a = 1;\n");
    write(&root, "src/first.md", "");
    serve(&root, &["src"], |client| {
        let agrees = |client: &mut Client, files: &[&str]| {
            client.sync();
            assert_eq!(client.published(), expected(&root, &owned(&["src"])));
            for file in files {
                assert_eq!(client.at(&root, file).len(), 1, "{file}");
            }
            assert_eq!(client.published().len(), files.len());
        };
        agrees(client, &["src/first.md"]);
        for file in ["src/notes.md", "src/part/deep/.hidden", "src/dist/x.bin"] {
            write(&root, file, "");
            watched(client, &root, file, FileChangeType::CREATED);
        }
        // What is in a folder no walk enters is one finding, on the folder.
        let shown = [
            "src/first.md",
            "src/notes.md",
            "src/part/deep/.hidden",
            "src/dist",
        ];
        agrees(client, &shown);

        write(&root, ".gitignore", "*.md\n");
        watched(client, &root, ".gitignore", FileChangeType::CREATED);
        agrees(client, &["src/part/deep/.hidden", "src/dist"]);

        std::fs::remove_file(root.join("src/part/deep/.hidden")).unwrap();
        watched(
            client,
            &root,
            "src/part/deep/.hidden",
            FileChangeType::DELETED,
        );
        std::fs::remove_file(root.join("src/dist/x.bin")).unwrap();
        watched(client, &root, "src/dist/x.bin", FileChangeType::DELETED);
        agrees(client, &[]);
    });
}

#[test]
fn the_hover_says_what_a_file_owes_with_which_text_and_how_long_it_may_be() {
    let dir = texts();
    let root = root_of(&dir);
    serve(&root, &["src"], |client| {
        let mut hover = |file: &str| {
            let uri = Client::uri(&root, file);
            let answer = client.request(
                "textDocument/hover",
                json!({ "textDocument": { "uri": uri }, "position": { "line": 0, "character": 0 } }),
            );
            answer.response_result.unwrap().to_string()
        };
        let index = hover("src/a/index.ts");
        for said in [
            "- `src/a/WHY.md`, with `/^because/i` in it, by `says-why`: Say why.",
            "**Has at most**\\n\\n- 2 lines, by `short`: Split it.",
        ] {
            assert!(index.contains(said), "{index}");
        }
    });
}

/// A file is as long as it stands, whatever its facts are still of.
#[test]
fn a_text_that_does_not_parse_is_judged_as_it_stands() {
    let dir = texts();
    let root = root_of(&dir);
    let asked = r#"paths: ["{dir}/WHY.md"]"#;
    let itself = TEXTS.replace(asked, r#"paths: ["{dir}/{base}.ts"]"#);
    write(&root, "architecture.yaml", &itself);
    let file = "src/a/index.ts";
    write(&root, file, "because = 1;\n");
    serve(&root, &["src"], |client| {
        let codes = |client: &Client| {
            let shown = client.at(&root, file);
            let mut said: Vec<String> = shown.iter().map(|one| one.message.clone()).collect();
            said.sort();
            said
        };
        assert_eq!(codes(client), Vec::<String>::new());
        let uri = Client::uri(&root, file);
        opened(client, &uri, "because = (\n1\n2\n3\n");
        client.sync();
        assert_eq!(
            codes(client),
            ["[short] Split it. (4 lines, and the most is 2)"]
        );
        let range = client.at(&root, file)[0].range;
        assert_eq!(range, Range::new(Position::new(2, 0), Position::new(2, 1)));
        opened(client, &uri, "no = (\n");
        client.sync();
        assert_eq!(
            codes(client),
            ["[says-why] Say why. (src/a/index.ts asks it for /^because/i)"]
        );
        opened(client, &uri, "because = (\n");
        client.sync();
        assert_eq!(codes(client), Vec::<String>::new());
    });
}

/// The end state of a campaign reads the same text as the tree does.
#[test]
fn an_end_state_judges_a_text_that_does_not_parse_as_it_stands() {
    let dir = texts();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
tree: { src/: { layout: open } }
campaigns:
  brief:
    why: w
    how: Split it.
    scope: ["src/**"]
    perimeter: { glob: "src/*/" }
    objectives: {}
    endState: { "~/": { layout: open, lines: [{ id: short, message: m, max: 2 }] } }
"#,
    );
    let file = "src/a/index.ts";
    write(&root, file, "export {};\n");
    serve(&root, &["src"], |client| {
        let uri = Client::uri(&root, file);
        let is_long = |client: &Client| {
            let shown = client.at(&root, file);
            shown.iter().any(|one| one.message.contains("4 lines"))
        };
        assert!(!is_long(client));
        opened(client, &uri, "x = (\n1\n2\n3\n");
        client.sync();
        assert!(is_long(client), "{:?}", client.at(&root, file));
        opened(client, &uri, "x = (\n");
        client.sync();
        assert!(!is_long(client));
    });
}

/// The server holds the facts of a file by its text, and those it read without the strings are of no
/// use to a rule that asks for them.
#[test]
fn a_rule_over_strings_that_comes_with_a_reload_is_shown_at_each_string() {
    const OPEN: &str = "resolve: { scopes: [{ files: \"\", language: rust }], unresolved: off }\ntree:\n  src/:\n    layout: open\n";
    let rule = r#"    members: [{ message: "Not {name}.", subject: literals, extract: { find: { regex: "@(?<who>[a-z]+)", as: "@{who}" } }, probe: { source: "const A: &str = \"@zz\";", name: "@zz" } }]
"#;
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    write(&root, "architecture.yaml", OPEN);
    write(&root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(
        &root,
        "src/lib.rs",
        "const A: &str = \"é @cd @cd\n  @ef\";\n#[a(\"@cd\")]\nstruct S;\nfn f() { g(\"none\") }\n",
    );
    serve(&root, &["src"], |client| {
        assert!(client.published().is_empty(), "{:?}", client.published());
        write(&root, "architecture.yaml", &format!("{OPEN}{rule}"));
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        let shown = client.at(&root, "src/lib.rs");
        let mut ranges: Vec<_> = shown
            .iter()
            .map(|one| {
                let (start, end) = (one.range.start, one.range.end);
                let is_of_cd = one.message.contains("@cd");
                assert!(is_of_cd || one.message.contains("@ef"), "{}", one.message);
                let from = (start.line, start.character);
                (is_of_cd, from, (end.line, end.character))
            })
            .collect();
        ranges.sort_unstable();
        let whole = ((0, 16), (1, 6));
        assert_eq!(
            ranges,
            [
                (false, whole.0, whole.1),
                (true, whole.0, whole.1),
                (true, (2, 4), (2, 9)),
            ]
        );
        write(&root, "architecture.yaml", OPEN);
        watched(client, &root, "architecture.yaml", FileChangeType::CHANGED);
        client.sync();
        assert!(client.at(&root, "src/lib.rs").is_empty());
    });
}

#[test]
fn a_folder_no_walk_enters_is_followed_as_it_appears_goes_and_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_of(&dir);
    let manifest = r#"resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
tree: { src/: { layout: strict, message: Not here., children: { a.ts: {} } } }
"#;
    write(&root, "architecture.yaml", manifest);
    write(&root, "tsconfig.json", "{}");
    write(&root, "src/a.ts", "export const a = 1;\n");
    write(&root, "src/dist/x.bin", "");
    serve(&root, &["src"], |client| {
        let agrees = |client: &mut Client, files: &[&str]| {
            client.sync();
            assert_eq!(client.published(), expected(&root, &owned(&["src"])));
            let shown = files.iter().map(|one| client.at(&root, one).len());
            assert_eq!(shown.sum::<usize>(), files.len(), "{files:?}");
            assert_eq!(client.published().len(), files.len());
        };
        agrees(client, &["src/dist"]);
        for (text, shown) in [("*\n", &[][..]), ("no\n", &["src/dist"]), ("*\n", &[])] {
            write(&root, "src/dist/.gitignore", text);
            watched(
                client,
                &root,
                "src/dist/.gitignore",
                FileChangeType::CREATED,
            );
            agrees(client, shown);
        }

        let package = "src/node_modules/p/x.txt";
        write(&root, package, "");
        watched(client, &root, package, FileChangeType::CREATED);
        agrees(client, &["src/node_modules"]);
        let second = "src/node_modules/q.txt";
        write(&root, second, "");
        watched(client, &root, second, FileChangeType::CREATED);
        std::fs::remove_file(root.join(package)).unwrap();
        watched(client, &root, package, FileChangeType::DELETED);
        agrees(client, &["src/node_modules"]);
        // Emptied, its folders are still there, and git holds none.
        std::fs::remove_file(root.join(second)).unwrap();
        watched(client, &root, second, FileChangeType::DELETED);
        agrees(client, &[]);
        write(&root, package, "");
        watched(client, &root, package, FileChangeType::CREATED);
        agrees(client, &["src/node_modules"]);
        std::fs::remove_dir_all(root.join("src/node_modules")).unwrap();
        watched(client, &root, package, FileChangeType::DELETED);
        agrees(client, &[]);
    });
}

/// What an objective says of the text alone, it says of the text as it stands: as `check` does once
/// that is saved, and as the end state beside it does.
#[test]
fn an_objective_on_the_text_alone_reads_it_as_it_stands() {
    let dir = texts();
    let root = root_of(&dir);
    write(
        &root,
        "architecture.yaml",
        r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
tree: { src/: { layout: open } }
campaigns:
  brief:
    why: w
    how: h
    scope: ["src/**"]
    perimeter: { glob: "src/*/" }
    objectives:
      todo:
        holdout: file
        match: { content: { regex: TODO } }
        probes: { fires: [{ path: src/a/x.ts, source: "// TODO" }] }
      size: { measure: { lines: true }, direction: down }
"#,
    );
    let at = "2026-12-01T00:00:00.000Z";
    let ledger = |objective: &str, more: Value, sector: Value| {
        let mut ledger = json!({
            "version": 2, "campaign": "brief", "objective": objective, "created": at,
            "sectors": { "src/a": sector }, "concessions": [],
        });
        let keys = more.as_object().unwrap().clone();
        ledger.as_object_mut().unwrap().extend(keys);
        let file = format!(".architecture-campaigns/brief/{objective}.json");
        write(&root, &file, &ledger.to_string());
    };
    ledger(
        "todo",
        json!({}),
        json!({ "entered": at, "initial": 1, "cleared": 0, "closed": 0, "lastCleared": at, "holdouts": ["index.ts"] }),
    );
    ledger(
        "size",
        json!({ "kind": "measure", "direction": "down" }),
        json!({ "entered": at, "initial": 4, "recorded": 4, "improved": 0, "closed": null, "lastImproved": at }),
    );
    let file = "src/a/index.ts";
    write(&root, file, "// TODO\nx();\ny();\nz();\n");
    serve(&root, &["src"], |client| {
        let uri = Client::uri(&root, file);
        let said = |client: &Client| -> BTreeSet<String> {
            let shown = client.at(&root, "architecture.yaml").iter();
            shown.map(|one| one.message.clone()).collect()
        };
        let before = said(client);
        opened(client, &uri, "x = [\n1,\n2,\n3,\n4,\n5,\n6,\n7,\n8]\n");
        client.sync();
        let parsed = said(client);
        let says = |what: &str| parsed.iter().any(|one| one.contains(what));
        assert!(says("measured 9") && says("no longer fire"), "{parsed:?}");
        opened(client, &uri, "// TODO\nx();\ny();\nz();\n");
        client.sync();
        assert_eq!(said(client), before);
        opened(client, &uri, "x = (\n1\n2\n3\n4\n5\n6\n7\n8\n");
        client.sync();
        let unparsed = said(client);
        assert!(parsed.is_subset(&unparsed), "{unparsed:?}");
    });
}
