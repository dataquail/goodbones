//! The engine a policy load runs its modules in. `QuickJS` lives on a thread of its own, for two
//! reasons: its stack is then one this crate sized, and a module stuck where no interrupt reaches
//! can be left behind. The caller's thread keeps the facts and the syntax tree, and answers for
//! them while it waits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Instant;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::json_quote;
use goodbones_core::ports::syntax_matcher::SyntaxTree;
use goodbones_core::ports::{ModuleManifest, ModuleReader};
use serde_json::{Value as Json, json};

use crate::bounds::{Bounds, THREAD_STACK_BYTES};
use crate::error::JsError;
use crate::infrastructure::{ConsoleLive, ModuleFilesLive};
use crate::ports::{Console, ModuleFiles, Stamp};
use crate::quarantine::Quarantine;
use crate::sandbox::{Setup, Shared, contained, run};
use crate::wire::{Answer, Ask, Done, Event, Exported, FunctionId, Job, ModuleId, Told};

/// What an engine is built from.
pub struct JsOptions {
    /// The repository, absolute. No module outside it is loaded.
    pub repo_root: String,
    pub files: Arc<dyn ModuleFiles>,
    pub console: Arc<dyn Console>,
    /// The locale `localeCompare` orders by, as `Collation::locale` gives it.
    pub locale: Option<String>,
    pub bounds: Bounds,
    /// A host that loads policies for as long as it lives hands every engine the same one.
    pub quarantine: Quarantine,
}

impl JsOptions {
    /// The disk, standard error and the bounds as they are.
    pub fn live(repo_root: &str, locale: Option<&str>) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            files: Arc::new(ModuleFilesLive),
            console: Arc::new(ConsoleLive),
            locale: locale.map(ToOwned::to_owned),
            bounds: Bounds::default(),
            quarantine: Quarantine::new(),
        }
    }

    #[must_use]
    pub fn with_quarantine(mut self, quarantine: &Quarantine) -> Self {
        self.quarantine = quarantine.clone();
        self
    }
}

/// The one file a function is asked about.
pub struct CallInput<'i> {
    pub file: &'i str,
    pub text: &'i str,
    pub facts: &'i SourceFacts,
    pub syntax: Option<&'i dyn SyntaxTree>,
}

struct Thread {
    jobs: Sender<Job>,
    events: Receiver<Event>,
}

#[derive(Default)]
struct State {
    /// Started by the first module: a policy that names none starts no thread.
    thread: Option<Thread>,
    /// Why nothing more is run: a module ran out of time, or the thread ended.
    failed: Option<JsError>,
    /// The modules evaluated, by real path.
    modules: HashMap<String, ModuleId>,
    /// The entry module each function came from, and the functions a manifest wrote inline.
    functions: HashMap<usize, String>,
    inline: HashMap<String, FunctionId>,
    /// The manifest, when it is not itself a module.
    watched: Vec<(String, Option<Stamp>)>,
}

/// One per policy load: a module is evaluated once in it, as its file is when it is first named,
/// so an edited module is read again by the next load.
pub struct JsEngine {
    options: JsOptions,
    shared: Arc<Shared>,
    state: RefCell<State>,
}

impl JsEngine {
    pub fn new(options: JsOptions) -> Self {
        Self {
            options,
            shared: Arc::new(Shared::new()),
            state: RefCell::default(),
        }
    }

    /// Names a file whose change lets a module that timed out run again: the manifest.
    pub fn watch(&self, path: &str) {
        let stamp = self.options.files.stamp(path);
        self.state
            .borrow_mut()
            .watched
            .push((path.to_owned(), stamp));
    }

    /// Evaluates the module at an absolute path, once.
    pub fn import(&self, path: &str) -> Result<ModuleId, JsError> {
        let files = self.options.files.as_ref();
        let root = files.real_path(&self.options.repo_root).map_err(|error| {
            JsError::Refused(format!(
                "the repository '{}' cannot be read: {error}",
                self.options.repo_root
            ))
        })?;
        let real = contained(files, &root, path).map_err(JsError::Refused)?;
        if let Some(known) = self.state.borrow().modules.get(&real) {
            return Ok(*known);
        }
        self.refuse_failed()?;
        if let Some(held) = self.options.quarantine.holds(&real, files) {
            self.state.borrow_mut().failed = Some(held.clone());
            return Err(held);
        }
        self.start(root)?;
        let what = format!("the module {}", json_quote(&self.shown(path)));
        let job = Job::Import {
            real: real.clone(),
            what: what.clone(),
        };
        match self.ask(job, &what, &real, None)? {
            Done::Imported(id) => {
                self.state.borrow_mut().modules.insert(real, id);
                Ok(id)
            }
            _ => Err(JsError::Stopped(what)),
        }
    }

    /// The function a module exports under a name.
    pub fn function(&self, module: ModuleId, name: &str) -> Result<Exported, JsError> {
        let entry = self.entry_of(module);
        let job = Job::Export {
            module,
            name: name.to_owned(),
        };
        let what = format!("the export {}", json_quote(name));
        match self.ask(job, &what, &entry, None)? {
            Done::Exported(found) => {
                if let Exported::Function(id) = &found {
                    self.state.borrow_mut().functions.insert(id.0, entry);
                }
                Ok(found)
            }
            _ => Err(JsError::Stopped(what)),
        }
    }

    /// A function the manifest wrote inline, by the name its term was given.
    pub fn inline_function(&self, name: &str) -> Option<FunctionId> {
        self.state.borrow().inline.get(name).copied()
    }

    /// Calls a function with one file. `what` names it in an error: its `module#export`.
    pub fn call(
        &self,
        function: FunctionId,
        what: &str,
        input: &CallInput<'_>,
    ) -> Result<Answer, JsError> {
        let entry = self
            .state
            .borrow()
            .functions
            .get(&function.0)
            .cloned()
            .unwrap_or_default();
        let what = format!("the function {}", json_quote(what));
        let job = Job::Call {
            function,
            what: what.clone(),
            file: input.file.to_owned(),
            text: input.text.to_owned(),
            parsed: input.syntax.is_some(),
        };
        match self.ask(job, &what, &entry, Some(input))? {
            Done::Answered(answer) => Ok(answer),
            _ => Err(JsError::Stopped(what)),
        }
    }

    /// A path as the repository names it.
    fn shown(&self, path: &str) -> String {
        path.strip_prefix(&format!(
            "{}/",
            self.options.repo_root.trim_end_matches('/')
        ))
        .unwrap_or(path)
        .to_owned()
    }

    fn entry_of(&self, module: ModuleId) -> String {
        self.state
            .borrow()
            .modules
            .iter()
            .find(|(_, id)| **id == module)
            .map(|(real, _)| real.clone())
            .unwrap_or_default()
    }

    fn refuse_failed(&self) -> Result<(), JsError> {
        self.state.borrow().failed.clone().map_or(Ok(()), Err)
    }

    fn start(&self, root: String) -> Result<(), JsError> {
        let mut state = self.state.borrow_mut();
        if state.thread.is_some() {
            return Ok(());
        }
        let (jobs, jobs_in) = channel();
        let (events_out, events) = channel();
        let setup = Setup {
            root,
            files: Arc::clone(&self.options.files),
            console: Arc::clone(&self.options.console),
            locale: self.options.locale.clone(),
            bounds: self.options.bounds,
            shared: Arc::clone(&self.shared),
        };
        self.shared
            .set_deadline(Instant::now() + self.options.bounds.call_timeout);
        std::thread::Builder::new()
            .name("goodbones-js".to_owned())
            .stack_size(THREAD_STACK_BYTES)
            .spawn(move || run(setup, jobs_in, events_out))
            .map_err(|error| JsError::Stopped(format!("its thread: {error}")))?;
        state.thread = Some(Thread { jobs, events });
        Ok(())
    }

    /// Sends a job and answers for the file until it is done or out of time.
    fn ask(
        &self,
        job: Job,
        what: &str,
        entry: &str,
        input: Option<&CallInput<'_>>,
    ) -> Result<Done, JsError> {
        self.refuse_failed()?;
        let answered = self.answered(job, what, input);
        if let Err(error @ (JsError::TimedOut { .. } | JsError::Stopped(_))) = &answered {
            self.fail(error, entry);
        }
        answered
    }

    /// Nothing more runs in this engine, and a module that timed out is held out of the next.
    fn fail(&self, error: &JsError, entry: &str) {
        let mut state = self.state.borrow_mut();
        state.failed = Some(error.clone());
        // Dropping the channels ends the thread once it comes back, if it ever does.
        state.thread = None;
        if matches!(error, JsError::TimedOut { .. }) {
            let mut files = self.shared.loaded();
            files.extend(state.watched.iter().cloned());
            self.options.quarantine.hold(entry, files, error.clone());
        }
    }

    fn answered(
        &self,
        job: Job,
        what: &str,
        input: Option<&CallInput<'_>>,
    ) -> Result<Done, JsError> {
        let state = self.state.borrow();
        let stopped = || JsError::Stopped(what.to_owned());
        let thread = state.thread.as_ref().ok_or_else(stopped)?;
        let bounds = self.options.bounds;
        let mut deadline = Instant::now() + bounds.call_timeout;
        let mut uncounted = bounds.answer_timeout;
        self.shared.interrupted.store(false, Ordering::SeqCst);
        self.shared.set_deadline(deadline);
        thread.jobs.send(job).map_err(|_| stopped())?;
        loop {
            let wait = (deadline + bounds.abandon_grace).saturating_duration_since(Instant::now());
            match thread.events.recv_timeout(wait) {
                Ok(Event::Done(done)) => return done,
                Ok(Event::Ask(ask)) => {
                    let asked = Instant::now();
                    let told = input.map_or_else(
                        || Told::Refused("there is no file to ask about".to_owned()),
                        |input| tell(input, &ask),
                    );
                    let spent = asked.elapsed().min(uncounted);
                    uncounted -= spent;
                    deadline += spent;
                    self.shared.set_deadline(deadline);
                    thread.jobs.send(Job::Told(told)).map_err(|_| stopped())?;
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(JsError::TimedOut {
                        what: what.to_owned(),
                        limit: bounds.call_timeout,
                    });
                }
                Err(RecvTimeoutError::Disconnected) => return Err(stopped()),
            }
        }
    }
}

/// `SourceFacts` as the TypeScript engine's object reads, its `Map` as its entries.
fn facts_json(facts: &SourceFacts) -> Json {
    let mut out = json!({
        "specifiers": facts.specifiers,
        "bindings": facts.bindings.iter().collect::<Vec<_>>(),
        "memberSites": facts.member_sites,
        "exportSites": facts.export_sites,
    });
    if let (false, Some(object)) = (facts.limits.is_empty(), out.as_object_mut()) {
        object.insert("limits".to_owned(), json!(facts.limits));
    }
    out
}

fn tell(input: &CallInput<'_>, ask: &Ask) -> Told {
    let no_tree = || Told::Refused("the file has no syntax tree".to_owned());
    match ask {
        Ask::Facts => Told::Json(facts_json(input.facts).to_string()),
        Ask::FindAll(rule) => {
            let Some(syntax) = input.syntax else {
                return no_tree();
            };
            let rule: Json = match serde_json::from_str(rule) {
                Ok(rule) => rule,
                Err(error) => {
                    return Told::Refused(format!("the syntax rule is not data: {error}"));
                }
            };
            match syntax.find_all(&rule) {
                Ok(found) => Told::Json(
                    found
                        .iter()
                        .map(|one| {
                            json!({
                                "text": one.text,
                                "captures": one.captures.iter().collect::<Vec<_>>(),
                                "range": one.range,
                                "anchor": one.anchor,
                            })
                        })
                        .collect::<Json>()
                        .to_string(),
                ),
                Err(error) => Told::Refused(error.to_string()),
            }
        }
        Ask::AnchorAt(position) => input
            .syntax
            .map_or_else(no_tree, |syntax| Told::Anchor(syntax.anchor_at(*position))),
    }
}

impl ModuleReader for JsEngine {
    fn read_module(&self, config_path: &str) -> Result<ModuleManifest, String> {
        let what = format!("the module {}", json_quote(&paths::basename(config_path)));
        let module = self
            .import(config_path)
            .map_err(|error| error.to_string())?;
        let entry = self.entry_of(module);
        let job = Job::Manifest {
            module,
            what: what.clone(),
        };
        match self
            .ask(job, &what, &entry, None)
            .map_err(|error| error.to_string())?
        {
            Done::Manifest(read, functions) => {
                let mut state = self.state.borrow_mut();
                for (name, id) in functions {
                    state.functions.insert(id.0, entry.clone());
                    state.inline.insert(name, id);
                }
                Ok(read)
            }
            _ => Err(JsError::Stopped(what).to_string()),
        }
    }
}
