//! omni-template's architecture rules, written in goodbones' vocabulary
//! (`tests/fixtures/omni/architecture.yaml`), over a copy of omni's fixture workspace
//! (`xtask/fixtures/workspace/`, taken at 35da018).
//!
//! omni proves each rule with two kinds of probe, and so does this test:
//! - **A rule's own probe.** Each `[[folder]]`, `[[requires]]`, `[[naming]]`, `[[uses]]`,
//!   `[[surface]]` and `[[members]]` rule in omni's `crates/architecture.toml` carries one.
//!   The probe plants a file, and the rule must refuse the result.
//! - **The fixture cases of `xtask/src/probes.rs`'s `table()`.** These are what must stay
//!   allowed, plus the gaps a weaker tool leaves.
//!
//! A verdict here is "a violation whose message begins `[<omni rule id>]`".
//!
//! Some probes are adapted, each saying why, because goodbones resolves a Rust path through the
//! workspace index where omni's checker reads it as text:
//! - A probe that names a crate its crate does not depend on adds the dependency, as rustc would
//!   require.
//! - A probe that names a module the fixture lacks plants it.
//! - goodbones sees a folder through the files in it, so a probe that plants an empty folder
//!   plants a `mod.rs` in it.
//!
//! [`GAPS`] lists the omni rules goodbones cannot say, with the words each would need, and
//! [`DIVERGENCES`] pins the cases where goodbones' weaker form answers differently.

#![forbid(unsafe_code)]

use std::path::Path;

use goodbones_core::infrastructure::{FileSystemLive, list_source_files};
use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::policy::load::LoadPolicyFileInput;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::evaluate_tree_use_case;
use goodbones_core::modules::policy::use_cases::load_policy_file::load_policy_file_use_case;
use goodbones_core::ports::Language;
use goodbones_rust::rust_language;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/omni");
const ROOTS: [&str; 3] = ["crates", "xtask", "vendor"];

const QUERY: &str = "crates/modules/todos/application/src/queries/find_todo/handler.rs";
const HANDLER_HEAD: &str = "pub fn find_todo_handler() {}\n";
const ENDPOINT: &str = "crates/modules/todos/interface/src/http/create_todo/endpoint.rs";
const REPOSITORY_LIVE: &str =
    "crates/modules/todos/infrastructure/src/repositories/todo/repository_live.rs";
const MODULE_RS: &str = "crates/modules/todos/module/src/module.rs";

/// The omni rules of the six families this fixture's manifest does not express, and the
/// vocabulary each would need. The other families (`[[crate]]`, `[[crate_check]]`,
/// `[[crate_feature]]`, `[[mod_tree]]`, `[[sql]]`, `[[grouped]]`, `[slack]` and cargo-deny) are
/// outside #170's scope.
pub const GAPS: [(&str, &str); 14] = [
    (
        "no-unsafe-code",
        "a fact for an `unsafe` block, fn or impl (a `members` subject over keywords, or a syntax term)",
    ),
    (
        "target-cfg-only-in-runtime",
        "a fact for a `cfg` predicate (attributes, `cfg!`) and for Cargo's `[target.'cfg(…)']` tables",
    ),
    (
        "domain-is-synchronous",
        "a fact for an `async` fn or block (a declaration modifier on member and export sites)",
    ),
    (
        "handler-size-ceiling",
        "a per-file measure (lines) with a ceiling, which `limits` keeps for the whole tree only",
    ),
    (
        "handler-attributes",
        "a fact for an attribute by name (a `members` subject `attributes`); only an attribute's path is an edge",
    ),
    (
        "domain-no-ambient-io",
        "a target below a builtin crate (`std::fs` against `std::time`): a builtin resolves to its crate",
    ),
    (
        "application-no-ambient-io",
        "a target below a builtin crate (`std::fs` against `std::time`): a builtin resolves to its crate",
    ),
    (
        "repository-port-adapters",
        "a capture inside a file name (`{base}_repository.rs` gives `{base}`): `{base}` is the whole stem",
    ),
    (
        "client-port-adapters",
        "a capture inside a file name (`{base}_client.rs` gives `{base}`): `{base}` is the whole stem",
    ),
    (
        "acl-port-adapters",
        "a capture inside a file name (`{base}_acl.rs` gives `{base}`): `{base}` is the whole stem",
    ),
    (
        "test-has-subject",
        "a capture inside a file name (`{base}_test.rs` requires `{base}.rs`): `{base}` is the whole stem",
    ),
    (
        "integration-test-has-subject",
        "a capture inside a file name (`{base}_integration_test.rs` requires `{base}.rs`)",
    ),
    (
        "infrastructure-platform-infra-helpers",
        "an allowlist of symbols on an `exports` rule (`symbolsNot`): it is held at module grain here, admitting all of `database` and `runtime`",
    ),
    (
        "interface-utils-are-leaves",
        "a symbol-grain deny (`platform_infra::auth::Authenticator`): the rest is expressed, and that one item is not",
    ),
];

/// Where the weaker form in the manifest answers otherwise than omni does: the case, omni's
/// verdict on it, and what would close the gap.
pub const DIVERGENCES: [(&str, &str); 4] = [
    (
        "a login endpoint unit token without the coverage header",
        "login-logout-endpoint-unit-token: `header_mentions` needs a content predicate on a required sibling",
    ),
    (
        "a repository names a platform-infra Live by its re-exported name",
        "lives-only-at-composition-roots: `*Live` needs a glob in an `exports` rule's `symbols`",
    ),
    (
        "root.rs declares a root not named for its subdomain",
        "root-named-for-subdomain: `{subdomain|pascal}Root` needs a capture, case-converted, in a surface `match`",
    ),
    (
        "a handler exports one function not named for its concept",
        "one-handler-per-file: `{concept}_handler` needs a capture back-referenced in a surface `match`",
    ),
];

#[derive(Clone)]
enum Mutation {
    /// Write a file whole; a path ending `/` plants the folder with a `mod.rs` in it.
    Write(String, String),
    /// Append to a file.
    Append(String, String),
    /// Add a line under `[dependencies]` in the crate's Cargo.toml.
    Depend(String, String),
}

fn write(path: &str, content: &str) -> Mutation {
    Mutation::Write(path.to_owned(), content.to_owned())
}

fn append(path: &str, content: &str) -> Mutation {
    Mutation::Append(path.to_owned(), content.to_owned())
}

fn depend(crate_dir: &str, line: &str) -> Mutation {
    Mutation::Depend(crate_dir.to_owned(), line.to_owned())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Expect {
    Refuses(&'static str),
    Allows(&'static str),
}

struct Case {
    name: String,
    mutations: Vec<Mutation>,
    expect: Vec<Expect>,
}

fn case(name: &str, mutations: Vec<Mutation>, expect: Vec<Expect>) -> Case {
    Case {
        name: name.to_owned(),
        mutations,
        expect,
    }
}

/// A rule's own probe: the planted file, and the rule must refuse it.
fn probe(id: &'static str, mutations: Vec<Mutation>) -> Case {
    Case {
        name: format!("[{id}] its own probe"),
        mutations,
        expect: vec![Expect::Refuses(id)],
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let target = to.join(entry.file_name());
        if entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn write_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, content).map_err(|error| error.to_string())
}

fn plant(root: &Path, mutation: &Mutation) -> Result<(), String> {
    match mutation {
        Mutation::Write(path, content) => match path.strip_suffix('/') {
            Some(folder) => write_file(&root.join(folder).join("mod.rs"), content),
            None => write_file(&root.join(path), content),
        },
        Mutation::Append(path, content) => {
            let before = std::fs::read_to_string(root.join(path)).unwrap_or_default();
            write_file(&root.join(path), &format!("{before}{content}"))
        }
        Mutation::Depend(crate_dir, line) => {
            let manifest = root.join(crate_dir).join("Cargo.toml");
            let before = std::fs::read_to_string(&manifest).map_err(|error| error.to_string())?;
            let after = if before.contains("[dependencies]\n") {
                before.replacen("[dependencies]\n", &format!("[dependencies]\n{line}\n"), 1)
            } else {
                format!("{before}\n[dependencies]\n{line}\n")
            };
            write_file(&manifest, &after)
        }
    }
}

/// What the policy makes of the tree at `root`: its violations, and its unresolved edges as
/// `file -> specifier`.
fn evaluate(root: &Path) -> Result<(Vec<Violation>, Vec<String>), String> {
    let repo_root = root.to_str().ok_or("the temporary folder is not UTF-8")?;
    let file_system = FileSystemLive::new(root);
    let rust = rust_language(&file_system);
    let languages: [&dyn Language; 1] = [&rust];
    let input = LoadPolicyFileInput {
        repo_root,
        config: None,
        languages: &languages,
        file_system: &file_system,
        modules: None,
        extensions: &[],
        uninstalled: &[],
        screen: None,
        pinned_now: None,
        clock: 0.0,
    };
    let loaded = load_policy_file_use_case(&input).map_err(|refused| refused.error.to_string())?;
    let policy = loaded.policy;
    let roots: Vec<String> = ROOTS.iter().map(|one| (*one).to_owned()).collect();
    let walked = list_source_files(root, &roots, &languages, &[])
        .map_err(|error| format!("{}: {} {}", error.path, error.code, error.description))?;
    let evaluated = evaluate_tree_use_case(
        &policy,
        &file_system,
        walked,
        &loaded.config_path,
        CollectOptions { graph: false },
    )
    .map_err(|error| error.to_string())?;
    let unresolved = evaluated
        .findings
        .unresolved
        .iter()
        .map(|edge| format!("{edge:?}"))
        .collect();
    Ok((evaluated.findings.violations, unresolved))
}

fn refused_by(violations: &[Violation], id: &str) -> bool {
    let tag = format!("[{id}]");
    violations
        .iter()
        .any(|violation| violation.message.starts_with(&tag))
}

fn render(violations: &[Violation]) -> String {
    violations
        .iter()
        .map(|violation| {
            format!(
                "    {} {} ({})",
                violation.file,
                violation.message.split(']').next().unwrap_or_default(),
                violation.subject.as_deref().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Plants one case in a fresh copy of the fixture at `root`, and returns what it got wrong.
fn run_case(root: &Path, one: &Case) -> Result<Vec<String>, String> {
    copy_dir(Path::new(FIXTURE), root)?;
    for mutation in &one.mutations {
        plant(root, mutation)?;
    }
    let (violations, _) = evaluate(root).map_err(|error| format!("{}: {error}", one.name))?;
    Ok(one
        .expect
        .iter()
        .filter(|expect| match expect {
            Expect::Refuses(id) => !refused_by(&violations, id),
            Expect::Allows(id) => refused_by(&violations, id),
        })
        .map(|expect| {
            format!(
                "{}: expected {expect:?}; the violations were\n{}",
                one.name,
                render(&violations)
            )
        })
        .collect())
}

/// Runs every case, each over its own copy of the fixture, on as many threads as there are
/// cores. Returns the failures.
fn run(cases: &[Case]) -> Result<Vec<String>, String> {
    let scratch = tempfile::tempdir().map_err(|error| error.to_string())?;
    let scratch = scratch.path();
    let workers = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let outcomes: Vec<Result<Vec<String>, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                scope.spawn(move || {
                    cases
                        .iter()
                        .enumerate()
                        .skip(worker)
                        .step_by(workers)
                        .map(|(index, one)| run_case(&scratch.join(format!("case-{index}")), one))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| vec![Err("a worker panicked".to_owned())])
            })
            .collect()
    });
    let mut failures = Vec::new();
    for outcome in outcomes {
        failures.extend(outcome?);
    }
    Ok(failures)
}

/// Each expressible rule's own probe, as omni's manifest writes it, adapted where the module
/// doc says.
#[expect(clippy::too_many_lines, reason = "a table of probes, one per rule")]
fn rule_probes() -> Vec<Case> {
    let folder = |id: &'static str, path: &str| probe(id, vec![write(path, "")]);
    let empty = |id: &'static str, path: &str| probe(id, vec![write(path, "")]);
    let source = |id: &'static str, path: &str, text: &str| probe(id, vec![write(path, text)]);
    let m = "crates/modules/todos";
    vec![
        // [[folder]]
        folder("modules-root", "crates/modules/stray.rs"),
        folder("modules-keep", "crates/modules/.keep/stray.rs"),
        folder("module-root", &format!("{m}/helpers/")),
        // Adapted: a stray folder is reported with its top-level node's message, the module's.
        folder("module-root", &format!("{m}/domain/tests/")),
        folder("module-crate", &format!("{m}/domain/stray.rs")),
        folder("domain-src", &format!("{m}/domain/src/helpers.rs")),
        folder("domain-subdomain", &format!("{m}/domain/src/todo/helpers.rs")),
        folder("domain-value-objects", &format!("{m}/domain/src/todo/value_objects/helpers.rs")),
        folder("domain-ports", &format!("{m}/domain/src/ports/todo_repository.rs")),
        folder("domain-ports-repositories", &format!("{m}/domain/src/ports/repositories/helpers.rs")),
        folder("domain-ports-clients", &format!("{m}/domain/src/ports/clients/helpers.rs")),
        folder("domain-ports-acl", &format!("{m}/domain/src/ports/acl/helpers.rs")),
        folder("domain-services", &format!("{m}/domain/src/domain_services/helpers.rs")),
        folder("domain-service", &format!("{m}/domain/src/domain_services/credential_hash/helpers.rs")),
        folder("application-src", &format!("{m}/application/src/helpers.rs")),
        folder("application-commands", &format!("{m}/application/src/commands/helpers.rs")),
        folder("application-command", &format!("{m}/application/src/commands/create_todo/helpers.rs")),
        folder("application-queries", &format!("{m}/application/src/queries/helpers.rs")),
        folder("application-query", &format!("{m}/application/src/queries/find_todo/helpers.rs")),
        folder("application-event-handlers", &format!("{m}/application/src/event_handlers/helpers.rs")),
        folder("application-event-handler", &format!("{m}/application/src/event_handlers/on_todo_created/helpers.rs")),
        folder("application-event-triggers", &format!("{m}/application/src/event_handlers/triggers/helpers.rs")),
        folder("application-sagas", &format!("{m}/application/src/sagas/helpers.rs")),
        folder("application-saga", &format!("{m}/application/src/sagas/archive_todos/helpers.rs")),
        folder("application-policies", &format!("{m}/application/src/policies/helpers.rs")),
        folder("infrastructure-src", &format!("{m}/infrastructure/src/helpers.rs")),
        folder("infrastructure-repositories", &format!("{m}/infrastructure/src/repositories/helpers.rs")),
        folder("infrastructure-repository", &format!("{m}/infrastructure/src/repositories/todo/helpers.rs")),
        folder("infrastructure-clients", &format!("{m}/infrastructure/src/clients/helpers.rs")),
        folder("infrastructure-client", &format!("{m}/infrastructure/src/clients/mailer/helpers.rs")),
        folder("infrastructure-acls", &format!("{m}/infrastructure/src/acl/helpers.rs")),
        folder("infrastructure-acl", &format!("{m}/infrastructure/src/acl/user/helpers.rs")),
        folder("interface-src", &format!("{m}/interface/src/helpers.rs")),
        folder("interface-protocol", &format!("{m}/interface/src/http/helpers.rs")),
        folder("interface-endpoint", &format!("{m}/interface/src/http/create_todo/helpers.rs")),
        folder("interface-events", &format!("{m}/interface/src/events/helpers.rs")),
        folder("interface-event-adapter", &format!("{m}/interface/src/events/user/helpers.rs")),
        folder("imports-src", &format!("{m}/imports/src/helpers.rs")),
        folder("exports-src", "crates/modules/user/exports/src/helpers.rs"),
        folder("module-src", &format!("{m}/module/src/helpers.rs")),
        // [[requires]]
        empty("root-ops-test", &format!("{m}/domain/src/zz_probe/root_ops.rs")),
        empty("events-test", &format!("{m}/domain/src/zz_probe/events.rs")),
        empty("specification-test", &format!("{m}/domain/src/zz_probe/specification.rs")),
        empty("constituent-ops-test", &format!("{m}/domain/src/todo/zz_probe_value_object_ops.rs")),
        empty("domain-service-test", &format!("{m}/domain/src/domain_services/zz_probe/domain_service.rs")),
        empty("command-handler-test", &format!("{m}/application/src/commands/zz_probe/handler.rs")),
        empty("event-handler-test", &format!("{m}/application/src/event_handlers/zz_probe/handler.rs")),
        empty("query-handler-integration-test", &format!("{m}/application/src/queries/zz_probe/handler.rs")),
        empty("saga-test", &format!("{m}/application/src/sagas/zz_probe/saga.rs")),
        empty("endpoint-integration-test", &format!("{m}/interface/src/http/zz_probe/endpoint.rs")),
        empty("login-logout-endpoint-unit-token", &format!("{m}/interface/src/http/logout/endpoint.rs")),
        empty("util-test", &format!("{m}/interface/src/http/zz_probe_util.rs")),
        empty("event-adapter-test", &format!("{m}/interface/src/events/zz_probe/event_adapter.rs")),
        // [[naming]]
        folder("snake-case", &format!("{m}/application/src/commands/createTodo/")),
        // omni judges a file's name up to its last dot.
        empty("snake-case", &format!("{m}/domain/src/todo/foo.Bar_test.rs")),
        source("root-named-for-subdomain", &format!("{m}/domain/src/todo/root.rs"), "pub struct Todo;\n"),
        // [[surface]]
        source(
            "one-handler-per-file",
            &format!("{m}/application/src/commands/create_todo/handler.rs"),
            "pub fn create_todo_handler() {}\npub fn other_handler() {}\n",
        ),
        source(
            "exports-declare-grants-only",
            "crates/modules/user/exports/src/lib.rs",
            "#![forbid(unsafe_code)]\npub mod zz_peer_queries {}\n",
        ),
        source("ports-declare-types-only", &format!("{m}/domain/src/ports/acl/user_acl.rs"), "pub fn helper() {}\n"),
        source(
            "repository-vocabulary",
            &format!("{m}/domain/src/ports/repositories/todo_repository.rs"),
            "pub trait TodoRepository { fn find_by_email(&self); }\n",
        ),
        source("platform-reexports-only", &format!("{m}/module/src/platform.rs"), "pub fn build() {}\n"),
        // [[members]]
        source(
            "domain-no-panics",
            &format!("{m}/domain/src/todo/root_ops.rs"),
            "pub fn create(x: Option<u8>) -> u8 { x.unwrap() }\n",
        ),
        source(
            "module-code-no-panics",
            REPOSITORY_LIVE,
            "pub fn find(x: Option<u8>) -> u8 { x.expect(\"present\") }\n",
        ),
        // Adapted: `serde_json` is a crate the application does not depend on.
        probe(
            "handler-imports",
            vec![
                depend(&format!("{m}/application"), "serde_json = \"1\""),
                write(
                    &format!("{m}/application/src/commands/create_todo/handler.rs"),
                    "pub fn create_todo_handler() { let _ = serde_json::to_string(&1); }\n",
                ),
            ],
        ),
        source(
            "query-handler-imports",
            QUERY,
            "pub fn find_todo_handler() { let _ = omni_unit_of_work::Zz; }\n",
        ),
        // [[uses]]
        source("queries-read-models-only", QUERY, &format!("use todos_domain::todo::root_ops;\n{HANDLER_HEAD}")),
        source(
            "commands-no-database",
            &format!("{m}/application/src/commands/create_todo/handler.rs"),
            "use database::Database;\npub fn create_todo_handler() {}\n",
        ),
        source(
            "event-handlers-like-commands",
            &format!("{m}/application/src/event_handlers/on_todo_created/handler.rs"),
            "use crate::commands::create_todo::handler::create_todo_handler;\npub fn on_todo_created_handler() {}\n",
        ),
        source(
            "sagas-bus-only",
            &format!("{m}/application/src/sagas/archive_todos/saga.rs"),
            "use todos_domain::ports::repositories::todo_repository::TodoRepository;\n",
        ),
        source(
            "policies-read-models-only",
            &format!("{m}/application/src/policies/is_todo_owner_policy.rs"),
            "use todos_domain::todo::root::TodoRoot;\n",
        ),
        source("infrastructure-imports-only-in-acl", REPOSITORY_LIVE, "use todos_imports::user_access_queries;\n"),
        source("repositories-dumb-persistence", REPOSITORY_LIVE, "use omni_cqrs::CommandBus;\n"),
        source("interface-imports-only-in-events", ENDPOINT, "use todos_imports::user_access_domain_events;\n"),
        source(
            "endpoints-reach-use-cases",
            ENDPOINT,
            "use todos_domain::ports::repositories::todo_repository::TodoRepository;\n",
        ),
        source(
            "event-adapters-translate",
            &format!("{m}/interface/src/events/user/event_adapter.rs"),
            "use todos_application::commands::create_todo::handler::create_todo_handler;\n",
        ),
        source(
            "subdomain-isolation",
            &format!("{m}/domain/src/todo/root_ops.rs"),
            "use crate::ports::repositories::todo_repository::TodoRepository;\n",
        ),
        source("root-ops-only-from-command-handlers", ENDPOINT, "use todos_domain::todo::root_ops;\n"),
        source("bus-factories-at-composition-roots", MODULE_RS, "use omni_cqrs::make_command_bus;\n"),
        source("no-whole-library-imports", MODULE_RS, "use omni_cqrs::*;\n"),
        // Adapted: platform-infra has no `database` module in the fixture, and the module
        // crate does not depend on platform-infra.
        probe(
            "lives-only-at-composition-roots",
            platform_infra_live(&format!("{m}/module"))
                .into_iter()
                .chain([write(
                    MODULE_RS,
                    "use platform_infra::database::transaction_driver_live::TransactionDriverLive;\n",
                )])
                .collect(),
        ),
        // Directly in `src/`, which a `/**/` alone does not reach (#299).
        probe(
            "lives-only-at-composition-roots",
            vec![
                append("crates/platform-infra/src/lib.rs", "pub mod zz_live;\n"),
                write("crates/platform-infra/src/zz_live.rs", "pub struct Zz;\n"),
                depend(
                    &format!("{m}/module"),
                    "platform-infra = { path = \"../../../platform-infra\" }",
                ),
                write(MODULE_RS, "use platform_infra::zz_live::Zz;\n"),
            ],
        ),
        probe(
            "constituent-ops-are-domain-private",
            vec![
                append(&format!("{m}/domain/src/lib.rs"), "pub mod zz_value_object_ops;\n"),
                write(&format!("{m}/domain/src/zz_value_object_ops.rs"), "pub fn raise() {}\n"),
                write(REPOSITORY_LIVE, "use todos_domain::zz_value_object_ops::raise;\n"),
            ],
        ),
        source(
            "endpoint-groups-wire-client-ports",
            &format!("{m}/interface/src/http/endpoint_groups.rs"),
            "use todos_infrastructure::clients::mailer::client_live::MailerClientLive;\n",
        ),
        source(
            "interface-utils-are-leaves",
            &format!("{m}/interface/src/http/pagination_util.rs"),
            "use todos_application::commands::create_todo::handler::create_todo_handler;\n",
        ),
        source(
            "constituent-ops-are-domain-private",
            REPOSITORY_LIVE,
            "use todos_domain::todo::priority_value_object_ops::raise;\n",
        ),
        source(
            "acl-adapters-translate-only",
            &format!("{m}/infrastructure/src/acl/user/acl_live.rs"),
            "use todos_domain::ports::repositories::todo_repository::TodoRepository;\n",
        ),
        source(
            "clients-no-persistence",
            &format!("{m}/infrastructure/src/clients/mailer/client_live.rs"),
            "use database::Database;\n",
        ),
        // Adapted: the infrastructure crate does not depend on platform-infra.
        probe(
            "infrastructure-platform-infra-helpers",
            vec![
                depend(&format!("{m}/infrastructure"), "platform-infra = { path = \"../../../platform-infra\" }"),
                write(REPOSITORY_LIVE, "use platform_infra::http::HttpFailure;\n"),
            ],
        ),
        // Adapted: the fixture has no `role` module; this plants its module crate.
        probe(
            "platform-surface-only-at-roots",
            vec![
                write(
                    "crates/modules/role/module/Cargo.toml",
                    "[package]\nname = \"role-module\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
                ),
                write("crates/modules/role/module/src/lib.rs", "pub mod platform;\n"),
                write("crates/modules/role/module/src/platform.rs", "pub struct RoleModule;\n"),
                depend(&format!("{m}/module"), "role-module = { path = \"../../role/module\" }"),
                write(MODULE_RS, "use role_module::platform::RoleModule;\n"),
            ],
        ),
        source(
            "platform-reexports-no-adapters",
            &format!("{m}/module/src/platform.rs"),
            "pub use todos_infrastructure::repositories::todo::repository_live::TodoRepositoryLive;\n",
        ),
        // Adapted: the kernel has no `ports` module in the fixture.
        probe(
            "kernel-ddd-is-domain-safe",
            vec![
                append("crates/kernel/src/lib.rs", "pub mod ports;\n"),
                write("crates/kernel/src/ports.rs", "pub mod event_bus {}\n"),
                write("crates/kernel/src/ddd/ids.rs", "use crate::ports::event_bus::DomainEventBus;\n"),
            ],
        ),
        source(
            "kernel-ids-are-leaves",
            "crates/kernel/src/ddd/ids.rs",
            "use crate::ddd::specification::Specification;\n",
        ),
        // Adapted: platform-infra does not depend on database.
        probe(
            "platform-config-is-a-leaf",
            vec![
                depend("crates/platform-infra", "database = { path = \"../database\" }"),
                write("crates/platform-infra/src/config/mod.rs", "use database::Database;\n"),
            ],
        ),
        probe(
            "platform-seams-name-no-persistence",
            vec![
                depend("crates/platform-infra", "database = { path = \"../database\" }"),
                write("crates/platform-infra/src/http/mod.rs", "use database::Database;\n"),
            ],
        ),
        source(
            "mail-cap-wraps-any-transport",
            "crates/platform-infra/src/email/daily_capped_mailer.rs",
            "use crate::email::log_mailer::LogMailer;\n",
        ),
        // Adapted below: each SDK is a registry dependency the crate does not have.
        probe(
            "sdks-only-in-clients",
            vec![
                depend(&format!("{m}/infrastructure"), "reqwest = \"0.12\""),
                write(REPOSITORY_LIVE, "use reqwest::Client;\n"),
            ],
        ),
        probe(
            "domain-digests-only-in-domain-services",
            vec![
                depend(&format!("{m}/domain"), "sha2 = \"0.10\""),
                write(&format!("{m}/domain/src/todo/root.rs"), "use sha2::Sha256;\n"),
            ],
        ),
        probe(
            "base64-only-where-secrets-are-minted",
            vec![
                depend(&format!("{m}/application"), "base64 = \"0.22\""),
                write(QUERY, "use base64::Engine;\n"),
            ],
        ),
        probe(
            "interface-encodes-in-utils",
            vec![
                depend(&format!("{m}/interface"), "base64 = \"0.22\""),
                write(ENDPOINT, "use base64::Engine;\n"),
            ],
        ),
    ]
}

/// A `database` module in platform-infra holding `transaction_driver_live`, and the crate at
/// `crate_dir` depending on platform-infra.
fn platform_infra_live(crate_dir: &str) -> Vec<Mutation> {
    vec![
        append("crates/platform-infra/src/lib.rs", "pub mod database;\n"),
        write(
            "crates/platform-infra/src/database/mod.rs",
            "pub mod transaction_driver_live;\npub use transaction_driver_live::TransactionDriverLive;\npub fn criteria_to_where() {}\n",
        ),
        write(
            "crates/platform-infra/src/database/transaction_driver_live.rs",
            "pub struct TransactionDriverLive;\n",
        ),
        depend(
            crate_dir,
            "platform-infra = { path = \"../../../platform-infra\" }",
        ),
    ]
}

/// The fixture cases of omni's `probes.rs` `table()` for these families, in its order. The
/// cases for `[[sql]]`, `[[crate]]` and cargo-deny are outside #170's scope.
#[expect(
    clippy::too_many_lines,
    reason = "a table of cases, one entry per case"
)]
fn table() -> Vec<Case> {
    use Expect::{Allows, Refuses};
    let infrastructure = "crates/modules/todos/infrastructure";
    vec![
        case(
            "a query names its own branded id",
            vec![write(QUERY, &format!("use todos_domain::todo::id::TodoId;\n{HANDLER_HEAD}"))],
            vec![Allows("queries-read-models-only")],
        ),
        case(
            "a query names its own ACL port",
            vec![write(
                QUERY,
                &format!("use todos_domain::ports::acl::user_acl::UserAcl;\n{HANDLER_HEAD}"),
            )],
            vec![Allows("queries-read-models-only")],
        ),
        case(
            "a query calls root ops by a fully qualified path, no use",
            vec![write(
                QUERY,
                "pub fn find_todo_handler() { todos_domain::todo::root_ops::create(); }\n",
            )],
            vec![Refuses("queries-read-models-only")],
        ),
        case(
            "a query reaches root ops through a crate alias",
            vec![write(
                QUERY,
                "use todos_domain as d;\npub fn find_todo_handler() { d::todo::root_ops::create(); }\n",
            )],
            vec![Refuses("queries-read-models-only")],
        ),
        case(
            "a query glob-imports a subdomain",
            vec![write(QUERY, &format!("use todos_domain::todo::*;\n{HANDLER_HEAD}"))],
            vec![Refuses("queries-read-models-only")],
        ),
        case(
            "a query names a repository inside a macro body",
            vec![write(
                QUERY,
                "pub fn find_todo_handler() { let _ = vec![todos_domain::ports::repositories::todo_repository::X]; }\n",
            )],
            vec![Refuses("queries-read-models-only")],
        ),
        case(
            "a query test seeds through the repository fake",
            vec![write(
                "crates/modules/todos/application/src/queries/find_todo/handler_integration_test.rs",
                "use todos_domain::todo::root_ops;\n",
            )],
            vec![Allows("queries-read-models-only")],
        ),
        case(
            "an ACL adapter names the imports crate",
            vec![write(
                "crates/modules/todos/infrastructure/src/acl/user/acl_live.rs",
                "use todos_imports::user_access_queries;\n",
            )],
            vec![Allows("infrastructure-imports-only-in-acl")],
        ),
        case(
            "an event adapter names the imports crate",
            vec![write(
                "crates/modules/todos/interface/src/events/user/event_adapter.rs",
                "use todos_imports::user_access_domain_events;\n",
            )],
            vec![Allows("interface-imports-only-in-events")],
        ),
        case(
            "a login endpoint carries a unit token with a coverage header",
            vec![
                write("crates/modules/todos/interface/src/http/login/endpoint.rs", "pub fn login() {}\n"),
                write(
                    "crates/modules/todos/interface/src/http/login/endpoint_test.rs",
                    "// Coverage: the OIDC flow is covered by Playwright and the session repository test.\n",
                ),
            ],
            vec![
                Allows("endpoint-integration-test"),
                Allows("login-logout-endpoint-unit-token"),
            ],
        ),
        case(
            "an endpoint names a client port its module provides as an http dep",
            vec![write(ENDPOINT, "use todos_domain::ports::clients::mailer_client::MailerClient;\n")],
            vec![Refuses("endpoints-reach-use-cases")],
        ),
        case(
            "endpoint_groups wires a client port its module provides as an http dep",
            vec![write(
                "crates/modules/todos/interface/src/http/endpoint_groups.rs",
                "use todos_domain::ports::clients::mailer_client::MailerClient;\n",
            )],
            vec![
                Allows("endpoint-groups-wire-client-ports"),
                Allows("endpoints-reach-use-cases"),
            ],
        ),
        case(
            "an endpoint names a repository port",
            vec![write(
                ENDPOINT,
                "use todos_domain::ports::repositories::todo_repository::TodoRepository;\n",
            )],
            vec![Refuses("endpoints-reach-use-cases")],
        ),
        case(
            "an endpoint names an infrastructure client_live",
            vec![write(
                ENDPOINT,
                "use todos_infrastructure::clients::mailer::client_live::MailerClientLive;\n",
            )],
            vec![Refuses("endpoints-reach-use-cases")],
        ),
        case(
            "an endpoint names a self-contained infrastructure client",
            vec![write(
                ENDPOINT,
                "use todos_infrastructure::clients::stripe::client::StripeClient;\n",
            )],
            vec![Refuses("endpoints-reach-use-cases")],
        ),
        case(
            "a subdomain names another subdomain",
            vec![write(
                "crates/modules/todos/domain/src/todo/root_ops.rs",
                "use crate::tag::id::TagId;\n",
            )],
            vec![Refuses("subdomain-isolation")],
        ),
        case(
            "a repository port names its own root",
            vec![write(
                "crates/modules/todos/domain/src/ports/repositories/todo_repository.rs",
                "use crate::todo::root::TodoRoot;\npub trait TodoRepository { fn find_one(&self) -> Option<TodoRoot>; }\n",
            )],
            vec![
                Allows("repository-vocabulary"),
                Allows("ports-declare-types-only"),
            ],
        ),
        case(
            "domain test code may unwrap",
            vec![write(
                "crates/modules/todos/domain/src/todo/root_ops_test.rs",
                "#[test]\nfn x() { Some(1).unwrap(); }\n",
            )],
            vec![Allows("domain-no-panics")],
        ),
        // Adapted, as the rule's own probe is: platform-infra gains its `database` module.
        case(
            "a repository names a platform-infra Live",
            platform_infra_live(infrastructure)
                .into_iter()
                .chain([write(
                    REPOSITORY_LIVE,
                    "use platform_infra::database::transaction_driver_live::TransactionDriverLive;\n",
                )])
                .collect(),
            vec![Refuses("lives-only-at-composition-roots")],
        ),
        case(
            "a repository names platform-infra's spec compiler",
            platform_infra_live(infrastructure)
                .into_iter()
                .chain([write(REPOSITORY_LIVE, "use platform_infra::database::criteria_to_where;\n")])
                .collect(),
            vec![Allows("lives-only-at-composition-roots")],
        ),
    ]
}

/// The cases of [`DIVERGENCES`], each with the verdict goodbones gives (where omni refuses).
fn divergences() -> Vec<Case> {
    use Expect::Allows;
    let m = "crates/modules/todos";
    vec![
        case(
            "a login endpoint unit token without the coverage header",
            vec![
                write(
                    &format!("{m}/interface/src/http/login/endpoint.rs"),
                    "pub fn login() {}\n",
                ),
                write(
                    &format!("{m}/interface/src/http/login/endpoint_test.rs"),
                    "#[test]\nfn x() {}\n",
                ),
            ],
            vec![Allows("login-logout-endpoint-unit-token")],
        ),
        case(
            "a repository names a platform-infra Live by its re-exported name",
            platform_infra_live(&format!("{m}/infrastructure"))
                .into_iter()
                .chain([write(
                    REPOSITORY_LIVE,
                    "use platform_infra::database::TransactionDriverLive;\n",
                )])
                .collect(),
            vec![Allows("lives-only-at-composition-roots")],
        ),
        case(
            "root.rs declares a root not named for its subdomain",
            vec![write(
                &format!("{m}/domain/src/todo/root.rs"),
                "pub struct TagRoot;\n",
            )],
            vec![Allows("root-named-for-subdomain")],
        ),
        case(
            "a handler exports one function not named for its concept",
            vec![write(
                &format!("{m}/application/src/commands/create_todo/handler.rs"),
                "pub fn other_handler() {}\n",
            )],
            vec![Allows("one-handler-per-file")],
        ),
    ]
}

#[test]
fn the_fixture_workspace_passes_every_rule() {
    let scratch = tempfile::tempdir().unwrap();
    copy_dir(Path::new(FIXTURE), scratch.path()).unwrap();
    let (violations, unresolved) = evaluate(scratch.path()).unwrap();
    assert!(violations.is_empty(), "{}", render(&violations));
    assert!(unresolved.is_empty(), "{unresolved:#?}");
}

#[test]
fn each_rule_refuses_its_own_probe() {
    let failures = run(&rule_probes()).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_probe_table_answers_as_omni_does() {
    let failures = run(&table()).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_divergences_still_diverge() {
    let failures = run(&divergences()).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_manifest_claims_no_rule_it_cannot_say() {
    let manifest = std::fs::read_to_string(Path::new(FIXTURE).join("architecture.yaml")).unwrap();
    let probed: Vec<String> = rule_probes()
        .iter()
        .flat_map(|one| one.expect.clone())
        .map(|expect| match expect {
            Expect::Refuses(id) | Expect::Allows(id) => id.to_owned(),
        })
        .collect();
    for (id, _) in GAPS {
        let partial = probed.iter().any(|one| one == id);
        assert!(
            partial || !manifest.contains(&format!("[{id}]")),
            "`{id}` is a gap and has no probe, but the manifest has a rule claiming it"
        );
    }
}
