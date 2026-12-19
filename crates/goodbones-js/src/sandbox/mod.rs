//! The thread `QuickJS` runs on: the context a module sees, and the jobs the engine sends it.

mod convert;
mod loader;
mod query;

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::ports::syntax_matcher::{Position, Range, SyntaxTree};
use rquickjs::context::intrinsic;
use rquickjs::{
    Array, CatchResultExt as _, CaughtError, Context, Ctx, Exception, Function, Module, Object,
    Persistent, Runtime, Value,
};

use crate::bounds::{Bounds, CONSOLE_BYTES, RULE_BYTES, STACK_BYTES, VALUE_BYTES};
use crate::error::{JsError, printable, quoted};
use crate::ports::{Console, ModuleFiles, Stamp, Stopwatch};
use crate::wire::{Answer, Done, Exported, FunctionId, Job, ModuleId, Subject};
use convert::{Budget, plain_data};
use loader::{ENTRY, SiblingLoader, SiblingResolver, declare};
pub(crate) use loader::{contained, note_names};
use query::Unanswered;

const PRELUDE: &str = include_str!("prelude.js");

/// What both sides look at while a job runs.
pub(crate) struct Shared {
    pub stopwatch: Arc<dyn Stopwatch>,
    /// When the running job is out of time.
    pub deadline: Mutex<Instant>,
    /// Whether the interrupt stopped the running job.
    pub interrupted: AtomicBool,
    /// Every module looked for so far, by its real path and the names it was reached by, and what
    /// its file was as it was read.
    pub loaded: Mutex<Vec<(String, Option<Stamp>)>>,
}

impl Shared {
    pub fn new(stopwatch: Arc<dyn Stopwatch>) -> Self {
        Self {
            deadline: Mutex::new(stopwatch.now()),
            stopwatch,
            interrupted: AtomicBool::new(false),
            loaded: Mutex::new(Vec::new()),
        }
    }

    pub fn now(&self) -> Instant {
        self.stopwatch.now()
    }

    /// Whether the running job is out of time.
    pub fn is_late(&self) -> bool {
        self.now() >= *self.deadline.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_deadline(&self, at: Instant) {
        *self.deadline.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    pub fn note_loaded(&self, real: &str, stamp: Option<Stamp>) {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if !loaded
            .iter()
            .any(|(file, held)| file == real && *held == stamp)
        {
            loaded.push((real.to_owned(), stamp));
        }
    }

    pub fn loaded(&self) -> Vec<(String, Option<Stamp>)> {
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

pub(crate) struct Setup {
    /// The repository's real path: no module outside it is loaded.
    pub root: String,
    pub files: Arc<dyn ModuleFiles>,
    pub console: Arc<dyn Console>,
    pub locale: Option<String>,
    pub bounds: Bounds,
    pub shared: Arc<Shared>,
}

/// The tree of the file being asked about. One asked for after its call returned is gone: a module
/// that kept every input would otherwise hold every file's tree, outside its memory bound.
#[derive(Default)]
struct Current {
    call: Cell<u32>,
    file: RefCell<String>,
    syntax: RefCell<Option<Arc<dyn SyntaxTree + Send + Sync>>>,
    /// The bound a query passed. The module is stopped by the interrupt, which it cannot catch.
    refused: RefCell<Option<String>>,
}

impl Current {
    fn begin(&self, file: &str, syntax: Option<Arc<dyn SyntaxTree + Send + Sync>>) -> u32 {
        file.clone_into(&mut self.file.borrow_mut());
        self.call.set(self.call.get().wrapping_add(1));
        *self.syntax.borrow_mut() = syntax;
        self.call.get()
    }

    fn syntax(&self, call: u32) -> Result<Arc<dyn SyntaxTree + Send + Sync>, String> {
        let held = self.syntax.borrow().clone();
        held.filter(|_| call == self.call.get())
            .ok_or_else(|| "a function's `syntax` answers only until it returns".to_owned())
    }

    fn refuse(&self, ctx: &Ctx<'_>, detail: String) -> rquickjs::Error {
        let error = thrown(ctx, &detail);
        self.refused.borrow_mut().get_or_insert(detail);
        error
    }
}

/// The promises rejected and not handled since, each with its reason.
type Rejected = Rc<Held<(Persistent<Value<'static>>, Persistent<Value<'static>>)>>;

/// The built-ins a module has. No clock, and nothing that watches the collector.
type Intrinsics = (
    intrinsic::Eval,
    intrinsic::RegExpCompiler,
    intrinsic::RegExp,
    intrinsic::Json,
    intrinsic::Proxy,
    intrinsic::MapSet,
    intrinsic::TypedArrays,
    intrinsic::Promise,
);

type Held<T> = RefCell<Vec<T>>;

/// What importing a module gave.
#[derive(Clone)]
struct Loaded {
    value: Persistent<Value<'static>>,
    /// Whether that is its exports: a module that exports a function named `then` is a thenable,
    /// and `import()` gives whatever it resolves with.
    exports: bool,
}

struct Sandbox {
    setup: Setup,
    current: Rc<Current>,
    rejected: Rejected,
    prelude: Persistent<Object<'static>>,
    modules: Held<Loaded>,
    functions: Held<Persistent<Function<'static>>>,
    inline: Cell<usize>,
}

/// Runs jobs until the engine is dropped.
pub(crate) fn run(setup: Setup, jobs: &Receiver<Job>, done: &Sender<Result<Done, JsError>>) {
    let stopped = |detail: String| {
        let _ = jobs.recv();
        let _ = done.send(Err(JsError::Stopped(detail)));
    };
    let (runtime, context) = match Runtime::new()
        .and_then(|runtime| Ok((Context::custom::<Intrinsics>(&runtime)?, runtime)))
    {
        Ok((context, runtime)) => (runtime, context),
        Err(error) => return stopped(error.to_string()),
    };
    runtime.set_max_stack_size(STACK_BYTES);
    runtime.set_memory_limit(setup.bounds.memory_bytes);
    let current: Rc<Current> = Rc::default();
    let shared = Arc::clone(&setup.shared);
    let asking = Rc::clone(&current);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let late = shared.is_late();
        if late {
            shared.interrupted.store(true, Atomic::SeqCst);
        }
        late || asking.refused.borrow().is_some()
    })));
    runtime.set_loader(
        SiblingResolver {
            root: setup.root.clone(),
            files: Arc::clone(&setup.files),
            shared: Arc::clone(&setup.shared),
        },
        SiblingLoader {
            files: Arc::clone(&setup.files),
            shared: Arc::clone(&setup.shared),
        },
    );
    let rejected: Rejected = Rc::default();
    let tracked = Rc::clone(&rejected);
    runtime.set_host_promise_rejection_tracker(Some(Box::new(
        move |ctx, promise, reason, handled| {
            let promise = Persistent::save(&ctx, promise);
            let mut all = tracked.borrow_mut();
            if handled {
                all.retain(|(one, _)| *one != promise);
            } else {
                all.push((promise, Persistent::save(&ctx, reason)));
            }
        },
    )));
    let prepared = context.with(|ctx| {
        prelude_of(&ctx, &current, &setup)
            .map(|one| Persistent::save(&ctx, one))
            .catch(&ctx)
            .map_err(|error| error.to_string())
    });
    let prelude = match prepared {
        Ok(prelude) => prelude,
        Err(detail) => return stopped(detail),
    };
    let sandbox = Sandbox {
        setup,
        current,
        rejected,
        prelude,
        modules: RefCell::default(),
        functions: RefCell::default(),
        inline: Cell::new(0),
    };
    while let Ok(job) = jobs.recv() {
        let answered = context.with(|ctx| sandbox.run_job(&ctx, job));
        if done.send(answered).is_err() {
            break;
        }
    }
}

/// Runs the queued jobs, and those they queue, until none is left or the deadline stops one.
fn drain(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    match ctx.drain_jobs() {
        Ok(()) => Ok(()),
        Err(job) => Err(ctx.throw(job.into_value(ctx)?)),
    }
}

fn thrown(ctx: &Ctx<'_>, detail: &str) -> rquickjs::Error {
    Exception::throw_message(ctx, detail)
}

fn prelude_of<'js>(
    ctx: &Ctx<'js>,
    current: &Rc<Current>,
    setup: &Setup,
) -> rquickjs::Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    let collation = Collation::for_locale(setup.locale.as_deref());
    host.set(
        "localeCompare",
        Function::new(
            ctx.clone(),
            move |left: String, right: String| match collation.compare(&left, &right) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            },
        )?,
    )?;
    let console = Arc::clone(&setup.console);
    let left = Cell::new(Some(CONSOLE_BYTES));
    host.set(
        "print",
        Function::new(ctx.clone(), move |text: String| {
            let Some(room) = left.get() else {
                return;
            };
            let text = printable(&text);
            left.set(room.checked_sub(text.len() + 1));
            if left.get().is_some() {
                console.print(&text);
            } else {
                console.print(&format!(
                    "(a module's console output was cut here, at the {} MiB one load may print)",
                    CONSOLE_BYTES / (1024 * 1024)
                ));
            }
        })?,
    )?;
    host.set("ruleLength", RULE_BYTES)?;
    let asked = Rc::clone(current);
    let shared = Arc::clone(&setup.shared);
    host.set(
        "findAll",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, call: u32, rule: String| {
                let syntax = asked.syntax(call).map_err(|detail| thrown(&ctx, &detail))?;
                let late = || shared.is_late();
                let file = asked.file.borrow().clone();
                query::find_all(syntax.as_ref(), &file, &rule, &late).map_err(|why| match why {
                    Unanswered::Invalid(detail) => thrown(&ctx, &detail),
                    Unanswered::Bound(detail) => asked.refuse(&ctx, detail),
                    Unanswered::Late => {
                        shared.interrupted.store(true, Atomic::SeqCst);
                        thrown(&ctx, "the query ran out of time")
                    }
                })
            },
        )?,
    )?;
    let asked = Rc::clone(current);
    host.set(
        "anchorAt",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, call: u32, line: f64, column: f64| {
                let syntax = asked.syntax(call).map_err(|detail| thrown(&ctx, &detail))?;
                let position = Position {
                    line: whole(line),
                    column: whole(column),
                };
                let anchor = (line.is_finite() && column.is_finite())
                    .then(|| syntax.anchor_at(position))
                    .flatten();
                match anchor {
                    None => Ok(Value::new_null(ctx)),
                    Some(name) => {
                        rquickjs::String::from_str(ctx, &name).map(rquickjs::String::into_value)
                    }
                }
            },
        )?,
    )?;
    let asked = Rc::clone(current);
    host.set(
        "refuseRule",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<()> {
            Err(asked.refuse(&ctx, query::too_long()))
        })?,
    )?;
    let prelude: Function<'js> = ctx.eval(PRELUDE)?;
    prelude.call((host,))
}

/// A position as the matcher's integers: the cast saturates, and the number is finite.
#[allow(clippy::cast_possible_truncation)]
fn whole(value: f64) -> i64 {
    value.floor() as i64
}

impl Sandbox {
    fn run_job(&self, ctx: &Ctx<'_>, job: Job) -> Result<Done, JsError> {
        let what = job.what();
        let done = self.job(ctx, job, &what);
        self.rejected.borrow_mut().clear();
        if let Some(detail) = self.current.refused.take() {
            return Err(JsError::Query { what, detail });
        }
        // Asked last: what a module is given to run while its error is read may run out of time too.
        if self.setup.shared.interrupted.load(Atomic::SeqCst) {
            return Err(JsError::TimedOut {
                what,
                limit: self.setup.bounds.call_timeout,
            });
        }
        done
    }

    fn job(&self, ctx: &Ctx<'_>, job: Job, what: &str) -> Result<Done, JsError> {
        match job {
            Job::Import { real, .. } => self.import(ctx, &real, what).map(Done::Imported),
            Job::Export { module, name } => self
                .export(ctx, module, &name)
                .catch(ctx)
                .map(Done::Exported)
                .map_err(|error| self.failed(what, error)),
            Job::Manifest { module, .. } => self.manifest(ctx, module, what),
            Job::Call {
                function,
                file,
                text,
                facts,
                syntax,
                ..
            } => {
                let called = self
                    .call(ctx, function, &file, &text, facts, syntax)
                    .catch(ctx);
                // A promise it queued may reject yet, which fails a Node run once it is over.
                let called = called.and_then(|answer| drain(ctx).catch(ctx).map(|()| answer));
                self.current.begin("", None);
                match called {
                    Ok(Some(answer)) => self.unhandled(ctx, what).map(|()| Done::Answered(answer)),
                    Ok(None) => Err(JsError::Value {
                        what: what.to_owned(),
                        detail: too_large(),
                    }),
                    Err(error) => Err(self.failed(what, error)),
                }
            }
        }
    }

    /// Fails for a promise rejected and never handled, which ends a Node process.
    fn unhandled(&self, ctx: &Ctx<'_>, what: &str) -> Result<(), JsError> {
        let first = self.rejected.borrow().first().cloned();
        let Some((_, reason)) = first else {
            return Ok(());
        };
        let error = reason
            .restore(ctx)
            .and_then(|reason| Err::<(), _>(ctx.throw(reason)))
            .catch(ctx);
        Err(match error.map_err(|error| self.failed(what, error)) {
            Err(JsError::Threw(detail)) => JsError::Threw(format!(
                "{detail} (a promise it rejected and never handled)"
            )),
            Err(other) => other,
            Ok(()) => JsError::Stopped(what.to_owned()),
        })
    }

    /// Why a job failed, a bound named where one was what stopped it.
    fn failed(&self, what: &str, error: CaughtError<'_>) -> JsError {
        let what = what.to_owned();
        let memory = |what| JsError::Memory {
            what,
            limit: self.setup.bounds.memory_bytes,
        };
        match error {
            CaughtError::Exception(exception) => {
                let message = exception.message().unwrap_or_default();
                let name: String = exception
                    .as_object()
                    .get("name")
                    .unwrap_or_else(|_| "Error".to_owned());
                if message == "out of memory" {
                    return memory(what);
                }
                if message == "Maximum call stack size exceeded" {
                    return JsError::Stack {
                        what,
                        limit: STACK_BYTES,
                    };
                }
                let hint = match message.strip_suffix(" is not defined") {
                    Some("module" | "exports" | "require" | "__dirname" | "__filename") => {
                        ". This engine runs ES modules only, not CommonJS: write it with `export` and `import`"
                    }
                    Some("process" | "Buffer" | "Intl" | "URL" | "setTimeout" | "fetch") => {
                        ". A module sees the language and what it is handed, and nothing of Node"
                    }
                    _ => "",
                };
                JsError::Threw(format!("{name}: {message}{hint}"))
            }
            // With no memory left there is none for the error either, and `null` is thrown in its
            // place: nothing tells it from a module's own.
            CaughtError::Value(value) if value.is_null() => JsError::Threw(format!(
                "null (which is also how a module may end that runs out of the {} MiB of memory it may use)",
                self.setup.bounds.memory_bytes / (1024 * 1024)
            )),
            CaughtError::Value(value) => {
                let text = value
                    .as_string()
                    .and_then(|one| one.to_string_lossy().ok())
                    .unwrap_or_else(|| format!("{:?}", value.type_of()));
                JsError::Threw(text)
            }
            CaughtError::Error(rquickjs::Error::Allocation) => memory(what),
            CaughtError::Error(rquickjs::Error::WouldBlock) => JsError::Refused(
                "it waits at its top level for something that never happens".to_owned(),
            ),
            CaughtError::Error(error) => JsError::Threw(error.to_string()),
        }
    }

    fn import(&self, ctx: &Ctx<'_>, real: &str, what: &str) -> Result<ModuleId, JsError> {
        // Looked at before it is read: a change while it runs is then a change.
        self.setup
            .shared
            .note_loaded(real, self.setup.files.stamp(real));
        let text =
            loader::source_of(self.setup.files.as_ref(), real, None).map_err(JsError::Refused)?;
        let evaluated = || -> rquickjs::Result<Loaded> {
            // Named apart from the same file imported as a sibling, which Node also evaluates
            // apart.
            let module = declare(ctx, &format!("{real}{ENTRY}"), &text)?;
            let (module, settled) = Module::eval(module)?;
            settled.finish::<()>()?;
            let namespace = module.namespace()?.into_value();
            let (promise, resolve, _) = ctx.promise()?;
            resolve.call::<_, ()>((namespace.clone(),))?;
            let value: Value<'_> = promise.finish()?;
            // What the module left queued runs before anything reads its exports.
            drain(ctx)?;
            Ok(Loaded {
                exports: value == namespace,
                value: Persistent::save(ctx, value),
            })
        };
        let loaded = evaluated()
            .catch(ctx)
            .map_err(|error| self.failed(what, error))?;
        self.unhandled(ctx, what)?;
        let mut modules = self.modules.borrow_mut();
        modules.push(loaded);
        Ok(ModuleId(modules.len() - 1))
    }

    /// What a module loaded as, and whether that is its exports.
    fn loaded<'js>(
        &self,
        ctx: &Ctx<'js>,
        module: ModuleId,
    ) -> rquickjs::Result<(Value<'js>, bool)> {
        let held = self.modules.borrow().get(module.0).cloned();
        let held = held.ok_or(rquickjs::Error::Unknown)?;
        Ok((held.value.restore(ctx)?, held.exports))
    }

    fn hold<'js>(&self, ctx: &Ctx<'js>, function: Function<'js>) -> FunctionId {
        let mut functions = self.functions.borrow_mut();
        functions.push(Persistent::save(ctx, function));
        FunctionId(functions.len() - 1)
    }

    fn export<'js>(
        &self,
        ctx: &Ctx<'js>,
        module: ModuleId,
        name: &str,
    ) -> rquickjs::Result<Exported> {
        let (loaded, _) = self.loaded(ctx, module)?;
        let Some(exports) = loaded
            .as_object()
            .filter(|_| !loaded.is_array() && !loaded.is_function())
        else {
            return Ok(Exported::Absent);
        };
        let found: Value<'js> = exports.get(name)?;
        if let Some(function) = found.as_function() {
            return Ok(Exported::Function(self.hold(ctx, function.clone())));
        }
        if found.is_undefined() {
            return Ok(Exported::Absent);
        }
        let type_of = if found.is_bool() {
            "boolean"
        } else if found.is_number() {
            "number"
        } else if found.is_string() {
            "string"
        } else if found.is_symbol() {
            "symbol"
        } else if found.is_big_int() {
            "bigint"
        } else {
            "object"
        };
        Ok(Exported::NotAFunction(type_of.to_owned()))
    }

    fn manifest(&self, ctx: &Ctx<'_>, module: ModuleId, what: &str) -> Result<Done, JsError> {
        let mut found = Vec::new();
        let converted =
            || -> rquickjs::Result<Result<goodbones_core::kernel::value::Value, String>> {
                let prelude = self.prelude.clone().restore(ctx)?;
                let (loaded, exports) = self.loaded(ctx, module)?;
                let object = loaded.as_object().filter(|_| !loaded.is_function());
                let value = match object {
                    Some(object) if object.contains_key("default")? => object.get("default")?,
                    // A namespace is an object of its own kind, read here as a plain one.
                    Some(namespace) if exports => {
                        let plain = Object::new(ctx.clone())?;
                        for key in namespace.keys::<String>() {
                            let key = key?;
                            plain.set(&key, namespace.get::<_, Value<'_>>(&key)?)?;
                        }
                        plain.into_value()
                    }
                    _ => loaded,
                };
                plain_data(&prelude, value, &mut |function| {
                    self.inline.set(self.inline.get() + 1);
                    let name = format!("<manifest>#fn{}", self.inline.get());
                    found.push((name.clone(), self.hold(ctx, function)));
                    name
                })
            }()
            .catch(ctx)
            .map_err(|error| self.failed(what, error))?;
        let value = converted.map_err(JsError::Refused)?;
        // What a getter queued or rejected as it was read.
        drain(ctx)
            .catch(ctx)
            .map_err(|error| self.failed(what, error))?;
        self.unhandled(ctx, what)?;
        Ok(Done::Manifest(
            goodbones_core::ports::ModuleManifest {
                value,
                inline_functions: found.len(),
            },
            found,
        ))
    }

    /// `None` when the answer is larger than a value may be.
    fn call(
        &self,
        ctx: &Ctx<'_>,
        function: FunctionId,
        file: &str,
        text: &str,
        facts: Box<SourceFacts>,
        syntax: Option<Arc<dyn SyntaxTree + Send + Sync>>,
    ) -> rquickjs::Result<Option<Answer>> {
        let prelude = self.prelude.clone().restore(ctx)?;
        let held = self.functions.borrow().get(function.0).cloned();
        let function = held.ok_or(rquickjs::Error::Unknown)?.restore(ctx)?;
        let input_of: Function<'_> = prelude.get("inputOf")?;
        let parsed = syntax.is_some();
        // Held by the input for as long as the module keeps it, as in Node.
        let facts = Function::new(ctx.clone(), move || query::facts_json(&facts))?;
        let call = self.current.begin(file, syntax);
        let input: Value<'_> = input_of.call((call, file, text, facts, parsed))?;
        let answer: Value<'_> = function.call((input,))?;
        let settle: Function<'_> = prelude.get("settle")?;
        let settled: Array<'_> = settle.call((answer,))?;
        let first: Value<'_> = settled.get(0)?;
        if let Some(value) = first.as_bool() {
            return Ok(Some(Answer::Boolean(value)));
        }
        if let Some(value) = first.as_number() {
            return Ok(Some(Answer::Number(value)));
        }
        if let Some(described) = first.as_string() {
            return Ok(Some(Answer::Other(quoted(&described.to_string()?))));
        }
        let listed: Array<'_> = settled.get(1)?;
        let mut budget = Budget::new(VALUE_BYTES);
        let mut subjects = Vec::new();
        for one in listed.iter::<Array<'_>>() {
            let one = one?;
            let subject: String = one.get(0)?;
            if !budget.take(subject.len()) {
                return Ok(None);
            }
            let range: Option<Vec<f64>> = one.get(1)?;
            let range = match range.as_deref() {
                Some([line, column, end_line, end_column]) => Some(Range {
                    start: Position {
                        line: whole(*line),
                        column: whole(*column),
                    },
                    end: Position {
                        line: whole(*end_line),
                        column: whole(*end_column),
                    },
                }),
                _ => None,
            };
            subjects.push(Subject { subject, range });
        }
        Ok(Some(Answer::Subjects(subjects)))
    }
}

fn too_large() -> String {
    format!(
        "more than the {} MiB a value may hold",
        VALUE_BYTES / (1024 * 1024)
    )
}
