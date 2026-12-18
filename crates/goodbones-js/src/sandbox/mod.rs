//! The thread `QuickJS` runs on: the context a module sees, and the jobs the engine sends it.

mod convert;
mod loader;

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::value::json_quote;
use goodbones_core::ports::syntax_matcher::{Position, Range};
use rquickjs::context::intrinsic;
use rquickjs::{
    Array, CatchResultExt as _, CaughtError, Context, Ctx, Exception, Function, Module, Object,
    Persistent, Runtime, Value,
};

use crate::bounds::{Bounds, STACK_BYTES, VALUE_BYTES};
use crate::error::JsError;
use crate::ports::{Console, ModuleFiles, Stamp};
use crate::wire::{Answer, Ask, Done, Event, Exported, FunctionId, Job, ModuleId, Subject, Told};
use convert::{Budget, plain_data};
pub(crate) use loader::contained;
use loader::{ENTRY, SiblingLoader, SiblingResolver, declare};

const PRELUDE: &str = include_str!("prelude.js");

/// What both sides look at while a job runs.
pub(crate) struct Shared {
    /// When the running job is out of time. The engine moves it by the time it spends answering.
    pub deadline: Mutex<Instant>,
    /// Whether the interrupt stopped the running job.
    pub interrupted: AtomicBool,
    /// Every module loaded so far, by its real path, and what its file was as it was read.
    pub loaded: Mutex<Vec<(String, Option<Stamp>)>>,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            deadline: Mutex::new(Instant::now()),
            interrupted: AtomicBool::new(false),
            loaded: Mutex::new(Vec::new()),
        }
    }

    pub fn deadline(&self) -> Instant {
        *self.deadline.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_deadline(&self, at: Instant) {
        *self.deadline.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    pub fn note_loaded(&self, real: &str, stamp: Option<Stamp>) {
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((real.to_owned(), stamp));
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

/// The channel to the engine, and which call is running: a tree or a fact asked for after its
/// call returned is gone.
struct Wire {
    events: Sender<Event>,
    jobs: Receiver<Job>,
    call: Cell<u32>,
}

impl Wire {
    fn ask(&self, call: u32, ask: Ask) -> Result<Told, String> {
        if call != self.call.get() {
            return Err(
                "a function's `facts` and `syntax` answer only until it returns".to_owned(),
            );
        }
        let gone = || "the engine is gone".to_owned();
        self.events.send(Event::Ask(ask)).map_err(|_| gone())?;
        match self.jobs.recv() {
            Ok(Job::Told(told)) => Ok(told),
            _ => Err(gone()),
        }
    }
}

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

type Held<T> = RefCell<Vec<Persistent<T>>>;

struct Sandbox {
    setup: Setup,
    wire: Rc<Wire>,
    prelude: Persistent<Object<'static>>,
    modules: Held<Object<'static>>,
    functions: Held<Function<'static>>,
    inline: Cell<usize>,
}

/// Runs jobs until the engine is dropped.
pub(crate) fn run(setup: Setup, jobs: Receiver<Job>, events: Sender<Event>) {
    let wire = Rc::new(Wire {
        events,
        jobs,
        call: Cell::new(0),
    });
    let stopped = |detail: String| {
        let _ = wire.jobs.recv();
        let _ = wire.events.send(Event::Done(Err(JsError::Stopped(detail))));
    };
    let (runtime, context) = match Runtime::new()
        .and_then(|runtime| Ok((Context::custom::<Intrinsics>(&runtime)?, runtime)))
    {
        Ok((context, runtime)) => (runtime, context),
        Err(error) => return stopped(error.to_string()),
    };
    runtime.set_max_stack_size(STACK_BYTES);
    runtime.set_memory_limit(setup.bounds.memory_bytes);
    let shared = Arc::clone(&setup.shared);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let late = Instant::now() >= shared.deadline();
        if late {
            shared.interrupted.store(true, Atomic::SeqCst);
        }
        late
    })));
    runtime.set_loader(
        SiblingResolver {
            root: setup.root.clone(),
            files: Arc::clone(&setup.files),
        },
        SiblingLoader {
            files: Arc::clone(&setup.files),
            shared: Arc::clone(&setup.shared),
        },
    );
    let prepared = context.with(|ctx| {
        prelude_of(&ctx, &wire, &setup)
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
        wire: Rc::clone(&wire),
        prelude,
        modules: RefCell::default(),
        functions: RefCell::default(),
        inline: Cell::new(0),
    };
    while let Ok(job) = wire.jobs.recv() {
        let done = context.with(|ctx| sandbox.run_job(&ctx, job));
        if wire.events.send(Event::Done(done)).is_err() {
            break;
        }
    }
}

fn thrown(ctx: &Ctx<'_>, detail: &str) -> rquickjs::Error {
    Exception::throw_message(ctx, detail)
}

fn prelude_of<'js>(
    ctx: &Ctx<'js>,
    wire: &Rc<Wire>,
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
    host.set(
        "print",
        Function::new(ctx.clone(), move |text: String| console.print(&text))?,
    )?;
    let json = |ask: Result<Told, String>, ctx: &Ctx<'js>| match ask {
        Ok(Told::Json(text)) => Ok(text),
        Ok(Told::Refused(detail)) | Err(detail) => Err(thrown(ctx, &detail)),
        Ok(Told::Anchor(_)) => Err(thrown(ctx, "the engine answered another question")),
    };
    let asking = Rc::clone(wire);
    host.set(
        "facts",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, call: u32| {
            json(asking.ask(call, Ask::Facts), &ctx)
        })?,
    )?;
    let asking = Rc::clone(wire);
    host.set(
        "findAll",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, call: u32, rule: String| {
                json(asking.ask(call, Ask::FindAll(rule)), &ctx)
            },
        )?,
    )?;
    let asking = Rc::clone(wire);
    host.set(
        "anchorAt",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, call: u32, line: f64, column: f64| {
                if !line.is_finite() || !column.is_finite() {
                    return Ok(Value::new_null(ctx));
                }
                let position = Position {
                    line: whole(line),
                    column: whole(column),
                };
                match asking.ask(call, Ask::AnchorAt(position)) {
                    Ok(Told::Anchor(None)) => Ok(Value::new_null(ctx)),
                    Ok(Told::Anchor(Some(name))) => {
                        rquickjs::String::from_str(ctx, &name).map(rquickjs::String::into_value)
                    }
                    Ok(Told::Refused(detail)) | Err(detail) => Err(thrown(&ctx, &detail)),
                    Ok(Told::Json(_)) => Err(thrown(&ctx, "the engine answered another question")),
                }
            },
        )?,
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
    fn run_job<'js>(&self, ctx: &Ctx<'js>, job: Job) -> Result<Done, JsError> {
        match job {
            Job::Import { real, what } => self.import(ctx, &real, &what).map(Done::Imported),
            Job::Export { module, name } => self
                .export(ctx, module, &name)
                .catch(ctx)
                .map(Done::Exported)
                .map_err(|error| self.failed(&format!("the export {}", json_quote(&name)), error)),
            Job::Manifest { module, what } => self.manifest(ctx, module, &what),
            Job::Call {
                function,
                what,
                file,
                text,
                parsed,
            } => {
                self.wire.call.set(self.wire.call.get().wrapping_add(1));
                let called = self.call(ctx, function, &file, &text, parsed).catch(ctx);
                self.wire.call.set(self.wire.call.get().wrapping_add(1));
                match called {
                    Ok(Some(answer)) => Ok(Done::Answered(answer)),
                    Ok(None) => Err(JsError::Value {
                        what,
                        detail: too_large(),
                    }),
                    Err(error) => Err(self.failed(&what, error)),
                }
            }
            Job::Told(_) => Err(JsError::Stopped("an answer nothing asked for".to_owned())),
        }
    }

    /// Why a job failed, a bound named where one was what stopped it.
    fn failed(&self, what: &str, error: CaughtError<'_>) -> JsError {
        let what = what.to_owned();
        if self.setup.shared.interrupted.load(Atomic::SeqCst) {
            return JsError::TimedOut {
                what,
                limit: self.setup.bounds.call_timeout,
            };
        }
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
                JsError::threw(&format!("{name}: {message}{hint}"))
            }
            // With no memory left there is none for the error either.
            CaughtError::Value(value) if value.is_null() => memory(what),
            CaughtError::Value(value) => {
                let text = value
                    .as_string()
                    .and_then(|one| one.to_string_lossy().ok())
                    .unwrap_or_else(|| format!("{:?}", value.type_of()));
                JsError::threw(&text)
            }
            CaughtError::Error(rquickjs::Error::Allocation) => memory(what),
            CaughtError::Error(rquickjs::Error::WouldBlock) => JsError::Refused(
                "it waits at its top level for something that never happens".to_owned(),
            ),
            CaughtError::Error(error) => JsError::threw(&error.to_string()),
        }
    }

    fn import(&self, ctx: &Ctx<'_>, real: &str, what: &str) -> Result<ModuleId, JsError> {
        // Looked at before it is read: a change while it runs is then a change.
        self.setup
            .shared
            .note_loaded(real, self.setup.files.stamp(real));
        let text =
            loader::source_of(self.setup.files.as_ref(), real, None).map_err(JsError::Refused)?;
        let evaluated = || -> rquickjs::Result<Persistent<Object<'static>>> {
            // Named apart from the same file imported as a sibling, which Node also evaluates
            // apart.
            let module = declare(ctx, &format!("{real}{ENTRY}"), &text)?;
            let (module, settled) = Module::eval(module)?;
            settled.finish::<()>()?;
            Ok(Persistent::save(ctx, module.namespace()?))
        };
        let namespace = evaluated()
            .catch(ctx)
            .map_err(|error| self.failed(what, error))?;
        let mut modules = self.modules.borrow_mut();
        modules.push(namespace);
        Ok(ModuleId(modules.len() - 1))
    }

    fn namespace<'js>(&self, ctx: &Ctx<'js>, module: ModuleId) -> rquickjs::Result<Object<'js>> {
        let held = self.modules.borrow().get(module.0).cloned();
        held.ok_or(rquickjs::Error::Unknown)?.restore(ctx)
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
        let found: Value<'js> = self.namespace(ctx, module)?.get(name)?;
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
                let namespace = self.namespace(ctx, module)?;
                let value = if namespace.contains_key("default")? {
                    namespace.get("default")?
                } else {
                    // A namespace is an object of its own kind, read here as a plain one.
                    let plain = Object::new(ctx.clone())?;
                    for key in namespace.keys::<String>() {
                        let key = key?;
                        plain.set(&key, namespace.get::<_, Value<'_>>(&key)?)?;
                    }
                    plain.into_value()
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
        parsed: bool,
    ) -> rquickjs::Result<Option<Answer>> {
        let prelude = self.prelude.clone().restore(ctx)?;
        let held = self.functions.borrow().get(function.0).cloned();
        let function = held.ok_or(rquickjs::Error::Unknown)?.restore(ctx)?;
        let input_of: Function<'_> = prelude.get("inputOf")?;
        let input: Value<'_> = input_of.call((self.wire.call.get(), file, text, parsed))?;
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
            return Ok(Some(Answer::Other(described.to_string()?)));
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
