//! The JavaScript a policy names: a module manifest, and the functions of its campaigns' `fn`
//! terms. One import or call may take as long as `goodbones_js::bounds::CALL_TIMEOUT` lets it, so
//! none is made on the server's thread: one thread of this server's life makes them in turn, and
//! holds the one quarantine that a module which ran out of time is kept in.
//!
//! Whoever asks waits a moment for the answer, which is all a healthy function needs. Past
//! [`PATIENCE`], spent once for a whole load or evaluation, it goes on without: what it makes is
//! discarded ([`Heard::waits`] says so), what stood before stands, and the server is woken when
//! everything asked has been answered.
//!
//! Who may use an answer is settled by what it was made from, and never by when it arrives:
//!
//! - A *session* is one set of modules, as the stamps of their files were when they were loaded.
//!   Every question and every answer is of one. It is over once a file has another stamp, whoever
//!   notices first, and its answers are nobody's then.
//! - Within it an answer is of the text and the facts it was given, so that an edit asks about the
//!   one file it moved.
//! - A *load* has a number, the same for as long as it waits. What it asked is kept until it
//!   stands, however much that is: it starts again each time it is woken, and would never end if
//!   an answer it needs had gone.
//!
//! A module that ran out of time in a call is *stopped*: none of its functions is called, and the
//! other modules go on in another engine. It is let go when it moves, or when the user shows they
//! are done with an edit: a save, or a change on the disk to a file it timed out on. Then, once
//! its thread has ended, it is asked again.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use goodbones_campaigns::infrastructure::campaign_functions_live::{
    CampaignFunctionsLive, functions_named_in,
};
use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_campaigns::modules::detectors::domain::evaluate::EvaluationError;
use goodbones_campaigns::ports::{
    CampaignFunctions, FunctionAnswer, FunctionFailed, FunctionInput,
};
use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::value::Value;
use goodbones_core::ports::syntax_matcher::SyntaxMatcher;
use goodbones_core::ports::{ModuleManifest, ModuleReader};
use goodbones_js::infrastructure::ModuleFilesLive;
use goodbones_js::ports::{ModuleFiles as _, Stamp};
use goodbones_js::{JsEngine, JsOptions, Quarantine};

/// How long one load or one evaluation waits for JavaScript, over all it asks.
pub(crate) const PATIENCE: Duration = Duration::from_millis(100);

/// How many texts of a file a function's answers are kept for, beside those a load asked of: as
/// typed and as saved, the two one evaluation may ask of, and as many before them.
const VERSIONS: usize = 4;

/// How often a thread left behind is looked at, while something waits for it to end.
const ENDS: Duration = Duration::from_millis(100);

type Answered = Result<FunctionAnswer, FunctionFailed>;

/// A function and a file, which is how the questions about texts are found.
type About = (String, String);

/// The files modules were loaded from, and what each was then.
type Stamps = Vec<(String, Option<Stamp>)>;

fn have_moved(files: &Stamps) -> bool {
    files
        .iter()
        .any(|(file, stamp)| ModuleFilesLive.stamp(file) != *stamp)
}

/// One question for the thread.
#[derive(PartialEq)]
enum Ask {
    Manifest(String),
    Functions {
        config_path: String,
        files: Vec<String>,
        /// What the manifest's `fn` terms name, and nothing else of it: a manifest may hold a
        /// `NaN`, which is not equal to itself.
        named: Vec<String>,
    },
    Call {
        about: About,
        text: Arc<str>,
        facts: Arc<SourceFacts>,
        /// The file's language has a matcher, which parses it on the thread.
        syntax: bool,
    },
}

impl Ask {
    fn about(&self) -> About {
        match self {
            Self::Call { about, .. } => about.clone(),
            Self::Manifest(_) | Self::Functions { .. } => About::default(),
        }
    }
}

#[derive(Clone)]
enum Said {
    Manifest(Result<ModuleManifest, String>),
    /// The names of the functions that loaded.
    Functions(Result<Vec<String>, LoadError>),
    Call(Answered),
}

/// What a function answered of one text of a file.
struct Version {
    text: Arc<str>,
    facts: Arc<SourceFacts>,
    syntax: bool,
    said: Answered,
    /// The last load that asked; none where only evaluations have.
    load: Option<u64>,
}

/// Questions in the order they were asked, none of them twice.
#[derive(Default)]
struct Queue {
    asks: VecDeque<Arc<Ask>>,
    about: HashMap<About, Vec<Arc<Ask>>>,
}

impl Queue {
    fn is_empty(&self) -> bool {
        self.asks.is_empty()
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    fn push(&mut self, ask: Arc<Ask>) {
        let same = self.about.entry(ask.about()).or_default();
        if !same.contains(&ask) {
            same.push(Arc::clone(&ask));
            self.asks.push_back(ask);
        }
    }

    fn pop(&mut self) -> Option<Arc<Ask>> {
        let ask = self.asks.pop_front()?;
        let about = ask.about();
        if let Some(same) = self.about.get_mut(&about) {
            same.retain(|one| !Arc::ptr_eq(one, &ask));
            if same.is_empty() {
                self.about.remove(&about);
            }
        }
        Some(ask)
    }
}

/// A question, and whether it is a load that asks.
#[derive(Clone)]
struct Asked {
    ask: Arc<Ask>,
    by_load: bool,
}

/// Why a function is not called.
#[derive(Clone)]
struct Stop {
    /// Its module, by its real path.
    entry: String,
    detail: String,
    /// The same, with the function and the file it ran out of time on, as `check` says it.
    message: String,
    /// What this function itself ran out of time on: a file, and its text then.
    on: Vec<(String, Arc<str>)>,
}

#[derive(Default)]
struct State {
    /// Which set of modules the questions are about.
    session: u64,
    /// They have moved, and nothing more is asked of them.
    over: bool,
    /// The number of the last load.
    load: u64,
    /// What a load asked, which goes first, and what an evaluation did.
    loading: Queue,
    judging: Queue,
    /// What the thread is at, and the session it was asked in.
    running: Option<(u64, Asked)>,
    /// What the manifest and the modules answered, the last of each kind.
    loads: Vec<(Arc<Ask>, Said)>,
    /// By function and file, the last used first.
    calls: HashMap<About, Vec<Version>>,
    /// An answer was added since the last were let go.
    grown: bool,
    /// Every file this session's modules were loaded from.
    read: Stamps,
    /// Somebody gave up waiting, and nothing has caught up since: nobody waits meanwhile.
    late: bool,
    /// An evaluation went on without an answer, and is to be told when there is one.
    owed: bool,
    /// The same of a load.
    owed_to_load: bool,
    /// The functions that are not called, by name.
    stopped: HashMap<String, Stop>,
    /// The modules in quarantine.
    held: Vec<String>,
    /// Those among them to let go as soon as may be.
    lifting: HashSet<String>,
    /// So is the next to run out of time: the user was done with an edit while it ran.
    lifting_next: bool,
    /// One was let go since this was last asked.
    lifted: bool,
    /// Too many threads are stuck to start another, and something waits for one to end.
    crowded: bool,
    closed: bool,
}

impl State {
    fn is_idle(&self) -> bool {
        self.loading.is_empty() && self.judging.is_empty() && self.running.is_none()
    }

    fn known(&mut self, ask: &Ask, by_load: bool) -> Option<Said> {
        match ask {
            Ask::Call {
                about,
                text,
                facts,
                syntax,
            } => self.answered(about, by_load, |one| {
                *one.text == **text && one.facts == *facts && one.syntax == *syntax
            }),
            Ask::Manifest(_) | Ask::Functions { .. } => {
                let found = self.loads.iter().find(|(one, _)| **one == *ask);
                found.map(|(_, said)| said.clone())
            }
        }
    }

    fn answered(
        &mut self,
        about: &About,
        by_load: bool,
        is_asked: impl Fn(&Version) -> bool,
    ) -> Option<Said> {
        let versions = self.calls.get_mut(about)?;
        let mut found = versions.remove(versions.iter().position(is_asked)?);
        if by_load {
            found.load = Some(self.load);
        }
        let said = found.said.clone();
        versions.insert(0, found);
        Some(Said::Call(said))
    }

    fn keep(&mut self, asked: &Asked, said: Said) {
        match (&*asked.ask, said) {
            (
                Ask::Call {
                    about,
                    text,
                    facts,
                    syntax,
                },
                Said::Call(said),
            ) => {
                let version = Version {
                    text: Arc::clone(text),
                    facts: Arc::clone(facts),
                    syntax: *syntax,
                    said,
                    load: asked.by_load.then_some(self.load),
                };
                self.calls
                    .entry(about.clone())
                    .or_default()
                    .insert(0, version);
                self.grown = true;
            }
            (_, said) => {
                let kind = std::mem::discriminant(&*asked.ask);
                self.loads
                    .retain(|(one, _)| std::mem::discriminant(&**one) != kind);
                self.loads.push((Arc::clone(&asked.ask), said));
            }
        }
    }

    /// Lets go of old answers: never one the last load asked for, which may be waiting yet.
    fn let_go_of_old(&mut self) {
        if !std::mem::take(&mut self.grown) {
            return;
        }
        let load = Some(self.load);
        for versions in self.calls.values_mut() {
            let mut others = 0;
            versions.retain(|one| {
                let is_other = one.load != load;
                others += usize::from(is_other);
                !is_other || others <= VERSIONS
            });
        }
    }

    fn want(&mut self, asked: Asked) {
        let is_running = self
            .running
            .as_ref()
            .is_some_and(|(session, one)| *session == self.session && one.ask == asked.ask);
        if is_running {
            return;
        }
        if asked.by_load {
            self.loading.push(asked.ask);
        } else {
            self.judging.push(asked.ask);
        }
    }

    /// The next question somebody still needs answered.
    fn next(&mut self) -> Option<Asked> {
        if self.over {
            self.loading.clear();
            self.judging.clear();
        }
        loop {
            let by_load = !self.loading.is_empty();
            let queue = if by_load {
                &mut self.loading
            } else {
                &mut self.judging
            };
            let ask = queue.pop()?;
            let is_stopped = !by_load && self.stopped.contains_key(&ask.about().0);
            if !is_stopped && self.known(&ask, by_load).is_none() {
                return Some(Asked { ask, by_load });
            }
        }
    }

    /// A function ran out of time on a question.
    fn stop(&mut self, ask: &Ask, entry: String, detail: String) {
        let Ask::Call { about, text, .. } = ask else {
            return;
        };
        let (name, file) = about;
        let failed = EvaluationError::Function {
            name: name.clone(),
            file: file.clone(),
            detail: detail.clone(),
        };
        let stop = self.stopped.entry(name.clone()).or_insert_with(|| Stop {
            entry,
            detail,
            message: failed.to_string(),
            on: Vec::new(),
        });
        stop.on.push((file.clone(), Arc::clone(text)));
    }

    /// The functions whose modules are in quarantine, each with its module and why. One stopped
    /// for what another of its module did says what that one did.
    fn stop_only(&mut self, held: Vec<(String, String, String)>) {
        let before = std::mem::take(&mut self.stopped);
        for (name, entry, detail) in held {
            let stop = before.get(&name).cloned().unwrap_or_else(|| {
                let other = before.values().find(|one| one.entry == entry);
                other.map_or_else(
                    || Stop {
                        entry: entry.clone(),
                        message: detail.clone(),
                        detail,
                        on: Vec::new(),
                    },
                    |other| Stop {
                        on: Vec::new(),
                        ..other.clone()
                    },
                )
            });
            self.stopped.insert(name, stop);
        }
    }

    /// Why a function is not called of a text, where it is not.
    fn refusal(&self, about: &About, text: &str, by_load: bool) -> Option<&Stop> {
        let (name, file) = about;
        let ran_out = |(at, held): &(String, Arc<str>)| at == file && **held == *text;
        // What a load probes with is not what the function ran out of time on, as a rule.
        let stop = self.stopped.get(name)?;
        (!by_load || stop.on.iter().any(ran_out)).then_some(stop)
    }

    fn lift_all(&mut self) {
        self.lifting.extend(self.held.iter().cloned());
        self.lifting_next = !self.is_idle();
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// The state moved: something to do, or something done.
    moved: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'s>(&self, state: MutexGuard<'s, State>) -> MutexGuard<'s, State> {
        let waited = self.moved.wait(state);
        waited.unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_for<'s>(
        &self,
        state: MutexGuard<'s, State>,
        time: Duration,
    ) -> (MutexGuard<'s, State>, bool) {
        let waited = self.moved.wait_timeout(state, time);
        let (state, waited) = waited.unwrap_or_else(PoisonError::into_inner);
        (state, waited.timed_out())
    }
}

pub(crate) struct Scripts {
    shared: Arc<Shared>,
    /// How long one load or one evaluation may wait: [`PATIENCE`], but in a test.
    patience: Duration,
    /// What is left of it to this one.
    left: Cell<Duration>,
    /// It is a load that asks.
    loading: Cell<bool>,
    /// A question went unanswered since it was last looked at.
    missed: Cell<bool>,
    /// A function that is not called was asked since it was last looked at, and why it is not.
    refused: RefCell<Option<String>>,
}

/// What something that asked made, and what is to be thought of it.
pub(crate) struct Heard<T> {
    pub made: T,
    /// A question went unanswered, so what was made means nothing yet.
    pub waits: bool,
    /// A function it asked is stopped, for this reason: what was made means nothing.
    pub stopped: Option<String>,
}

impl Scripts {
    /// Starts the thread. `wake` is called on it once everything asked has been answered, when
    /// somebody went on without, and when what may be asked has changed.
    pub(crate) fn new(
        options: impl Fn() -> JsOptions + Send + 'static,
        wake: impl Fn() + Send + 'static,
        patience: Duration,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let theirs = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("goodbones-scripts".to_owned())
            .spawn(move || {
                let quarantine = Quarantine::new();
                let thread = Thread {
                    matcher: AstGrepMatcher::typescript(),
                    engine: &|| JsEngine::new(options().with_quarantine(&quarantine)),
                    quarantine: &quarantine,
                    wake: &wake,
                };
                thread.serve(&theirs);
            })?;
        Ok(Self {
            shared,
            patience,
            left: Cell::new(patience),
            loading: Cell::new(false),
            missed: Cell::new(false),
            refused: RefCell::default(),
        })
    }

    /// The policy is to be loaded again; `waiting` when the last load is still at it, and this is
    /// the same one going on. The modules are imported again when a file they were loaded from has
    /// moved, or when `afresh`: the last load did not stand, and may have met what has gone since.
    pub(crate) fn begin(&self, afresh: bool, waiting: bool) {
        self.patient();
        let mut state = self.shared.lock();
        let load = state.load + u64::from(!waiting);
        state.load = load;
        if afresh || state.over || have_moved(&state.read) {
            *state = State {
                session: state.session + 1,
                load,
                running: state.running.take(),
                late: state.late,
                stopped: std::mem::take(&mut state.stopped),
                held: std::mem::take(&mut state.held),
                lifting: std::mem::take(&mut state.lifting),
                lifting_next: state.lifting_next,
                crowded: state.crowded,
                closed: state.closed,
                ..State::default()
            };
        }
    }

    /// Whether the modules have moved since they were loaded: the policy is to be loaded again.
    pub(crate) fn moved(&self) -> bool {
        let state = self.shared.lock();
        state.over || have_moved(&state.read)
    }

    /// A document was saved: a module that ran out of time, or that is about to, may run again.
    pub(crate) fn saved(&self) {
        self.shared.lock().lift_all();
        self.shared.moved.notify_all();
    }

    /// A file may have changed on the disk: the same, for a function that ran out of time on it.
    pub(crate) fn changed(&self, file: &str, read: impl FnOnce() -> Option<String>) {
        let mut state = self.shared.lock();
        let is_running = match &state.running {
            // The change a save made is heard after the save, when what the save let run may
            // already be reading it.
            Some((_, Asked { ask, .. })) => match &**ask {
                Ask::Call { about, text, .. } if about.1 == file => {
                    read().is_none_or(|now| **text != *now)
                }
                Ask::Manifest(_) | Ask::Functions { .. } | Ask::Call { .. } => false,
            },
            None => false,
        };
        let ran_out = |one: &Stop| one.on.iter().any(|(at, _)| at == file);
        if is_running || state.stopped.values().any(ran_out) {
            state.lift_all();
            self.shared.moved.notify_all();
        }
    }

    /// Whether a module was let go since this was last asked.
    pub(crate) fn lifted(&self) -> bool {
        std::mem::take(&mut self.shared.lock().lifted)
    }

    /// Whether no module can be run until a thread left behind ends.
    pub(crate) fn is_crowded(&self) -> bool {
        self.shared.lock().crowded
    }

    /// What follows may wait a moment again.
    pub(crate) fn patient(&self) {
        self.left.set(self.patience);
    }

    /// The campaigns are to be evaluated: what the last time still wanted is dropped, as all that
    /// is needed is asked again, of the files as they are now. What a load waits for is not.
    pub(crate) fn evaluating(&self) {
        let mut state = self.shared.lock();
        state.judging.clear();
        state.owed = false;
        state.let_go_of_old();
    }

    /// Whether what a load asked has yet to be answered.
    pub(crate) fn is_loading(&self) -> bool {
        let state = self.shared.lock();
        let runs = |(session, one): &(u64, Asked)| *session == state.session && one.by_load;
        !state.loading.is_empty() || state.running.as_ref().is_some_and(runs)
    }

    /// Runs something that may ask.
    pub(crate) fn hearing<T>(&self, act: impl FnOnce() -> T) -> Heard<T> {
        self.missed.set(false);
        self.refused.take();
        let made = act();
        Heard {
            made,
            waits: self.missed.get(),
            stopped: self.refused.take(),
        }
    }

    /// Runs a load, which asks all it needs again each time.
    pub(crate) fn hearing_load<T>(&self, act: impl FnOnce() -> T) -> Heard<T> {
        self.shared.lock().loading.clear();
        self.loading.set(true);
        let heard = self.hearing(act);
        self.loading.set(false);
        heard
    }

    /// The files the modules were loaded from, absolute: by their real paths, and by every name
    /// they were reached by. One that was looked for and is not there is among them.
    pub(crate) fn modules(&self) -> Vec<String> {
        let state = self.shared.lock();
        state.read.iter().map(|(file, _)| file.clone()).collect()
    }

    /// The functions of the policy loaded now. Once its modules have moved they answer nothing.
    pub(crate) fn functions(self: &Rc<Self>) -> Rc<dyn CampaignFunctions> {
        Rc::new(Functions {
            session: self.shared.lock().session,
            scripts: Rc::clone(self),
        })
    }

    /// Imports the modules the manifest's `fn` terms name.
    pub(crate) fn load(
        &self,
        config_path: &str,
        files: &[String],
        manifest: &Value,
    ) -> Result<(), LoadError> {
        let named = functions_named_in(manifest);
        // Nothing to run is nothing to wait for.
        if named.is_empty() {
            return Ok(());
        }
        let ask = Ask::Functions {
            config_path: config_path.to_owned(),
            files: files.to_vec(),
            named: named.into_iter().map(ToOwned::to_owned).collect(),
        };
        match self.ask(ask) {
            Some(Said::Functions(loaded)) => loaded.map(|_| ()),
            _ => Err(LoadError::Thrown(UNANSWERED.to_owned())),
        }
    }

    fn refuse(&self, stop: &Stop, by_load: bool) -> Answered {
        if !by_load {
            self.refused.replace(Some(stop.message.clone()));
        }
        Err(FunctionFailed(stop.detail.clone()))
    }

    fn ask(&self, ask: Ask) -> Option<Said> {
        let asked = Asked {
            ask: Arc::new(ask),
            by_load: self.loading.get(),
        };
        let mut state = self.shared.lock();
        if let Some(said) = state.known(&asked.ask, asked.by_load) {
            return Some(said);
        }
        if !state.over {
            state.want(asked.clone());
            // With no room for an engine the thread looks for itself, however much is asked.
            if !state.crowded {
                self.shared.moved.notify_all();
            }
        }
        while !state.late && !state.over && !state.crowded {
            let started = Instant::now();
            let left = self.left.get();
            let (next, timed_out) = self.shared.wait_for(state, left);
            state = next;
            self.left.set(left.saturating_sub(started.elapsed()));
            if let Some(said) = state.known(&asked.ask, asked.by_load) {
                return Some(said);
            }
            // It ran out of time while this waited. That is no answer to keep, and nobody is told
            // of it who has not gone on without one yet.
            if let Ask::Call { about, text, .. } = &*asked.ask
                && let Some(stop) = state.refusal(about, text, asked.by_load)
            {
                return Some(Said::Call(self.refuse(stop, asked.by_load)));
            }
            if timed_out {
                // Not when the thread finished this moment and has nothing left to catch up on.
                state.late = !state.is_idle();
                break;
            }
        }
        if asked.by_load {
            state.owed_to_load = true;
        } else {
            state.owed = true;
        }
        self.missed.set(true);
        None
    }
}

impl Drop for Scripts {
    fn drop(&mut self) {
        // The thread is not waited for: it may be at a function for seconds yet.
        self.shared.lock().closed = true;
        self.shared.moved.notify_all();
    }
}

/// What an unanswered question is answered with. Nobody is shown it: what asked is discarded.
const UNANSWERED: &str = "its JavaScript has not answered yet";

impl ModuleReader for Scripts {
    fn read_module(&self, config_path: &str) -> Result<ModuleManifest, String> {
        match self.ask(Ask::Manifest(config_path.to_owned())) {
            Some(Said::Manifest(read)) => read,
            _ => Err(UNANSWERED.to_owned()),
        }
    }
}

struct Functions {
    scripts: Rc<Scripts>,
    session: u64,
}

impl Functions {
    /// `None` once the modules these came from have moved.
    fn state(&self) -> Option<MutexGuard<'_, State>> {
        let state = self.scripts.shared.lock();
        (state.session == self.session).then_some(state)
    }

    /// The answer there is, or why there will be none.
    fn known(&self, about: &About, input: &FunctionInput<'_>) -> Option<Answered> {
        let by_load = self.scripts.loading.get();
        let mut state = self.state()?;
        if let Some(stop) = state.refusal(about, input.text, by_load) {
            return Some(self.scripts.refuse(stop, by_load));
        }
        let syntax = input.syntax.is_some();
        let said = state.answered(about, by_load, |one| {
            *one.text == *input.text && *one.facts == *input.facts && one.syntax == syntax
        });
        match said {
            Some(Said::Call(answered)) => Some(answered),
            _ => None,
        }
    }
}

impl CampaignFunctions for Functions {
    fn holds(&self, name: &str) -> bool {
        self.state().is_some_and(|state| {
            state.loads.iter().any(|(_, said)| match said {
                Said::Functions(Ok(names)) => names.iter().any(|one| one == name),
                Said::Manifest(_) | Said::Functions(_) | Said::Call(_) => false,
            })
        })
    }

    fn call(&self, name: &str, input: &FunctionInput<'_>) -> Option<Answered> {
        let about = (name.to_owned(), input.file.to_owned());
        // Looked up before anything is copied: most of a tree is as it was at the last edit.
        if let Some(answered) = self.known(&about, input) {
            return Some(answered);
        }
        let said = if self.state().is_none() {
            self.scripts.missed.set(true);
            None
        } else {
            self.scripts.ask(Ask::Call {
                about,
                text: input.text.into(),
                facts: Arc::new(input.facts.clone()),
                syntax: input.syntax.is_some(),
            })
        };
        Some(match said {
            Some(Said::Call(answered)) => answered,
            // An answer every term takes, so that the evaluation goes on and asks of the next
            // file too.
            _ => Ok(FunctionAnswer::Verdict(false)),
        })
    }
}

/// The thread's side.
struct Thread<'e> {
    matcher: AstGrepMatcher,
    engine: &'e dyn Fn() -> JsEngine,
    quarantine: &'e Quarantine,
    wake: &'e dyn Fn(),
}

/// The engine of a session.
struct Held {
    session: u64,
    engine: Rc<JsEngine>,
    functions: CampaignFunctionsLive,
    /// What was loaded into it, to load into another.
    loads: Vec<Arc<Ask>>,
    /// It has answered a call.
    used: bool,
}

/// The modules of a session are not what they were: it has no more answers.
struct Over;

impl Thread<'_> {
    fn serve(&self, shared: &Shared) {
        let mut held: Option<Held> = None;
        let mut state = shared.lock();
        loop {
            if state.closed {
                return;
            }
            self.lift(&mut state);
            let has_room = self.quarantine.has_room();
            if has_room && std::mem::take(&mut state.crowded) {
                (self.wake)();
            }
            let session = state.session;
            let is_ready = held
                .as_ref()
                .is_some_and(|one| one.session == session && !one.engine.has_failed());
            // With no engine and no room for one, what is asked stays asked until a thread ends.
            let asked = !state.loading.is_empty() || !state.judging.is_empty();
            if !is_ready && !has_room && asked {
                if !std::mem::replace(&mut state.crowded, true) {
                    (self.wake)();
                    shared.moved.notify_all();
                }
                state = shared.wait_for(state, ENDS).0;
                continue;
            }
            let Some(asked) = state.next() else {
                self.caught_up(&mut state);
                shared.moved.notify_all();
                state = if state.crowded || !state.lifting.is_empty() {
                    shared.wait_for(state, ENDS).0
                } else {
                    shared.wait(state)
                };
                continue;
            };
            state.running = Some((session, asked.clone()));
            drop(state);

            let before = self.quarantine.timeouts();
            let answered = self
                .engine_of(held.take(), session)
                .and_then(|engine| self.answer(engine, &asked));
            let timed_out = self.quarantine.timeouts() != before;
            // A load stands on files that moved while it read them no more than on any others.
            let answered = answered.and_then(|(engine, said)| {
                let is_load = !matches!(*asked.ask, Ask::Call { .. });
                let read = engine.engine.files();
                if is_load && have_moved(&read) {
                    return Err(Over);
                }
                let stops = engine.functions.held();
                Ok((engine, said, read, stops))
            });

            state = shared.lock();
            state.running = None;
            state.held = self.quarantine.held();
            if timed_out && std::mem::take(&mut state.lifting_next) {
                let all = state.held.clone();
                state.lifting.extend(all);
            }
            match answered {
                Ok((engine, said, read, stops)) => {
                    let is_load = !matches!(*asked.ask, Ask::Call { .. });
                    if timed_out && let Said::Call(Err(FunctionFailed(detail))) = &said {
                        let name = asked.ask.about().0;
                        let own = stops.iter().find(|one| one.0 == name);
                        if let Some((_, entry, _)) = own {
                            state.stop(&asked.ask, entry.clone(), detail.clone());
                        }
                    }
                    let is_loaded =
                        matches!(said, Said::Functions(Ok(_))) && state.session == session;
                    if is_loaded || (timed_out && !is_load) {
                        state.stop_only(stops);
                    }
                    if state.session == session {
                        state.read = read;
                        if is_load || !timed_out {
                            state.keep(&asked, said);
                        }
                    }
                    held = Some(engine);
                }
                Err(Over) => {
                    if state.session == session {
                        state.over = true;
                        state.owed_to_load = false;
                        state.owed = false;
                        (self.wake)();
                    }
                }
            }
            self.caught_up(&mut state);
            shared.moved.notify_all();
        }
    }

    /// Lets go of each module that is to be, and whose thread has ended.
    fn lift(&self, state: &mut State) {
        let ended: Vec<String> = state
            .lifting
            .iter()
            .filter(|one| self.quarantine.lift(one))
            .cloned()
            .collect();
        state.held = self.quarantine.held();
        let held = &state.held;
        state.lifting.retain(|one| held.contains(one));
        if !ended.is_empty() {
            state.stopped.retain(|_, one| !ended.contains(&one.entry));
            state.lifted = true;
            (self.wake)();
        }
    }

    /// Tells whoever went on without an answer, once there is none left to wait for.
    fn caught_up(&self, state: &mut State) {
        if state.loading.is_empty() && std::mem::take(&mut state.owed_to_load) {
            (self.wake)();
        }
        if state.is_idle() {
            state.late = false;
            // A save while all that ran was healthy has nothing to let go.
            state.lifting_next = false;
            if std::mem::take(&mut state.owed) {
                (self.wake)();
            }
        }
    }

    fn fresh(&self, session: u64) -> Held {
        let engine = Rc::new((self.engine)());
        Held {
            session,
            functions: CampaignFunctionsLive::new(Rc::clone(&engine)),
            engine,
            loads: Vec::new(),
            used: false,
        }
    }

    /// An engine that runs, with what the session's last one had loaded.
    fn engine_of(&self, held: Option<Held>, session: u64) -> Result<Held, Over> {
        match held.filter(|one| one.session == session) {
            Some(held) if held.engine.has_failed() => self.renewed(&held),
            Some(held) => Ok(held),
            None => Ok(self.fresh(session)),
        }
    }

    /// Another engine with the same modules, unless they are the same no more.
    fn renewed(&self, held: &Held) -> Result<Held, Over> {
        let mut again = self.fresh(held.session);
        for load in &held.loads {
            match self.put(&again, load, true) {
                Said::Manifest(Ok(_)) | Said::Functions(Ok(_)) => {
                    again.loads.push(Arc::clone(load));
                }
                Said::Manifest(_) | Said::Functions(_) | Said::Call(_) => return Err(Over),
            }
        }
        let before: HashMap<String, Option<Stamp>> = held.engine.files().into_iter().collect();
        let files = again.engine.files();
        let is_same = files
            .iter()
            .all(|(file, stamp)| before.get(file).is_none_or(|one| one == stamp));
        if is_same { Ok(again) } else { Err(Over) }
    }

    fn answer(&self, mut held: Held, asked: &Asked) -> Result<(Held, Said), Over> {
        let before = self.quarantine.timeouts();
        let said = self.put(&held, &asked.ask, asked.by_load);
        let Said::Call(answered) = &said else {
            if matches!(said, Said::Manifest(Ok(_)) | Said::Functions(Ok(_))) {
                held.loads.push(Arc::clone(&asked.ask));
            }
            return Ok((held, said));
        };
        if answered.is_ok() {
            held.used = true;
            return Ok((held, said));
        }
        // `check` imports the modules for each run, and this engine answers for as long as they
        // stand: what they kept since may be why, so another is asked before it is believed.
        let timed_out = self.quarantine.timeouts() != before;
        if timed_out || !held.used || !self.quarantine.has_room() {
            return Ok((held, said));
        }
        let mut again = self.renewed(&held)?;
        let said = self.put(&again, &asked.ask, asked.by_load);
        again.used = matches!(said, Said::Call(Ok(_)));
        Ok((again, said))
    }

    fn put(&self, held: &Held, ask: &Ask, by_load: bool) -> Said {
        match ask {
            Ask::Manifest(config_path) => Said::Manifest(held.engine.read_module(config_path)),
            Ask::Functions {
                config_path,
                files,
                named,
            } => Said::Functions(
                held.functions
                    .load_named(config_path, files, named.iter().map(String::as_str))
                    .map(|()| held.functions.names()),
            ),
            Ask::Call {
                about: (function, file),
                text,
                facts,
                syntax,
            } => {
                let tree = syntax.then(|| self.matcher.parse(file, text)).flatten();
                let input = FunctionInput {
                    file,
                    text,
                    facts,
                    syntax: tree.as_deref(),
                };
                let answered = if by_load {
                    held.functions.probe(function, &input)
                } else {
                    held.functions.call(function, &input)
                };
                Said::Call(
                    answered.unwrap_or_else(|| {
                        Err(FunctionFailed(format!("{function} is not loaded")))
                    }),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::rc::Rc;
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, LazyLock};
    use std::time::{Duration, Instant};

    use goodbones_campaigns::ports::{FunctionAnswer, FunctionInput};
    use goodbones_core::kernel::facts::SourceFacts;
    use goodbones_core::kernel::value::{Object, Value};
    use goodbones_js::JsOptions;
    use goodbones_js::bounds::Bounds;

    use super::{PATIENCE, Scripts};
    use crate::scripts_tests::Gate;

    const CONFIG: &str = "architecture.yaml";

    fn scripts(root: &Path, module: &str) -> (Rc<Scripts>, Receiver<()>) {
        printing(root, module, &Gate::shut(), PATIENCE)
    }

    /// A module that prints comes to `gate`, by which all of them are timed.
    fn printing(
        root: &Path,
        module: &str,
        gate: &Arc<Gate>,
        patience: Duration,
    ) -> (Rc<Scripts>, Receiver<()>) {
        std::fs::write(root.join("m.mjs"), module).unwrap();
        std::fs::write(root.join(CONFIG), "").unwrap();
        let (wake, woken) = channel();
        let bounds = Bounds {
            call_timeout: Duration::from_millis(300),
            abandon_grace: Duration::from_millis(100),
            ..Bounds::default()
        };
        let root = root.to_string_lossy().into_owned();
        let gate = Arc::clone(gate);
        let made = Scripts::new(
            move || {
                let mut options = JsOptions::live(&root, None);
                options.bounds = bounds;
                options.console = Arc::clone(&gate) as _;
                options.stopwatch = Arc::clone(&gate) as _;
                options
            },
            move || {
                let _ = wake.send(());
            },
            patience,
        );
        (Rc::new(made.unwrap()), woken)
    }

    /// Loads `./m.mjs#f`, waiting for as long as it takes.
    fn loaded(scripts: &Scripts, root: &Path, woken: &Receiver<()>) -> Result<(), String> {
        let mut term = Object::default();
        term.insert("fn".to_owned(), Value::String("./m.mjs#f".to_owned()));
        let config = root.join(CONFIG).to_string_lossy().into_owned();
        loop {
            let heard = scripts.hearing_load(|| {
                scripts.load(
                    &config,
                    std::slice::from_ref(&config),
                    &Value::Object(term.clone()),
                )
            });
            if !heard.waits {
                return heard.made.map_err(|error| error.to_string());
            }
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
    }

    fn asked(text: &str) -> FunctionInput<'_> {
        static FACTS: LazyLock<SourceFacts> = LazyLock::new(SourceFacts::default);
        FunctionInput {
            file: "src/a.ts",
            text,
            facts: &FACTS,
            syntax: None,
        }
    }

    /// What the function answers; `None` when it has not yet.
    fn called(scripts: &Rc<Scripts>, text: &str) -> Option<Result<FunctionAnswer, String>> {
        let functions = scripts.functions();
        let heard = scripts.hearing(|| functions.call("./m.mjs#f", &asked(text)).unwrap());
        (!heard.waits).then(|| heard.made.map_err(|error| error.0))
    }

    const NUMBERS: &str = "export const f = ({ text }) => { if (text === \"spin\") console.log(1); return text.length; };";

    #[test]
    fn nobody_waits_again_while_one_answer_is_late() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::shut();
        let patience = Duration::from_secs(1);
        let (scripts, woken) = printing(&root, NUMBERS, &gate, patience);
        loaded(&scripts, &root, &woken).unwrap();
        scripts.patient();
        assert_eq!(called(&scripts, "spin"), None);
        let start = Instant::now();
        for text in 0..40 {
            scripts.patient();
            scripts.evaluating();
            assert_eq!(called(&scripts, &format!("text {text}")), None);
        }
        assert!(start.elapsed() < patience * 20, "{:?}", start.elapsed());
        gate.time_passes();
        // Only what was asked last is still wanted, and the one waiting for it is woken.
        woken.recv_timeout(Duration::from_secs(60)).unwrap();
        let late = called(&scripts, "text 39").unwrap().unwrap_err();
        assert!(late.contains("ran past the 0.3 s"), "{late}");
    }

    #[test]
    fn a_module_out_of_time_is_quarantined_until_it_changes_however_often_it_is_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let spins = "console.log(1);\nfor (;;) {}\nexport const f = () => 1;\n";
        let gate = Gate::late();
        let (scripts, woken) = printing(&root, spins, &gate, PATIENCE);
        let first = loaded(&scripts, &root, &woken).unwrap_err();
        assert!(first.contains("ran past the 0.3 s"), "{first}");
        for _ in 0..10 {
            scripts.begin(true, false);
            assert_eq!(loaded(&scripts, &root, &woken), Err(first.clone()));
        }
        assert_eq!(gate.come(), 1);
        std::fs::write(root.join("m.mjs"), NUMBERS).unwrap();
        scripts.begin(true, false);
        assert_eq!(loaded(&scripts, &root, &woken), Ok(()));
    }

    #[test]
    fn saving_again_and_again_starts_no_second_thread_while_one_is_stuck() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let sticks =
            "export const f = ({ text }) => { if (text === \"stick\") console.log(1); return 1; };";
        let gate = Gate::stuck();
        let (scripts, woken) = printing(&root, sticks, &gate, PATIENCE);
        loaded(&scripts, &root, &woken).unwrap();
        let finished = || loop {
            if let Some(answered) = called(&scripts, "stick") {
                return answered;
            }
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        };
        assert!(finished().unwrap_err().contains("ran past"));
        for _ in 0..20 {
            scripts.saved();
            scripts.changed("src/a.ts", || None);
            std::thread::sleep(Duration::from_millis(20));
            assert!(!scripts.lifted());
            assert!(finished().is_err());
        }
        assert_eq!(gate.come(), 1);

        // It ends: the save that waited for that is heard, and once for all of them.
        gate.open();
        while !scripts.lifted() {
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        assert_eq!(finished(), Ok(FunctionAnswer::Number(1.0)));
        assert_eq!(gate.come(), 2);
    }

    #[test]
    fn a_load_that_waits_loses_no_answer_however_many_it_asks_of_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let counts = "let n = 0;\nexport const f = () => ++n;\n";
        let (scripts, woken) = scripts(&root, counts);
        loaded(&scripts, &root, &woken).unwrap();
        let probes: Vec<String> = (0..12).map(|one| format!("probe {one}")).collect();
        let functions = scripts.functions();
        // All of them, as one load asks, and then again as it is woken.
        let round = || {
            scripts.hearing_load(|| {
                for text in &probes {
                    functions.call("./m.mjs#f", &asked(text)).unwrap().unwrap();
                }
            })
        };
        while round().waits {
            // Nothing typed meanwhile takes one of its answers.
            scripts.evaluating();
            called(&scripts, "typed");
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        // Once it stands, what edits ask does not either, and is itself let go of.
        for text in 0..20 {
            while called(&scripts, &format!("typed {text}")).is_none() {}
            scripts.evaluating();
        }
        assert!(!round().waits);
        let state = scripts.shared.lock();
        let kept: usize = state.calls.values().map(Vec::len).sum();
        assert!(kept <= probes.len() + super::VERSIONS, "{kept}");
    }

    #[test]
    fn a_manifest_that_moves_nothing_the_modules_read_is_the_same_question() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (scripts, woken) = scripts(&root, NUMBERS);
        let config = root.join(CONFIG).to_string_lossy().into_owned();
        let mut term = Object::default();
        term.insert("fn".to_owned(), Value::String("./m.mjs#f".to_owned()));
        // Not equal to itself.
        let manifest = Value::Array(vec![Value::Number(f64::NAN), Value::Object(term)]);
        for _ in 0..5 {
            let heard = scripts
                .hearing_load(|| scripts.load(&config, std::slice::from_ref(&config), &manifest));
            if !heard.waits {
                return heard.made.unwrap();
            }
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        panic!("its answer is never found");
    }

    #[test]
    fn a_module_written_under_an_engine_that_is_replaced_ends_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let throws = |answer: usize| {
            format!(
                "export const f = ({{ text }}) => {{ if (text === \"throw\") throw new Error(\"no\"); return {answer}; }};\n"
            )
        };
        let (scripts, woken) = scripts(&root, &throws(1));
        loaded(&scripts, &root, &woken).unwrap();
        let answer = |text: &str| {
            loop {
                if scripts.moved() {
                    scripts.begin(false, false);
                    loaded(&scripts, &root, &woken).unwrap();
                }
                if let Some(answered) = called(&scripts, text) {
                    return answered;
                }
            }
        };
        assert_eq!(answer("a"), Ok(FunctionAnswer::Number(1.0)));
        // On the disk, with nothing heard of it yet, as the old engine throws.
        std::fs::write(root.join("m.mjs"), throws(22)).unwrap();
        assert!(called(&scripts, "throw").is_none());
        assert!(scripts.moved());
        assert_eq!(answer("a"), Ok(FunctionAnswer::Number(22.0)));
        assert!(answer("throw").is_err());
    }

    #[test]
    fn a_module_still_being_imported_is_not_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::shut();
        let (scripts, woken) = printing(
            &root,
            "console.log(1);\nexport const f = () => 1;\n",
            &gate,
            PATIENCE,
        );
        let config = root.join(CONFIG).to_string_lossy().into_owned();
        let mut term = Object::default();
        term.insert("fn".to_owned(), Value::String("./m.mjs#f".to_owned()));
        let manifest = Value::Object(term);
        let load = || {
            scripts.hearing_load(|| scripts.load(&config, std::slice::from_ref(&config), &manifest))
        };
        assert!(load().waits);
        for _ in 0..10 {
            scripts.begin(false, true);
            assert!(load().waits);
        }
        gate.open();
        woken.recv_timeout(Duration::from_secs(60)).unwrap();
        let heard = load();
        assert!(!heard.waits);
        heard.made.unwrap();
        assert_eq!(gate.come(), 1);
    }

    #[test]
    fn what_is_asked_of_a_large_tree_is_queued_in_one_pass() {
        let mut queue = super::Queue::default();
        let ask = |file: usize, text: &str| {
            Arc::new(super::Ask::Call {
                about: ("f".to_owned(), format!("src/{file}.ts")),
                text: text.into(),
                facts: Arc::default(),
                syntax: false,
            })
        };
        // Each compared with every other would be some five billion comparisons.
        for file in (0..100_000).chain(0..100_000) {
            queue.push(ask(file, "a"));
        }
        queue.push(ask(0, "b"));
        let asked = std::iter::from_fn(|| queue.pop()).count();
        assert_eq!(asked, 100_001);
        assert!(queue.about.is_empty());
    }

    #[test]
    fn a_load_over_the_same_modules_keeps_their_answers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let counts = "let n = 0;\nexport const f = () => ++n;\n";
        let (scripts, woken) = scripts(&root, counts);
        let ask = |text: &str| loop {
            scripts.patient();
            if let Some(Ok(FunctionAnswer::Number(number))) = called(&scripts, text) {
                return number.to_string();
            }
        };
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!((ask("a"), ask("b")), ("1".to_owned(), "2".to_owned()));
        scripts.begin(false, false);
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!((ask("b"), ask("a")), ("2".to_owned(), "1".to_owned()));
        assert_eq!(scripts.modules().len(), 2);

        std::fs::write(root.join("m.mjs"), format!("{counts}// edited\n")).unwrap();
        let old = scripts.functions();
        scripts.begin(false, false);
        assert!(!old.holds("./m.mjs#f"));
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!(ask("b"), "1");
    }
}
