//! The protocol: `initialize`, the documents, the watched files, and the three requests. One
//! thread handles each message in turn; another only takes messages off the connection, so that
//! what arrives while the tree is evaluated is all in hand when it ends, and a burst of
//! keystrokes costs one evaluation more, not one each.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use goodbones_campaigns::infrastructure::shell::Leash;
use goodbones_core::infrastructure::is_never_walked;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::modules::manifest::domain::file_names::MANIFEST_FILENAMES;
use goodbones_core::ports::Language;
use goodbones_js::JsOptions;
use goodbones_js::bounds::Bounds;
use goodbones_js::ports::{Console, Stopwatch};
use goodbones_typescript::typescript_language;
use lsp_server::{
    Connection, ErrorCode, Message, Notification, ProtocolError, Request, RequestId, Response,
};
use lsp_types::notification::{
    Cancel, DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument,
    DidOpenTextDocument, DidSaveTextDocument, Exit, Notification as _, PublishDiagnostics,
    ShowMessage,
};
use lsp_types::request::{
    CodeActionRequest, GotoDefinition, HoverRequest, RegisterCapability, Request as _, Shutdown,
    UnregisterCapability,
};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity,
    DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidChangeWatchedFilesRegistrationOptions, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, FileChangeType, FileSystemWatcher,
    GlobPattern, GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents, HoverParams,
    HoverProviderCapability, InitializeParams, Location, MarkupContent, MarkupKind, MessageType,
    NumberOrString, OneOf, Position, PublishDiagnosticsParams, Range, Registration,
    RegistrationParams, RelativePattern, ServerCapabilities, ShowMessageParams,
    TextDocumentSyncCapability, TextDocumentSyncKind, Unregistration, UnregistrationParams, Uri,
    WatchKind, WorkspaceEdit,
};
use serde::de::DeserializeOwned;

use crate::campaigns::CampaignsHost;
use crate::composition::{Composition, TypescriptSites};
use crate::hover::hover_markdown;
use crate::mount::Mount;
use crate::options::Options;
use crate::overlay::Overlay;
use crate::programs::Printed;
use crate::rules::ManifestSite;
use crate::rust_pack::RustPack;
use crate::scripts::Scripts;
use crate::sites::SiteReader;
use crate::text::{LineIndex, contains, overlaps, path_of, repair_uris, uri_of};
use crate::workspace::{Finding, Settings, Severity, Workspace};

/// The name every diagnostic carries as its source.
pub(crate) const SOURCE: &str = "goodbones";

/// Why the server stopped.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ServerError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("the connection to the client closed")]
    Disconnected,
    #[error("the thread JavaScript runs on did not start: {0}")]
    Thread(#[from] std::io::Error),
    #[error("initialize: {0}")]
    Initialize(String),
}

/// What the process hands the server besides the connection.
pub(crate) struct Environment {
    /// The working directory: the repository when the client names none.
    pub cwd: String,
    /// `ARCHITECTURE_CONFIG`.
    pub config: Option<String>,
    /// `ARCHITECTURE_NOW`.
    pub now: Option<String>,
    /// The clock, in epoch milliseconds, read at each load.
    pub clock: fn() -> f64,
    /// The order `localeCompare` sorts by in this process's locale.
    pub collation: Collation,
    /// What one import or call of the policy's JavaScript may take.
    pub bounds: Bounds,
    /// How long one load or one evaluation waits for it.
    pub patience: Duration,
    /// Where it prints.
    pub console: Arc<dyn Console>,
    /// What the time in `bounds` is read from.
    pub stopwatch: Arc<dyn Stopwatch>,
}

/// What the server waits for.
enum Event {
    Heard(Message),
    /// The client's end of the connection is gone, or it said `exit`.
    Closed,
    /// A campaign's command has answered, under the number it was started with.
    Ran(u64, Printed),
    /// The JavaScript somebody went on without has answered.
    Scripted,
}

/// The command that is running, if any. Whatever way the server ends, it does not outlive it.
#[derive(Default)]
struct Runner(Option<Leash>);

impl Runner {
    fn stop(&mut self) {
        if let Some(leash) = self.0.take() {
            leash.cut();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Server<'c, 'a> {
    connection: &'c Connection,
    /// The repository as the client names it, and as it is.
    mount: Mount,
    workspace: Workspace<'a>,
    /// What each file was last sent, by absolute path.
    published: BTreeMap<String, Vec<Finding>>,
    /// The tree changed since it was last evaluated.
    dirty: bool,
    /// The policy must be loaded again first.
    reload: bool,
    /// Something was heard of the ledgers since they were last read.
    ledgers: bool,
    /// The extensions of a source file, which the client is asked to watch.
    extensions: Vec<String>,
    /// The client takes registrations of files to watch.
    watches: bool,
    /// What it was last asked to watch for the campaigns alone.
    campaign_globs: Vec<GlobPattern>,
    /// The client takes a pattern relative to a folder.
    relative_patterns: bool,
    runner: Runner,
    /// Where what the server waits for is put.
    events: Sender<Event>,
}

/// Runs the server over a connection until the client shuts it down.
pub(crate) fn run(connection: &Connection, environment: Environment) -> Result<(), ServerError> {
    let (id, params) = connection.initialize_start()?;
    let params: InitializeParams = match read(params) {
        Ok(params) => params,
        Err(error) => {
            // A client waits for an answer to this request before it does anything else.
            let refused = ServerError::Initialize(error.to_string());
            let _ = connection.sender.send(Message::Response(Response::new_err(
                id,
                ErrorCode::InvalidParams as i32,
                refused.to_string(),
            )));
            return Err(refused);
        }
    };
    let mount = Mount::of(&root_of(&params).unwrap_or(environment.cwd));
    let options = Options::of(params.initialization_options.as_ref());
    let settings = Settings {
        roots: options.roots.unwrap_or_else(|| Settings::default().roots),
        config: options
            .config
            .or(environment.config)
            .map(|config| mount.real_of(&config)),
        now: environment.now,
    };
    let overlay = Overlay::new(mount.root());
    let typescript = typescript_language();
    let rust = RustPack::new(&overlay);
    let typescript_sites = TypescriptSites {
        language: &typescript,
    };
    // TypeScript first: the default of a manifest that names no language.
    let languages: [&dyn Language; 2] = [&typescript, &rust];
    let site_readers: [&dyn SiteReader; 2] = [&typescript_sites, &rust];
    let (events, queue) = channel();
    let scripted = events.clone();
    let (repo_root, bounds) = (mount.root().to_owned(), environment.bounds);
    let (console, stopwatch) = (environment.console, environment.stopwatch);
    let locale = environment.collation.locale().map(ToOwned::to_owned);
    let scripts = Scripts::new(
        move || {
            let mut options = JsOptions::live(&repo_root, locale.as_deref());
            options.bounds = bounds;
            options.console = Arc::clone(&console);
            options.stopwatch = Arc::clone(&stopwatch);
            options
        },
        move || {
            // Nobody listens once the server has stopped.
            let _ = scripted.send(Event::Scripted);
        },
        environment.patience,
    )?;
    let composition = Composition {
        languages: &languages,
        site_readers: &site_readers,
        overlay: &overlay,
        rust: &rust,
        campaigns: CampaignsHost::new(mount.root(), options.commands, scripts),
        collation: &environment.collation,
    };
    let extensions: Vec<String> = languages
        .iter()
        .flat_map(|language| language.extensions().iter().cloned())
        .collect();

    let capabilities = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        ..ServerCapabilities::default()
    };
    connection.initialize_finish(
        id,
        serde_json::json!({
            "capabilities": capabilities,
            "serverInfo": { "name": "goodbones-lsp", "version": env!("CARGO_PKG_VERSION") },
        }),
    )?;

    let watched = params
        .capabilities
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.did_change_watched_files);
    let watches = watched.and_then(|one| one.dynamic_registration) == Some(true);
    let relative_patterns = watched.and_then(|one| one.relative_pattern_support) == Some(true);

    let mut server = Server {
        connection,
        workspace: Workspace::new(
            mount.root().to_owned(),
            composition,
            settings,
            environment.clock,
        ),
        mount,
        published: BTreeMap::new(),
        dirty: true,
        reload: true,
        ledgers: false,
        extensions,
        watches,
        campaign_globs: Vec::new(),
        relative_patterns,
        runner: Runner::default(),
        events,
    };
    for mistake in options.mistakes {
        server.send(Message::Notification(Notification::new(
            ShowMessage::METHOD.to_owned(),
            ShowMessageParams {
                typ: MessageType::WARNING,
                message: format!("goodbones: {mistake}"),
            },
        )))?;
    }
    if watches {
        server.register_watchers()?;
    }
    server.serve(&queue)
}

#[expect(
    deprecated,
    reason = "`root_uri` is deprecated by the protocol, and a client that sends no workspace folders still sends it"
)]
fn root_of(params: &InitializeParams) -> Option<String> {
    params
        .workspace_folders
        .as_ref()
        .and_then(|folders| folders.first())
        .and_then(|folder| path_of(&folder.uri))
        .or_else(|| params.root_uri.as_ref().and_then(path_of))
}

fn read<T: DeserializeOwned>(mut value: serde_json::Value) -> Result<T, serde_json::Error> {
    repair_uris(&mut value);
    serde_json::from_value(value)
}

/// A message's parameters; one that does not read is dropped, and said on stderr, which is the
/// log an editor keeps of a server.
fn extract<T: DeserializeOwned>(method: &str, value: serde_json::Value) -> Option<T> {
    read(value)
        .map_err(|error| log(format_args!("{method} does not read: {error}")))
        .ok()
}

/// Says one line on stderr, which is the log an editor keeps of a server: stdout is the
/// protocol's.
#[expect(
    clippy::print_stderr,
    reason = "the one place the server writes outside the protocol; stderr is the editor's log of it"
)]
pub(crate) fn log(message: std::fmt::Arguments<'_>) {
    eprintln!("goodbones-lsp: {message}");
}

fn is_exit(message: &Message) -> bool {
    matches!(message, Message::Notification(one) if one.method == Exit::METHOD)
}

/// The requests a batch of messages also cancels: they are answered so, not evaluated for.
fn cancelled_in(batch: &[Message]) -> HashSet<RequestId> {
    batch
        .iter()
        .filter_map(|message| match message {
            Message::Notification(one) if one.method == Cancel::METHOD => one.params.get("id"),
            Message::Request(_) | Message::Response(_) | Message::Notification(_) => None,
        })
        .filter_map(|id| serde_json::from_value(id.clone()).ok())
        .collect()
}

impl Server<'_, '_> {
    fn send(&self, message: Message) -> Result<(), ServerError> {
        self.connection
            .sender
            .send(message)
            .map_err(|_| ServerError::Disconnected)
    }

    /// Asks the client to watch every file a change to could move a diagnostic: the sources,
    /// the manifests and what they include, the modules they name, the baseline, and the resolver's configuration.
    fn register_watchers(&self) -> Result<(), ServerError> {
        let mut extensions: Vec<&str> = Vec::new();
        for one in self
            .extensions
            .iter()
            .map(|one| one.trim_start_matches('.'))
            .chain(["yaml", "yml", "json", "mjs", "js", "toml"])
        {
            if !extensions.contains(&one) {
                extensions.push(one);
            }
        }
        let options = DidChangeWatchedFilesRegistrationOptions {
            watchers: vec![
                FileSystemWatcher {
                    glob_pattern: GlobPattern::String(format!("**/*.{{{}}}", extensions.join(","))),
                    kind: None,
                },
                // What the walk leaves out.
                FileSystemWatcher {
                    glob_pattern: GlobPattern::String("**/.gitignore".to_owned()),
                    kind: None,
                },
                // An import can resolve to a file of any kind, and a folder that goes is one
                // event for all it held.
                FileSystemWatcher {
                    glob_pattern: GlobPattern::String("**/*".to_owned()),
                    kind: Some(WatchKind::Create | WatchKind::Delete),
                },
            ],
        };
        let params = RegistrationParams {
            registrations: vec![Registration {
                id: "goodbones-watched-files".to_owned(),
                method: DidChangeWatchedFiles::METHOD.to_owned(),
                register_options: serde_json::to_value(options).ok(),
            }],
        };
        self.send(Message::Request(Request::new(
            "goodbones/register-watchers".to_owned().into(),
            RegisterCapability::METHOD.to_owned(),
            params,
        )))
    }

    fn serve(&mut self, queue: &Receiver<Event>) -> Result<(), ServerError> {
        // stdio hands over one message at a time, when it is asked for: this thread asks.
        let events = self.events.clone();
        let incoming = self.connection.receiver.clone();
        std::thread::spawn(move || {
            for message in incoming {
                let last = is_exit(&message);
                if events.send(Event::Heard(message)).is_err() || last {
                    return;
                }
            }
            let _ = events.send(Event::Closed);
        });

        self.settle()?;
        loop {
            let Ok(first) = queue.recv() else {
                return Ok(());
            };
            let mut batch = Vec::new();
            let mut closed = false;
            for event in std::iter::once(first).chain(queue.try_iter()) {
                match event {
                    Event::Heard(message) => batch.push(message),
                    Event::Closed => closed = true,
                    Event::Ran(id, said) => self.ran(id, said),
                    Event::Scripted => self.dirty = true,
                }
            }
            if self.handle(batch, queue)? || closed {
                return Ok(());
            }
            self.settle()?;
        }
    }

    /// Loads, evaluates and publishes what moved since the last time.
    fn settle(&mut self) -> Result<(), ServerError> {
        // They are read as the policy loads, and a command may read them too.
        if std::mem::take(&mut self.ledgers) {
            self.reload |= self.workspace.read_ledgers();
        }
        if self.reload {
            self.workspace.load();
            self.reload = false;
            self.dirty = true;
        }
        if self.dirty {
            self.workspace.evaluate();
            self.dirty = false;
            self.publish()?;
            // An evaluation may have loaded the policy again, over a Rust workspace that moved.
            self.watch_for_campaigns()?;
        }
        // After what the last command said is published: the next never holds it up.
        self.run_commands();
        Ok(())
    }

    /// Starts the campaigns' next command when one is due, on a thread of its own: nothing the
    /// editor asks waits for it. One the policy no longer names is killed.
    fn run_commands(&mut self) {
        // A policy that does not load names nothing, and takes nothing back either.
        let Some(commands) = self.workspace.commands() else {
            return;
        };
        let programs = self.workspace.programs();
        if programs.jobs.borrow_mut().name(commands) {
            self.runner.stop();
        }
        let Some(job) = programs.next() else {
            return;
        };
        let leash = Leash::default();
        self.runner.0 = Some(leash.clone());
        let events = self.events.clone();
        let repo_root = self.mount.root().to_owned();
        std::thread::spawn(move || {
            let said = job.command.run(&repo_root, &leash);
            // Nobody listens once the server has stopped.
            let _ = events.send(Event::Ran(job.id, said));
        });
    }

    fn ran(&mut self, id: u64, said: Printed) {
        // While it still counts as running: what it wrote there itself is not to start it again.
        self.reload |= self.workspace.read_ledgers();
        let programs = self.workspace.programs();
        if programs.jobs.borrow_mut().finished(id, said) {
            self.runner.0 = None;
            self.dirty = true;
        }
    }

    /// What the client is to watch for this policy alone: what its campaigns read, and what a file
    /// owes and is read by no pack.
    fn campaign_patterns(&self) -> Vec<GlobPattern> {
        let reports = self.workspace.report_files().into_iter().map(|file| {
            let named = self.mount.named_of(&file);
            // Each character a glob gives a meaning stands for any one character.
            let literal = |path: &str| path.replace(['*', '?', '[', ']', '{', '}', '!'], "?");
            let base = self
                .relative_patterns
                .then(|| uri_of(&paths::dirname(&named)))
                .flatten();
            if let Some(base_uri) = base {
                GlobPattern::Relative(RelativePattern {
                    base_uri: OneOf::Right(base_uri),
                    pattern: literal(&paths::basename(&named)),
                })
            } else {
                // Without one a client tests a pattern against the whole path.
                let relative = self.workspace.relative(&file);
                GlobPattern::String(format!(
                    "**/{}",
                    literal(relative.trim_start_matches("../"))
                ))
            }
        });
        let mut sources = self.workspace.globs_beyond();
        sources.extend(self.workspace.campaign_globs());
        let sources = sources.into_iter();
        sources.map(GlobPattern::String).chain(reports).collect()
    }

    /// Asks the client to watch what only this policy reads, in place of what the last
    /// policy's did.
    fn watch_for_campaigns(&mut self) -> Result<(), ServerError> {
        const ID: &str = "goodbones-campaign-files";
        let globs = self.campaign_patterns();
        if !self.watches || globs == self.campaign_globs {
            return Ok(());
        }
        if !self.campaign_globs.is_empty() {
            self.send(Message::Request(Request::new(
                "goodbones/unregister-campaign-files".to_owned().into(),
                UnregisterCapability::METHOD.to_owned(),
                UnregistrationParams {
                    unregisterations: vec![Unregistration {
                        id: ID.to_owned(),
                        method: DidChangeWatchedFiles::METHOD.to_owned(),
                    }],
                },
            )))?;
        }
        if !globs.is_empty() {
            let watchers = globs
                .iter()
                .map(|glob| FileSystemWatcher {
                    glob_pattern: glob.clone(),
                    kind: None,
                })
                .collect();
            self.send(Message::Request(Request::new(
                "goodbones/register-campaign-files".to_owned().into(),
                RegisterCapability::METHOD.to_owned(),
                RegistrationParams {
                    registrations: vec![Registration {
                        id: ID.to_owned(),
                        method: DidChangeWatchedFiles::METHOD.to_owned(),
                        register_options: serde_json::to_value(
                            DidChangeWatchedFilesRegistrationOptions { watchers },
                        )
                        .ok(),
                    }],
                },
            )))?;
        }
        self.campaign_globs = globs;
        Ok(())
    }

    fn publish(&mut self) -> Result<(), ServerError> {
        let current = self.workspace.findings().clone();
        let cleared: Vec<String> = self
            .published
            .keys()
            .filter(|file| !current.contains_key(*file))
            .cloned()
            .collect();
        for file in cleared {
            self.send_diagnostics(&file, &[])?;
        }
        for (file, findings) in &current {
            if self.published.get(file) != Some(findings) {
                self.send_diagnostics(file, findings)?;
            }
        }
        self.published = current;
        Ok(())
    }

    fn send_diagnostics(&self, file: &str, findings: &[Finding]) -> Result<(), ServerError> {
        let Some(uri) = self.uri_at(file) else {
            return Ok(());
        };
        let diagnostics = findings
            .iter()
            .map(|finding| self.diagnostic(finding))
            .collect();
        self.send(Message::Notification(Notification::new(
            PublishDiagnostics::METHOD.to_owned(),
            PublishDiagnosticsParams::new(uri, diagnostics, None),
        )))
    }

    fn location_of(&self, site: &ManifestSite) -> Option<Location> {
        let position = self.workspace.manifest_text(&site.file).map_or_else(
            || {
                Position::new(
                    u32::try_from(site.line.saturating_sub(1)).unwrap_or(0),
                    u32::try_from(site.column.saturating_sub(1)).unwrap_or(0),
                )
            },
            |text| LineIndex::new(text).at_line_column(site.line, site.column),
        );
        Some(Location::new(
            self.uri_at(&site.file)?,
            Range::new(position, position),
        ))
    }

    fn diagnostic(&self, finding: &Finding) -> Diagnostic {
        let related = finding
            .rule_site
            .as_ref()
            .and_then(|site| self.location_of(site))
            .map(|location| {
                vec![DiagnosticRelatedInformation {
                    location,
                    message: format!("the rule {} is stated here", finding.code),
                }]
            });
        Diagnostic {
            range: finding.range,
            severity: Some(match finding.severity {
                Severity::Error => DiagnosticSeverity::ERROR,
                Severity::Warning => DiagnosticSeverity::WARNING,
                Severity::Information => DiagnosticSeverity::INFORMATION,
            }),
            code: Some(NumberOrString::String(finding.code.clone())),
            source: Some(SOURCE.to_owned()),
            message: finding.message.clone(),
            related_information: related,
            data: match (&finding.fingerprint, &finding.specifier, &finding.ratchet) {
                (Some(fingerprint), _, _) if finding.ledgered => {
                    Some(serde_json::json!({ "fingerprint": fingerprint, "ledgered": true }))
                }
                (Some(fingerprint), _, _) => {
                    Some(serde_json::json!({ "fingerprint": fingerprint }))
                }
                (None, Some(specifier), _) => Some(serde_json::json!({ "specifier": specifier })),
                (None, None, Some(ratchet)) => Some(serde_json::json!({ "ratchet": ratchet })),
                (None, None, None) => None,
            },
            ..Diagnostic::default()
        }
    }

    /// Handles a batch in order; `true` when the client asked the server to stop. A request is
    /// answered over everything sent before it.
    fn handle(
        &mut self,
        batch: Vec<Message>,
        queue: &Receiver<Event>,
    ) -> Result<bool, ServerError> {
        let cancelled = cancelled_in(&batch);
        let mut batch = batch.into_iter();
        while let Some(message) = batch.next() {
            if is_exit(&message) {
                return Ok(true);
            }
            match message {
                Message::Request(request) if request.method == Shutdown::METHOD => {
                    self.runner.stop();
                    self.send(Message::Response(Response::new_ok(request.id, ())))?;
                    // Nothing but `exit` may follow.
                    if !batch.any(|message| is_exit(&message)) {
                        while let Ok(event) = queue.recv_timeout(Duration::from_secs(30)) {
                            match event {
                                Event::Heard(message) if is_exit(&message) => break,
                                Event::Closed => break,
                                Event::Heard(_) | Event::Ran(..) | Event::Scripted => {}
                            }
                        }
                    }
                    return Ok(true);
                }
                Message::Request(request) if cancelled.contains(&request.id) => {
                    self.send(Message::Response(Response::new_err(
                        request.id,
                        ErrorCode::RequestCanceled as i32,
                        "the client cancelled the request".to_owned(),
                    )))?;
                }
                Message::Request(request) => {
                    self.settle()?;
                    let response = self.respond(request);
                    self.send(Message::Response(response))?;
                }
                Message::Response(_) => {}
                Message::Notification(notification) => self.notified(notification),
            }
        }
        Ok(false)
    }

    /// The absolute path a client's URI names, under the repository as it really is.
    fn path_at(&self, uri: &Uri) -> Option<String> {
        path_of(uri).map(|path| self.mount.real_of(&path))
    }

    /// An absolute path's URI, as the client names the repository.
    fn uri_at(&self, path: &str) -> Option<Uri> {
        uri_of(&self.mount.named_of(path))
    }

    fn relative_of(&self, uri: &Uri) -> Option<String> {
        let path = self.path_at(uri)?;
        let relative = self.workspace.relative(&path);
        (!relative.starts_with("../") && relative != "..").then_some(relative)
    }

    fn notified(&mut self, notification: Notification) {
        match notification.method.as_str() {
            DidOpenTextDocument::METHOD => {
                if let Some(params) =
                    extract::<DidOpenTextDocumentParams>(&notification.method, notification.params)
                    && let Some(file) = self.relative_of(&params.text_document.uri)
                {
                    self.workspace.open(file, params.text_document.text);
                    self.dirty = true;
                }
            }
            DidChangeTextDocument::METHOD => {
                if let Some(params) = extract::<DidChangeTextDocumentParams>(
                    &notification.method,
                    notification.params,
                ) && let Some(file) = self.relative_of(&params.text_document.uri)
                    && let Some(change) = params.content_changes.into_iter().last()
                {
                    // Full sync: the last change is the whole text.
                    self.workspace.open(file, change.text);
                    self.dirty = true;
                }
            }
            DidCloseTextDocument::METHOD => {
                if let Some(params) =
                    extract::<DidCloseTextDocumentParams>(&notification.method, notification.params)
                    && let Some(file) = self.relative_of(&params.text_document.uri)
                {
                    self.workspace.close(&file);
                    self.dirty = true;
                }
            }
            DidSaveTextDocument::METHOD => {
                // Of a document outside the repository only a report is anything to this server.
                // A client that watches nothing still saves: what it saves has changed on disk. An
                // open source is already evaluated as it stands, unless it is new to the tree.
                if let Some(params) =
                    extract::<DidSaveTextDocumentParams>(&notification.method, notification.params)
                {
                    let Some(file) = self.relative_of(&params.text_document.uri) else {
                        self.watched(&params.text_document.uri, FileChangeType::CHANGED);
                        return;
                    };
                    if self.workspace.saved() {
                        self.dirty = true;
                    }
                    let path = self.workspace.absolute(&file);
                    if !self.workspace.would_walk(&file) || self.workspace.is_module(&path) {
                        self.watched(&params.text_document.uri, FileChangeType::CHANGED);
                    } else if !self.workspace.is_walked(&file) {
                        self.reload = true;
                    }
                }
            }
            DidChangeWatchedFiles::METHOD => {
                if let Some(params) = extract::<DidChangeWatchedFilesParams>(
                    &notification.method,
                    notification.params,
                ) {
                    for change in params.changes {
                        self.watched(&change.uri, change.typ);
                    }
                }
            }
            _ => {}
        }
    }

    fn watched(&mut self, uri: &Uri, change: FileChangeType) {
        let Some(relative) = self.relative_of(uri) else {
            let is_report = |path: String| self.workspace.is_report(&path);
            if self.path_at(uri).is_some_and(is_report) {
                self.workspace.reported();
                self.dirty = true;
            }
            return;
        };
        let path = self.workspace.absolute(&relative);
        self.workspace.changed(&relative);
        self.ledgers |= self.workspace.is_ledger(&path);
        if self.workspace.is_module(&path) {
            self.reload = true;
        }
        if self.reload {
            return;
        }
        if self.workspace.is_report(&path) {
            self.workspace.reported();
            self.dirty = true;
        }
        if self.workspace.would_walk(&relative) {
            if change == FileChangeType::CHANGED {
                self.workspace.touched(&relative);
                self.workspace.disk_moved();
                self.dirty = true;
            } else {
                // A file created or deleted changes the walk, and what the resolvers have seen.
                self.reload = true;
            }
            return;
        }
        if self.workspace.is_indexed(&relative) {
            if change == FileChangeType::CHANGED && self.workspace.is_loaded() {
                self.workspace.touched(&relative);
                self.workspace.disk_moved();
                self.dirty = true;
            } else {
                self.reload = true;
            }
            return;
        }
        let is_baseline = self
            .workspace
            .policy()
            .and_then(|policy| policy.config.baseline.as_deref())
            .is_some_and(|baseline| self.workspace.absolute(baseline) == path);
        if is_baseline {
            // The baseline is read at every evaluation.
            self.dirty = true;
            return;
        }
        let name = path.rsplit('/').next().unwrap_or("");
        let resolver_reads =
            (name.starts_with("tsconfig") && name.ends_with(".json")) || name == "package.json";
        // A root may be a folder the walk enters only when it is named.
        let leaves_out = name == ".gitignore"
            && (self.workspace.walks_beside(&relative)
                || self.workspace.asked_what_it_leaves_out(&relative));
        let is_manifest = self.workspace.reloads_on(&path)
            || (MANIFEST_FILENAMES.contains(&name) && !relative.contains('/'));
        if (resolver_reads && !is_never_walked(&relative))
            || leaves_out
            || is_manifest
            || (change != FileChangeType::CHANGED
                && self
                    .workspace
                    .matters(&relative, change == FileChangeType::CREATED))
        {
            self.reload = true;
        } else if self.workspace.is_read_beyond(&relative)
            || self
                .workspace
                .campaigns_ask(&relative, change != FileChangeType::CHANGED)
        {
            self.workspace.disk_moved();
            self.dirty = true;
        }
        if change == FileChangeType::CREATED && self.workspace.may_hold_crates(&relative) {
            self.workspace.index_moved();
            self.dirty = true;
        }
    }

    fn respond(&self, request: Request) -> Response {
        let id = request.id.clone();
        let result = match request.method.as_str() {
            HoverRequest::METHOD => extract::<HoverParams>(&request.method, request.params)
                .map(|params| serde_json::to_value(self.hover(&params))),
            GotoDefinition::METHOD => {
                extract::<GotoDefinitionParams>(&request.method, request.params)
                    .map(|params| serde_json::to_value(self.definition(&params)))
            }
            CodeActionRequest::METHOD => {
                extract::<CodeActionParams>(&request.method, request.params)
                    .map(|params| serde_json::to_value(self.code_actions(&params)))
            }
            _ => {
                return Response::new_err(
                    id,
                    ErrorCode::MethodNotFound as i32,
                    format!("goodbones-lsp does not answer {}", request.method),
                );
            }
        };
        match result {
            Some(Ok(value)) => Response::new_ok(id, value),
            _ => Response::new_err(
                id,
                ErrorCode::InvalidParams as i32,
                "the parameters do not read".to_owned(),
            ),
        }
    }

    fn findings_at(&self, uri: &Uri) -> &[Finding] {
        self.path_at(uri)
            .and_then(|path| self.workspace.findings().get(&path))
            .map_or(&[], Vec::as_slice)
    }

    fn hover(&self, params: &HoverParams) -> Option<Hover> {
        let document = &params.text_document_position_params;
        let file = self.relative_of(&document.text_document.uri)?;
        let text = self.workspace.text_of(&file)?;
        let markdown = hover_markdown(&self.workspace, &file, &text, document.position)?;
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: markdown,
            }),
            range: None,
        })
    }

    /// From a diagnostic to the manifest node that states its rule.
    fn definition(&self, params: &GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
        let document = &params.text_document_position_params;
        let locations: Vec<Location> = self
            .findings_at(&document.text_document.uri)
            .iter()
            .filter(|finding| contains(&finding.range, document.position))
            .filter_map(|finding| finding.rule_site.as_ref())
            .filter_map(|site| self.location_of(site))
            .collect();
        match locations.len() {
            0 => None,
            1 => locations
                .into_iter()
                .next()
                .map(GotoDefinitionResponse::Scalar),
            _ => Some(GotoDefinitionResponse::Array(locations)),
        }
    }

    /// The fixes the language carries out, for the diagnostics under the range.
    #[expect(
        clippy::mutable_key_type,
        reason = "`WorkspaceEdit::changes` is lsp-types' `HashMap<Uri, _>`, and its `Uri` hashes its text, which never changes"
    )]
    fn code_actions(&self, params: &CodeActionParams) -> Vec<CodeActionOrCommand> {
        let uri = &params.text_document.uri;
        self.findings_at(uri)
            .iter()
            .filter(|finding| overlaps(&finding.range, &params.range))
            .filter_map(|finding| {
                let fix = finding.fix.clone()?;
                let mut changes = std::collections::HashMap::new();
                changes.insert(uri.clone(), vec![fix]);
                Some(CodeActionOrCommand::CodeAction(CodeAction {
                    title: "Import each name from its own subpath".to_owned(),
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: Some(vec![self.diagnostic(finding)]),
                    edit: Some(WorkspaceEdit::new(changes)),
                    is_preferred: Some(true),
                    ..CodeAction::default()
                }))
            })
            .collect()
    }
}
