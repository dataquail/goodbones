//! The engine a policy load runs its modules in. `QuickJS` lives on a thread of its own, for two
//! reasons: its stack is then one this crate sized, and a module stuck where no interrupt reaches
//! can be left behind. A call hands the thread its own facts and a share of the syntax tree, so
//! whatever a module asks of them runs there too, and the caller only ever waits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::json_quote;
use goodbones_core::ports::syntax_matcher::SyntaxTree;
use goodbones_core::ports::{ModuleManifest, ModuleReader};

use crate::bounds::{Bounds, THREAD_STACK_BYTES};
use crate::error::JsError;
use crate::infrastructure::{ConsoleLive, ModuleFilesLive, StopwatchLive};
use crate::ports::{Console, ModuleFiles, Stamp, Stopwatch};
use crate::quarantine::{Alive, Held, Quarantine};
use crate::sandbox::{Setup, Shared, contained, note_names, run};
use crate::wire::{Answer, Done, Exported, FunctionId, Job, ModuleId};

/// What an engine is built from.
pub struct JsOptions {
    /// The repository, absolute. No module outside it is loaded.
    pub repo_root: String,
    pub files: Arc<dyn ModuleFiles>,
    pub console: Arc<dyn Console>,
    /// What the time in `bounds` is read from.
    pub stopwatch: Arc<dyn Stopwatch>,
    /// The locale `localeCompare` orders by, as `Collation::locale` gives it.
    pub locale: Option<String>,
    pub bounds: Bounds,
    /// A host that loads policies for as long as it lives hands every engine the same one.
    pub quarantine: Quarantine,
}

impl JsOptions {
    /// The disk, standard error, the clock and the bounds as they are.
    pub fn live(repo_root: &str, locale: Option<&str>) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            files: Arc::new(ModuleFilesLive),
            console: Arc::new(ConsoleLive),
            stopwatch: Arc::new(StopwatchLive),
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
    done: Receiver<Result<Done, JsError>>,
    alive: Alive,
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
        let shared = Arc::new(Shared::new(Arc::clone(&options.stopwatch)));
        Self {
            options,
            shared,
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

    /// Every file that can change what a module answers, and what it was as it was read: those
    /// named to [`JsEngine::watch`], and each module asked for so far, by its real path and by
    /// every other name it was reached by. One that was not there is among them.
    pub fn files(&self) -> Vec<(String, Option<Stamp>)> {
        self.files_of(&self.state.borrow())
    }

    fn files_of(&self, state: &State) -> Vec<(String, Option<Stamp>)> {
        let mut files = self.shared.loaded();
        files.extend(state.watched.iter().cloned());
        files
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
        note_names(&self.shared, files, path);
        let real =
            contained(files, &root, path).map_err(|detail| JsError::Refused(detail).printable())?;
        if let Some(known) = self.state.borrow().modules.get(&real) {
            return Ok(*known);
        }
        self.refuse_failed()?;
        let held = self.options.quarantine.holds(&real, files);
        if let Some(held) = held.filter(|one| !one.in_a_call) {
            self.state.borrow_mut().failed = Some(held.error.clone());
            return Err(held.error);
        }
        self.start(root)?;
        let what = format!("the module {}", json_quote(&self.shown(path)));
        let job = Job::Import {
            real: real.clone(),
            what: what.clone(),
        };
        match self.ask(job, &what, &real)? {
            Done::Imported(id) => {
                self.state.borrow_mut().modules.insert(real, id);
                Ok(id)
            }
            Done::Exported(_) | Done::Manifest(..) | Done::Answered(_) => {
                Err(JsError::Stopped(what))
            }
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
        match self.ask(job, &what, &entry)? {
            Done::Exported(found) => {
                if let Exported::Function(id) = &found {
                    self.state.borrow_mut().functions.insert(id.0, entry);
                }
                Ok(found)
            }
            Done::Imported(_) | Done::Manifest(..) | Done::Answered(_) => {
                Err(JsError::Stopped(what))
            }
        }
    }

    /// A function the manifest wrote inline, by the name its term was given.
    pub fn inline_function(&self, name: &str) -> Option<FunctionId> {
        self.state.borrow().inline.get(name).copied()
    }

    /// Whether nothing more is run in this engine.
    pub fn has_failed(&self) -> bool {
        self.state.borrow().failed.is_some()
    }

    /// The module a function came from and why it is not called, when the module is in quarantine.
    pub fn held(&self, function: FunctionId) -> Option<(String, JsError)> {
        let entry = self.entry_of_function(function);
        let files = self.options.files.as_ref();
        let held = self.options.quarantine.holds(&entry, files)?;
        Some((entry, held.error))
    }

    fn entry_of_function(&self, function: FunctionId) -> String {
        let state = self.state.borrow();
        state
            .functions
            .get(&function.0)
            .cloned()
            .unwrap_or_default()
    }

    /// Calls a function with one file. `what` names it in an error: its `module#export`.
    pub fn call(
        &self,
        function: FunctionId,
        what: &str,
        input: &CallInput<'_>,
    ) -> Result<Answer, JsError> {
        self.refuse_failed()?;
        match self.held(function) {
            Some((_, error)) => Err(error),
            None => self.probe(function, what, input),
        }
    }

    /// The same, of a module held since a call too: a policy that is loaded again asks its
    /// probes again, which are not what the module ran out of time on.
    pub fn probe(
        &self,
        function: FunctionId,
        what: &str,
        input: &CallInput<'_>,
    ) -> Result<Answer, JsError> {
        let entry = self.entry_of_function(function);
        let what = format!("the function {}", json_quote(what));
        let job = Job::Call {
            function,
            what: what.clone(),
            file: input.file.to_owned(),
            text: input.text.to_owned(),
            facts: Box::new(input.facts.clone()),
            syntax: input.syntax.map(SyntaxTree::shared),
        };
        match self.ask(job, &what, &entry)? {
            Done::Answered(answer) => Ok(answer),
            Done::Imported(_) | Done::Exported(_) | Done::Manifest(..) => {
                Err(JsError::Stopped(what))
            }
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
        self.options.quarantine.admits()?;
        let (jobs, jobs_in) = channel();
        let (done_out, done) = channel();
        let setup = Setup {
            root,
            files: Arc::clone(&self.options.files),
            console: Arc::clone(&self.options.console),
            locale: self.options.locale.clone(),
            bounds: self.options.bounds,
            shared: Arc::clone(&self.shared),
        };
        self.shared
            .set_deadline(self.shared.now() + self.options.bounds.call_timeout);
        let token = Arc::new(());
        let alive = Arc::downgrade(&token);
        std::thread::Builder::new()
            .name("goodbones-js".to_owned())
            .stack_size(THREAD_STACK_BYTES)
            .spawn(move || {
                // Held until the module, and all that is left of it, is gone.
                let _token = token;
                run(setup, &jobs_in, &done_out);
            })
            .map_err(|error| JsError::Stopped(format!("its thread: {error}")))?;
        state.thread = Some(Thread { jobs, done, alive });
        Ok(())
    }

    /// Sends a job and waits until it is done or out of time.
    fn ask(&self, job: Job, what: &str, entry: &str) -> Result<Done, JsError> {
        self.refuse_failed()?;
        let in_a_call = matches!(job, Job::Call { .. });
        let answered = self.answered(job, what).map_err(JsError::printable);
        if let Err(error @ (JsError::TimedOut { .. } | JsError::Stopped(_))) = &answered {
            self.fail(error, entry, in_a_call);
        }
        answered
    }

    /// Nothing more runs in this engine, and what timed out is held out of the next.
    fn fail(&self, error: &JsError, entry: &str, in_a_call: bool) {
        let mut state = self.state.borrow_mut();
        state.failed = Some(error.clone());
        // Dropping the channels ends the thread once it comes back, if it ever does.
        let alive = state.thread.take().map(|thread| thread.alive);
        if matches!(error, JsError::TimedOut { .. }) {
            self.options.quarantine.hold(Held {
                entry: entry.to_owned(),
                files: self.files_of(&state),
                error: error.clone(),
                in_a_call,
                thread: alive.unwrap_or_default(),
            });
        }
    }

    fn answered(&self, job: Job, what: &str) -> Result<Done, JsError> {
        let state = self.state.borrow();
        let stopped = || JsError::Stopped(what.to_owned());
        let thread = state.thread.as_ref().ok_or_else(stopped)?;
        let bounds = self.options.bounds;
        self.shared.interrupted.store(false, Ordering::SeqCst);
        let deadline = self.shared.now() + bounds.call_timeout;
        self.shared.set_deadline(deadline);
        thread.jobs.send(job).map_err(|_| stopped())?;
        let abandoned = deadline + bounds.abandon_grace;
        loop {
            let left = abandoned.saturating_duration_since(self.shared.now());
            match thread.done.recv_timeout(left) {
                Ok(done) => return done,
                // Waited for by the process's clock, and judged by the one it was given.
                Err(RecvTimeoutError::Timeout) if self.shared.now() < abandoned => {}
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
            .ask(job, &what, &entry)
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
            Done::Imported(_) | Done::Exported(_) | Done::Answered(_) => {
                Err(JsError::Stopped(what).to_string())
            }
        }
    }
}
