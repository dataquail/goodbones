//! The JavaScript a policy names: a module manifest, and the functions of its campaigns' `fn`
//! terms. One import or call may take as long as `goodbones_js::bounds::CALL_TIMEOUT` lets it, so
//! none is made on the server's thread: one thread of this server's life makes them in turn, and
//! holds the one quarantine that a module which ran out of time is kept in.
//!
//! Whoever asks waits a moment for the answer, which is all a healthy function needs. Past
//! [`PATIENCE`], spent once for a whole load or evaluation, it goes on without: what it makes is
//! discarded ([`Scripts::hearing`] says so), what stood before stands, and the server is woken
//! when everything asked has been answered.
//!
//! An answer is kept by the text and the facts it was given, so that an edit asks about the one
//! file it moved. A module may hold nothing but itself and its relative siblings, so those are all
//! an answer can depend on: they make a session, and a session ends when one of them moves.
//!
//! A module that ran out of time is in quarantine until it moves, or until the user shows they are
//! done with an edit: a save, or a change on the disk to the file it timed out on. Then, once its
//! thread has ended, the quarantine is lifted and a new session begins.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use goodbones_campaigns::infrastructure::campaign_functions_live::{
    CampaignFunctionsLive, functions_named_in,
};
use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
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
pub const PATIENCE: Duration = Duration::from_millis(100);

/// How many texts of a file a function's answers are kept for: as typed and as saved, the two one
/// evaluation may ask of, and as many before them.
const VERSIONS: usize = 4;

/// How often a thread left behind is looked at, while a save waits for it to end.
const ENDS: Duration = Duration::from_millis(100);

type Answered = Result<FunctionAnswer, FunctionFailed>;

/// One question for the thread.
#[derive(Clone, PartialEq)]
enum Ask {
    Manifest(String),
    Functions {
        config_path: String,
        files: Vec<String>,
        manifest: Value,
    },
    Call {
        function: String,
        file: String,
        text: Arc<str>,
        facts: Arc<SourceFacts>,
        /// The file's language has a matcher, which parses it on the thread.
        syntax: bool,
    },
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
}

#[derive(Default)]
struct State {
    /// Which set of modules the questions are about.
    session: u64,
    queue: VecDeque<Ask>,
    /// What the thread is at, and the session it was asked in.
    running: Option<(u64, Ask)>,
    /// What the manifest and the modules answered, the last of each kind.
    loads: Vec<(Ask, Said)>,
    /// By function and file, the last used first.
    calls: HashMap<(String, String), VecDeque<Version>>,
    /// Every file this session's modules were loaded from, and what it was then.
    read: Vec<(String, Option<Stamp>)>,
    /// Somebody gave up waiting, and nothing has caught up since: nobody waits meanwhile.
    late: bool,
    /// Somebody went on without an answer, and is to be told when there is one.
    owed: bool,
    /// The quarantine keeps a module from running.
    held: bool,
    /// The files whose calls ran out of time since it last kept none.
    timed_out_on: HashSet<String>,
    /// The quarantine is to be lifted as soon as it may be.
    lifting: bool,
    /// It was lifted: the modules are to be loaded again.
    lifted: bool,
    closed: bool,
}

impl State {
    fn is_idle(&self) -> bool {
        self.queue.is_empty() && self.running.is_none()
    }

    fn known(&mut self, ask: &Ask) -> Option<Said> {
        match ask {
            Ask::Call {
                function,
                file,
                text,
                facts,
                syntax,
            } => self.answered(function, file, |one| {
                *one.text == **text && one.facts == *facts && one.syntax == *syntax
            }),
            _ => {
                let found = self.loads.iter().find(|(one, _)| one == ask);
                found.map(|(_, said)| said.clone())
            }
        }
    }

    fn answered(
        &mut self,
        function: &str,
        file: &str,
        is_asked: impl Fn(&Version) -> bool,
    ) -> Option<Said> {
        let versions = self
            .calls
            .get_mut(&(function.to_owned(), file.to_owned()))?;
        let found = versions.remove(versions.iter().position(is_asked)?)?;
        let said = found.said.clone();
        versions.push_front(found);
        Some(Said::Call(said))
    }

    fn keep(&mut self, ask: Ask, said: Said) {
        match (ask, said) {
            (
                Ask::Call {
                    function,
                    file,
                    text,
                    facts,
                    syntax,
                },
                Said::Call(said),
            ) => {
                let versions = self.calls.entry((function, file)).or_default();
                versions.push_front(Version {
                    text,
                    facts,
                    syntax,
                    said,
                });
                versions.truncate(VERSIONS);
            }
            (ask, said) => {
                let kind = std::mem::discriminant(&ask);
                self.loads
                    .retain(|(one, _)| std::mem::discriminant(one) != kind);
                self.loads.push((ask, said));
            }
        }
    }

    fn want(&mut self, ask: Ask) {
        let is_running = self
            .running
            .as_ref()
            .is_some_and(|(session, one)| *session == self.session && *one == ask);
        if !is_running && !self.queue.contains(&ask) {
            self.queue.push_back(ask);
        }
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
}

pub struct Scripts {
    shared: Arc<Shared>,
    /// What is left of the moment this load or evaluation may wait.
    patience: Cell<Duration>,
    /// A question went unanswered since it was last looked at.
    missed: Cell<bool>,
}

impl Scripts {
    /// Starts the thread. `wake` is called on it once everything asked has been answered, when
    /// somebody went on without.
    pub fn new(
        options: impl Fn() -> JsOptions + Send + 'static,
        wake: impl Fn() + Send + 'static,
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
                };
                thread.serve(&theirs, &wake);
            })?;
        Ok(Self {
            shared,
            patience: Cell::new(PATIENCE),
            missed: Cell::new(false),
        })
    }

    /// The policy is to be loaded again. The modules are imported again when a file they were
    /// loaded from has moved, or when `afresh`: the last load did not stand, so what it lacked is
    /// not known.
    pub fn begin(&self, afresh: bool) {
        self.patient();
        let mut state = self.shared.lock();
        let moved = state
            .read
            .iter()
            .any(|(file, stamp)| ModuleFilesLive.stamp(file) != *stamp);
        if afresh || moved {
            *state = State {
                session: state.session + 1,
                running: state.running.take(),
                late: state.late,
                held: state.held,
                timed_out_on: std::mem::take(&mut state.timed_out_on),
                lifting: state.lifting,
                closed: state.closed,
                ..State::default()
            };
        }
    }

    /// A document was saved: a module that ran out of time, or that is about to, may run again.
    pub fn saved(&self) {
        let mut state = self.shared.lock();
        if state.held || !state.is_idle() {
            state.lifting = true;
            self.shared.moved.notify_all();
        }
    }

    /// A file may have changed on the disk: the same, for a function that ran out of time on it.
    pub fn changed(&self, file: &str, read: impl FnOnce() -> Option<String>) {
        let mut state = self.shared.lock();
        let is_running = match &state.running {
            // The change a save made is heard after the save, when what the save let run may
            // already be reading it.
            Some((_, Ask::Call { file: at, text, .. })) if at == file => {
                read().is_none_or(|now| **text != *now)
            }
            _ => false,
        };
        if is_running || state.timed_out_on.contains(file) {
            state.lifting = true;
            self.shared.moved.notify_all();
        }
    }

    /// Whether the quarantine was lifted since this was last asked.
    pub fn lifted(&self) -> bool {
        std::mem::take(&mut self.shared.lock().lifted)
    }

    /// What follows may wait a moment again.
    pub fn patient(&self) {
        self.patience.set(PATIENCE);
    }

    /// The campaigns are to be evaluated: what the last time still wanted is dropped, as all that
    /// is needed is asked again, of the files as they are now.
    pub fn evaluating(&self) {
        let mut state = self.shared.lock();
        state.queue.clear();
        state.owed = false;
    }

    pub fn is_idle(&self) -> bool {
        self.shared.lock().is_idle()
    }

    /// Runs something that may ask; `true` when a question went unanswered, so that what it made
    /// means nothing yet.
    pub fn hearing<T>(&self, act: impl FnOnce() -> T) -> (T, bool) {
        self.missed.set(false);
        let made = act();
        (made, self.missed.get())
    }

    /// The files the modules were loaded from, absolute.
    pub fn modules(&self) -> Vec<String> {
        let state = self.shared.lock();
        state.read.iter().map(|(file, _)| file.clone()).collect()
    }

    /// The functions of the policy loaded now. Once its modules have moved they answer nothing.
    pub fn functions(self: &Rc<Self>) -> Rc<dyn CampaignFunctions> {
        Rc::new(Functions {
            session: self.shared.lock().session,
            scripts: Rc::clone(self),
        })
    }

    /// Imports the modules the manifest's `fn` terms name.
    pub fn load(
        &self,
        config_path: &str,
        files: &[String],
        manifest: &Value,
    ) -> Result<(), LoadError> {
        // Nothing to run is nothing to wait for.
        if functions_named_in(manifest).is_empty() {
            return Ok(());
        }
        let ask = Ask::Functions {
            config_path: config_path.to_owned(),
            files: files.to_vec(),
            manifest: manifest.clone(),
        };
        match self.ask(ask) {
            Some(Said::Functions(loaded)) => loaded.map(|_| ()),
            _ => Err(LoadError::Thrown(UNANSWERED.to_owned())),
        }
    }

    fn ask(&self, ask: Ask) -> Option<Said> {
        let mut state = self.shared.lock();
        if let Some(said) = state.known(&ask) {
            return Some(said);
        }
        state.want(ask.clone());
        self.shared.moved.notify_all();
        while !state.late {
            let started = Instant::now();
            let patience = self.patience.get();
            let (next, waited) = self
                .shared
                .moved
                .wait_timeout(state, patience)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
            self.patience
                .set(patience.saturating_sub(started.elapsed()));
            if let Some(said) = state.known(&ask) {
                return Some(said);
            }
            if waited.timed_out() {
                // Not when the thread finished this moment and has nothing left to catch up on.
                state.late = !state.is_idle();
                break;
            }
        }
        state.owed = true;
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
}

impl CampaignFunctions for Functions {
    fn holds(&self, name: &str) -> bool {
        self.state().is_some_and(|state| {
            state.loads.iter().any(|(_, said)| match said {
                Said::Functions(Ok(names)) => names.iter().any(|one| one == name),
                _ => false,
            })
        })
    }

    fn call(&self, name: &str, input: &FunctionInput<'_>) -> Option<Answered> {
        let syntax = input.syntax.is_some();
        // Looked up before anything is copied: most of a tree is as it was at the last edit.
        let known = self.state().and_then(|mut state| {
            state.answered(name, input.file, |one| {
                *one.text == *input.text && *one.facts == *input.facts && one.syntax == syntax
            })
        });
        let said = known.or_else(|| {
            if self.state().is_none() {
                self.scripts.missed.set(true);
                return None;
            }
            self.scripts.ask(Ask::Call {
                function: name.to_owned(),
                file: input.file.to_owned(),
                text: input.text.into(),
                facts: Arc::new(input.facts.clone()),
                syntax,
            })
        });
        Some(match said {
            Some(Said::Call(answered)) => answered,
            // An answer every term takes, so that the evaluation goes on and asks of the next
            // file too.
            _ => Ok(FunctionAnswer::Verdict(false)),
        })
    }
}

/// The thread's side: the engine of the session it is in.
struct Thread<'e> {
    matcher: AstGrepMatcher,
    engine: &'e dyn Fn() -> JsEngine,
    quarantine: &'e Quarantine,
}

struct Held {
    session: u64,
    engine: Rc<JsEngine>,
    functions: CampaignFunctionsLive,
    /// What was loaded into the engine, to load into another.
    loads: Vec<Ask>,
    /// It has answered a call.
    used: bool,
    /// Another engine would do no better.
    spent: bool,
}

impl Thread<'_> {
    fn serve(&self, shared: &Shared, wake: &dyn Fn()) {
        let mut held: Option<Held> = None;
        let mut state = shared.lock();
        loop {
            if state.closed {
                return;
            }
            if state.lifting && state.held {
                if self.quarantine.lift() {
                    (state.held, state.lifting, state.lifted) = (false, false, true);
                    state.timed_out_on.clear();
                    wake();
                } else if state.queue.is_empty() {
                    state = shared
                        .moved
                        .wait_timeout(state, ENDS)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                    continue;
                }
            }
            let Some(ask) = state.queue.pop_front() else {
                state = shared
                    .moved
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let session = state.session;
            state.running = Some((session, ask.clone()));
            drop(state);

            let mut engine = held
                .take()
                .filter(|one| one.session == session)
                .unwrap_or_else(|| self.fresh(session));
            let before = self.quarantine.timeouts();
            let said = self.answer(&mut engine, &ask);
            let timed_out = self.quarantine.timeouts() != before;
            let read = engine.engine.files();
            held = Some(engine);

            state = shared.lock();
            state.running = None;
            state.held = self.quarantine.is_holding();
            if timed_out && let Ask::Call { file, .. } = &ask {
                state.timed_out_on.insert(file.clone());
            }
            if !state.held {
                state.timed_out_on.clear();
                // A save while all that ran was healthy has nothing to lift.
                state.lifting &= !state.queue.is_empty();
            }
            if state.session == session {
                state.read = read;
                state.keep(ask, said);
            }
            if state.queue.is_empty() {
                state.late = false;
                if std::mem::take(&mut state.owed) {
                    wake();
                }
            }
            shared.moved.notify_all();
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
            spent: false,
        }
    }

    fn answer(&self, held: &mut Held, ask: &Ask) -> Said {
        let said = self.put(held, ask);
        let Said::Call(answered) = &said else {
            held.loads.push(ask.clone());
            return said;
        };
        if answered.is_ok() {
            held.used = true;
            return said;
        }
        // `check` imports the modules for each run, and this engine answers for as long as they
        // stand: what they kept since may be why, so another is asked before it is believed.
        if !held.used || held.spent {
            return said;
        }
        let mut again = self.fresh(held.session);
        for load in &held.loads {
            match self.put(&again, load) {
                Said::Manifest(Err(_)) | Said::Functions(Err(_)) => {
                    held.spent = true;
                    return said;
                }
                _ => again.loads.push(load.clone()),
            }
        }
        let said = self.put(&again, ask);
        again.used = matches!(said, Said::Call(Ok(_)));
        *held = again;
        said
    }

    fn put(&self, held: &Held, ask: &Ask) -> Said {
        match ask {
            Ask::Manifest(config_path) => Said::Manifest(held.engine.read_module(config_path)),
            Ask::Functions {
                config_path,
                files,
                manifest,
            } => Said::Functions(
                held.functions
                    .load(config_path, files, manifest)
                    .map(|()| held.functions.names()),
            ),
            Ask::Call {
                function,
                file,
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
                let answered = held.functions.call(function, &input);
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
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use goodbones_campaigns::ports::{FunctionAnswer, FunctionInput};
    use goodbones_core::kernel::facts::SourceFacts;
    use goodbones_core::kernel::value::{Object, Value};
    use goodbones_js::JsOptions;
    use goodbones_js::bounds::Bounds;
    use goodbones_js::ports::Console;
    use goodbones_js::testing::ConsoleFake;

    use super::{PATIENCE, Scripts};

    const CONFIG: &str = "architecture.yaml";

    fn scripts(root: &Path, module: &str, limit: Duration) -> (Rc<Scripts>, Receiver<()>) {
        printing(root, module, limit, Arc::new(ConsoleFake::default()))
    }

    /// A module is stopped at the first `console.log` for as long as `console` does not return.
    fn printing(
        root: &Path,
        module: &str,
        limit: Duration,
        console: Arc<dyn Console>,
    ) -> (Rc<Scripts>, Receiver<()>) {
        std::fs::write(root.join("m.mjs"), module).unwrap();
        std::fs::write(root.join(CONFIG), "").unwrap();
        let (wake, woken) = channel();
        let bounds = Bounds {
            call_timeout: limit,
            abandon_grace: Duration::from_millis(100),
            ..Bounds::default()
        };
        let root = root.to_string_lossy().into_owned();
        let made = Scripts::new(
            move || {
                let mut options = JsOptions::live(&root, None);
                options.bounds = bounds;
                options.console = Arc::clone(&console);
                options
            },
            move || {
                let _ = wake.send(());
            },
        );
        (Rc::new(made.unwrap()), woken)
    }

    /// Loads `./m.mjs#f`, waiting for as long as it takes.
    fn loaded(scripts: &Scripts, root: &Path, woken: &Receiver<()>) -> Result<(), String> {
        let mut term = Object::default();
        term.insert("fn".to_owned(), Value::String("./m.mjs#f".to_owned()));
        let config = root.join(CONFIG).to_string_lossy().into_owned();
        loop {
            let (loaded, waits) = scripts.hearing(|| {
                scripts.load(
                    &config,
                    std::slice::from_ref(&config),
                    &Value::Object(term.clone()),
                )
            });
            if !waits {
                return loaded.map_err(|error| error.to_string());
            }
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
    }

    /// What the function answers; `None` when it has not yet.
    fn called(scripts: &Rc<Scripts>, text: &str) -> Option<Result<FunctionAnswer, String>> {
        let functions = scripts.functions();
        let input = FunctionInput {
            file: "src/a.ts",
            text,
            facts: &SourceFacts::default(),
            syntax: None,
        };
        let (answered, waits) = scripts.hearing(|| functions.call("./m.mjs#f", &input).unwrap());
        (!waits).then(|| answered.map_err(|error| error.0))
    }

    const NUMBERS: &str = "export const f = ({ text }) => { if (text === \"spin\") for (;;) {} return text.length; };";

    #[test]
    fn nobody_waits_again_while_one_answer_is_late() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (scripts, woken) = scripts(&root, NUMBERS, Duration::from_secs(5));
        loaded(&scripts, &root, &woken).unwrap();
        scripts.patient();
        assert_eq!(called(&scripts, "spin"), None);
        let start = Instant::now();
        for text in 0..40 {
            scripts.patient();
            scripts.evaluating();
            assert_eq!(called(&scripts, &format!("text {text}")), None);
        }
        assert!(start.elapsed() < PATIENCE * 20, "{:?}", start.elapsed());
        // Only what was asked last is still wanted, and the one waiting for it is woken.
        woken.recv_timeout(Duration::from_secs(60)).unwrap();
        let late = called(&scripts, "text 39").unwrap().unwrap_err();
        assert!(late.contains("ran past the 5 s"), "{late}");
    }

    #[test]
    fn a_module_out_of_time_is_quarantined_until_it_changes_however_often_it_is_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let spins = "for (;;) {}\nexport const f = () => 1;\n";
        let (scripts, woken) = scripts(&root, spins, Duration::from_secs(1));
        let first = loaded(&scripts, &root, &woken).unwrap_err();
        assert!(first.contains("ran past the 1 s"), "{first}");
        let start = Instant::now();
        for _ in 0..10 {
            scripts.begin(true);
            assert_eq!(loaded(&scripts, &root, &woken), Err(first.clone()));
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::fs::write(root.join("m.mjs"), NUMBERS).unwrap();
        scripts.begin(true);
        assert_eq!(loaded(&scripts, &root, &woken), Ok(()));
    }

    /// Counts who comes, and holds each until the gate is opened.
    #[derive(Default)]
    struct Gate {
        come: Mutex<usize>,
        shut: Mutex<()>,
    }

    impl Gate {
        fn come(&self) -> usize {
            *self.come.lock().unwrap()
        }
    }

    impl Console for Gate {
        fn print(&self, _: &str) {
            *self.come.lock().unwrap() += 1;
            drop(self.shut.lock().unwrap_or_else(PoisonError::into_inner));
        }
    }

    #[test]
    fn saving_again_and_again_starts_no_second_thread_while_one_is_stuck() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let sticks =
            "export const f = ({ text }) => { if (text === \"stick\") console.log(1); return 1; };";
        let gate = Arc::new(Gate::default());
        let shut = gate.shut.lock().unwrap();
        let (scripts, woken) = printing(
            &root,
            sticks,
            Duration::from_millis(300),
            Arc::clone(&gate) as _,
        );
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
        drop(shut);
        while !scripts.lifted() {
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        scripts.begin(true);
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!(finished(), Ok(FunctionAnswer::Number(1.0)));
        assert_eq!(gate.come(), 2);
    }

    #[test]
    fn a_load_over_the_same_modules_keeps_their_answers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let counts = "let n = 0;\nexport const f = () => ++n;\n";
        let (scripts, woken) = scripts(&root, counts, Duration::from_secs(60));
        let ask = |text: &str| loop {
            scripts.patient();
            if let Some(Ok(FunctionAnswer::Number(number))) = called(&scripts, text) {
                return number.to_string();
            }
        };
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!((ask("a"), ask("b")), ("1".to_owned(), "2".to_owned()));
        scripts.begin(false);
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!((ask("b"), ask("a")), ("2".to_owned(), "1".to_owned()));
        assert_eq!(scripts.modules().len(), 2);

        std::fs::write(root.join("m.mjs"), format!("{counts}// edited\n")).unwrap();
        let old = scripts.functions();
        scripts.begin(false);
        assert!(!old.holds("./m.mjs#f"));
        loaded(&scripts, &root, &woken).unwrap();
        assert_eq!(ask("b"), "1");
    }
}
