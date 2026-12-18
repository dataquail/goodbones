//! The family through `load_policy`: what loads, what is refused, and each rule's verdicts over
//! a workspace handed in through the port.
#![forbid(unsafe_code)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use goodbones_cargo::testing::CargoWorkspaceFake;
use goodbones_cargo::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoExtension, CargoWorkspace, CrateRoot,
    cargo_of, evaluate_manifests_use_case, explain_manifest_use_case,
};
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::ports::Language;
use goodbones_core::testing::{
    FactExtractorFake, FileSystemFake, LanguageFake, ModuleResolverFake,
};

fn with_policy<T>(manifest: &str, then: impl FnOnce(Result<&LoadedPolicy<'_>, String>) -> T) -> T {
    let language =
        LanguageFake::typescript(FactExtractorFake::new(), ModuleResolverFake::default());
    let languages: [&dyn Language; 1] = [&language];
    let text =
        format!("resolve: {{ scopes: [{{ files: \"\", language: typescript }}] }}\n{manifest}");
    let read = parse_yaml(&text).unwrap();
    let fs = FileSystemFake::default();
    let loaded = load_policy(&LoadPolicyInput {
        repo_root: "/repo",
        config_path: "/repo/architecture.yaml",
        manifest: &read.value,
        locate: None,
        languages: &languages,
        file_system: &fs,
        extensions: &[&CargoExtension],
        uninstalled: &[],
        now: 0.0,
    });
    match loaded {
        Ok(policy) => then(Ok(&policy)),
        Err(error) => then(Err(error.to_string())),
    }
}

fn refusal(manifest: &str) -> String {
    with_policy(manifest, |loaded| loaded.err().expect("loaded"))
}

/// `rule file subject` of each violation.
fn verdicts_over(manifest: &str, workspace: CargoWorkspace, fs: &FileSystemFake) -> Vec<String> {
    with_policy(manifest, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        evaluate_manifests_use_case(policy, &CargoWorkspaceFake(Some(workspace)), fs)
            .unwrap()
            .into_iter()
            .map(|one| {
                format!(
                    "{} {} {}",
                    one.rule_name,
                    one.file,
                    one.subject.unwrap_or_default()
                )
                .trim_end()
                .to_owned()
            })
            .collect()
    })
}

fn verdicts(manifest: &str, crates: Vec<CargoCrate>) -> Vec<String> {
    let workspace = CargoWorkspace {
        crates,
        ..CargoWorkspace::default()
    };
    verdicts_over(manifest, workspace, &FileSystemFake::default())
}

fn krate(dir: &str, package: &str, dependencies: Vec<CargoDependency>) -> CargoCrate {
    CargoCrate {
        dir: dir.to_owned(),
        package: package.to_owned(),
        member: true,
        lints_workspace: true,
        dependencies,
        ..CargoCrate::default()
    }
}

fn external(package: &str) -> CargoDependency {
    CargoDependency {
        key: package.to_owned(),
        package: package.to_owned(),
        kind: CargoDependencyKind::Normal,
        workspace: false,
        features: Vec::new(),
        default_features: true,
        optional: false,
    }
}

fn member(package: &str) -> CargoDependency {
    CargoDependency {
        workspace: true,
        ..external(package)
    }
}

fn of_kind(kind: CargoDependencyKind, one: CargoDependency) -> CargoDependency {
    CargoDependency { kind, ..one }
}

const TIERS: &str = r#"
tree:
  "crates/{module}/":
    layout: open
    cargo:
      message: A module takes the kernel.
      workspace: [kernel]
      external: [serde]
    children:
      "domain/":
        layout: open
        cargo:
          package: "{module}-domain"
          workspace: ["{module}-types"]
          devExternal: [proptest]
      "app/":
        layout: open
        cargo: { message: An app takes tokio., reset: true, external: [tokio] }
"#;

#[test]
fn a_list_is_denied_by_default_and_inherited_until_reset() {
    let found = verdicts(
        TIERS,
        vec![
            krate(
                "crates/todos/domain",
                "todos-domain",
                vec![
                    member("kernel"),
                    external("serde"),
                    member("todos-types"),
                    member("user-types"),
                    external("kernel"),
                ],
            ),
            krate(
                "crates/todos/app",
                "todos-app",
                vec![external("tokio"), external("serde")],
            ),
            krate("crates/todos/domain/sub", "other", vec![]),
            krate("tools/gen", "gen", vec![external("anything")]),
        ],
    );
    assert_eq!(
        found,
        [
            "crates-module/domain/cargo crates/todos/domain/Cargo.toml user-types",
            "crates-module/domain/cargo crates/todos/domain/Cargo.toml kernel",
            "crates-module/app/cargo crates/todos/app/Cargo.toml serde",
            "crates-module/domain/cargo crates/todos/domain/sub/Cargo.toml other",
        ]
    );
}

#[test]
fn dev_lists_admit_dev_dependencies_only_and_build_dependencies_use_the_normal_ones() {
    use CargoDependencyKind::{Build, Dev};
    let found = verdicts(
        TIERS,
        vec![krate(
            "crates/a/domain",
            "a-domain",
            vec![
                of_kind(Dev, external("proptest")),
                of_kind(Dev, external("serde")),
                of_kind(Build, external("serde")),
                of_kind(Build, external("proptest")),
            ],
        )],
    );
    assert_eq!(
        found,
        ["crates-module/domain/cargo crates/a/domain/Cargo.toml proptest"]
    );
}

#[test]
fn a_crate_wrong_twice_about_one_dependency_is_one_violation_saying_both() {
    let messages = with_policy(
        r#"
tree:
  "crates/{module}/":
    layout: open
    cargo: { message: "No.", devExternal: [sha2], only: { sha2: { module: [auth] } } }
"#,
        |loaded| {
            let workspace = CargoWorkspace {
                crates: vec![krate("crates/todos", "todos", vec![external("sha2")])],
                ..CargoWorkspace::default()
            };
            evaluate_manifests_use_case(
                cargo_of(loaded.unwrap()).unwrap(),
                &CargoWorkspaceFake(Some(workspace)),
                &FileSystemFake::default(),
            )
            .unwrap()
        },
    );
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0].message,
        "No. (`todos` takes `sha2`, which only module `auth` may, not `todos`; `todos` takes external crate `sha2` as a dependency)"
    );
    assert_eq!(
        messages[0].fingerprint(),
        "cargo|crates-module/cargo|crates/todos/Cargo.toml|sha2"
    );
}

#[test]
fn an_optional_dependency_comes_in_through_its_features_alone() {
    let policy = r#"
tree:
  "kernel/":
    layout: open
    cargo: { external: [cqrs], optional: { cqrs: [application] } }
"#;
    let taking = |optional: bool, features: &[(&str, &str)]| {
        let mut one = krate(
            "kernel",
            "kernel",
            vec![CargoDependency {
                optional,
                ..external("cqrs")
            }],
        );
        one.features = features
            .iter()
            .map(|(name, implied)| ((*name).to_owned(), vec![(*implied).to_owned()]))
            .collect();
        verdicts(policy, vec![one]).len()
    };
    assert_eq!(taking(true, &[("application", "dep:cqrs")]), 0);
    assert_eq!(taking(true, &[("application", "cqrs/full")]), 0);
    assert_eq!(taking(true, &[("other", "cqrs?/full")]), 0);
    assert_eq!(taking(false, &[("application", "dep:cqrs")]), 1);
    assert_eq!(taking(true, &[("default", "cqrs")]), 1);
    assert_eq!(taking(true, &[("default", "cqrs/full")]), 1);
}

#[test]
fn a_forbidden_feature_is_found_beneath_a_node_whoever_governs_the_crate() {
    let policy = r#"
tree:
  "crates/":
    layout: open
    cargo:
      features: [{ dependency: kernel, forbid: [application], message: Off. }]
    children:
      "a/": { layout: open, cargo: { reset: true, workspace: [kernel] } }
"#;
    let mut kernel = krate("kernel", "kernel", vec![]);
    kernel.features = [("default".to_owned(), vec!["application".to_owned()])]
        .into_iter()
        .collect();
    let taking = |default_features: bool| {
        let taken = CargoDependency {
            default_features,
            ..member("kernel")
        };
        verdicts(
            policy,
            vec![
                kernel.clone(),
                krate("crates/a", "a", vec![taken]),
                // Only `features` stands above this one, which is no allowlist.
                krate("crates/b", "b", vec![external("anything")]),
            ],
        )
    };
    assert_eq!(
        taking(true),
        ["crates/cargo-features-0 crates/a/Cargo.toml kernel/application"]
    );
    assert_eq!(taking(false), Vec::<String>::new());
}

const CHECKS: &str = r#"
cargo:
  checks:
    declared: { message: d }
    members: { message: m, within: ["crates/**"], withinNot: ["crates/old/**"] }
    noRenames: { message: r }
    lints: { message: l }
    workspaceForbidsUnsafe: { message: w }
    forbidUnsafe: { message: f }
tree:
  "crates/a/": { layout: open, cargo: { workspace: ["*"] } }
"#;

#[test]
fn each_check_names_the_file_that_breaks_it() {
    let root = |file: &str, forbids_unsafe| CrateRoot {
        file: file.to_owned(),
        forbids_unsafe,
    };
    let clean = || CargoWorkspace {
        crates: vec![CargoCrate {
            roots: vec![
                root("crates/a/src/lib.rs", Some(true)),
                root("crates/a/tests/broken.rs", None),
            ],
            ..krate("crates/a", "a", vec![])
        }],
        unsafe_code: Some("forbid".to_owned()),
        unread: Vec::new(),
    };
    let files = [
        "Cargo.toml",
        "crates/a/Cargo.toml",
        "crates/old/x/Cargo.toml",
        "crates/node_modules/x/Cargo.toml",
        "crates/out/CACHEDIR.TAG",
        "crates/out/package/x/Cargo.toml",
        "vendor/x/Cargo.toml",
    ];
    let fs = FileSystemFake::new(files, &[]);
    assert_eq!(verdicts_over(CHECKS, clean(), &fs), Vec::<String>::new());

    let mut broken = clean();
    broken.unsafe_code = Some("deny".to_owned());
    broken.crates[0].lints_workspace = false;
    broken.crates[0].roots[0].forbids_unsafe = Some(false);
    broken.crates[0].dependencies.push(CargoDependency {
        key: "other".to_owned(),
        ..member("b")
    });
    broken.crates.push(krate("crates/b", "b", vec![]));
    // A crate outside the workspace is nobody's to judge.
    broken.crates.push(CargoCrate {
        member: false,
        lints_workspace: false,
        ..krate("vendor/x", "x", vec![external("anything")])
    });
    let fs = fs.with("crates/target/Cargo.toml", "");
    assert_eq!(
        verdicts_over(CHECKS, broken, &fs),
        [
            "cargo/declared crates/b/Cargo.toml",
            "cargo/noRenames crates/a/Cargo.toml b",
            "cargo/lints crates/a/Cargo.toml",
            "cargo/workspaceForbidsUnsafe Cargo.toml",
            "cargo/forbidUnsafe crates/a/src/lib.rs",
            "cargo/members crates/target/Cargo.toml",
        ]
    );
}

const SLACK: &str = r#"
defs:
  narrow: { external: [http] }
cargo: { slack: { message: "Delete it.", ceiling: CEILING } }
tree:
  "crates/{module}/":
    layout: open
    children:
      "domain/":
        layout: open
        cargo: { use: narrow, workspace: [kernel], devWorkspace: [kernel, support] }
      "app/":
        layout: open
        cargo: { use: narrow, only: { http: { module: [auth, billing] } } }
      "empty/": { layout: open, cargo: { external: [unused] } }
"#;

#[test]
fn a_grant_nobody_uses_is_named_with_where_it_was_written() {
    use CargoDependencyKind::Dev;
    let details = |ceiling: &str, crates: Vec<CargoCrate>| {
        with_policy(&SLACK.replace("CEILING", ceiling), |loaded| {
            let policy = cargo_of(loaded.unwrap()).unwrap();
            let workspace = CargoWorkspace {
                crates,
                ..CargoWorkspace::default()
            };
            evaluate_manifests_use_case(
                policy,
                &CargoWorkspaceFake(Some(workspace)),
                &FileSystemFake::default(),
            )
            .unwrap()
            .into_iter()
            .map(|one| {
                assert_eq!(one.file, "architecture.yaml");
                one.message
            })
            .collect::<Vec<String>>()
        })
    };
    let slack = |ceiling: &str, http: bool| {
        // Already granted by `workspace`, the dev-dependency is no use of the dev grant.
        let domain = vec![of_kind(Dev, member("kernel"))];
        let app = if http { vec![external("http")] } else { vec![] };
        details(
            ceiling,
            vec![
                krate("crates/auth/domain", "auth-domain", domain),
                krate("crates/auth/app", "auth-app", app),
                krate("crates/auth/empty", "auth-empty", vec![]),
            ],
        )
    };
    assert_eq!(
        slack("0", true),
        [
            "Delete it. (crates-module/domain: devWorkspace \"kernel\", which no crate uses)",
            "Delete it. (crates-module/domain: devWorkspace \"support\", which no crate uses)",
            "Delete it. (crates-module/app: only \"http\" under module \"billing\", which no crate uses)",
        ]
    );
    // Used at neither node that shares it, the fragment's entry is slack once.
    assert_eq!(
        slack("0", false)[0],
        "Delete it. (narrow: external \"http\" (via use, at 2 nodes), which no crate uses)"
    );
    assert_eq!(slack("3", true), Vec::<String>::new());
    assert_eq!(slack("2", true).len(), 3);
}

#[test]
fn a_rule_that_cannot_fire_is_refused_at_load() {
    let node = |cargo: &str| format!("tree:\n  \"crates/\": {{ layout: open, cargo: {cargo} }}\n");
    let vacuous = |manifest: &str, rule: &str| {
        let message = refusal(manifest);
        assert!(
            message.contains("they enforce nothing") && message.contains(rule),
            "{message}"
        );
    };
    vacuous(
        &node(r#"{ workspace: ["*"], external: ["*"] }"#),
        "crates/cargo",
    );
    vacuous(
        &node("{ features: [{ dependency: kernel, forbid: [] }] }"),
        "crates/cargo-features-0",
    );
    vacuous(
        &format!(
            "cargo: {{ slack: {{ message: x, ceiling: 1 }} }}\n{}",
            node("{ external: [serde] }")
        ),
        "cargo/slack",
    );
    vacuous(
        "cargo: { checks: { members: { message: x, within: [\"a/**\"], withinNot: [\"a/**\"] } } }\ntree: {}\n",
        "cargo/members",
    );
    vacuous(
        "cargo: { checks: { declared: { message: x } } }\ntree:\n  \"**/\": { layout: open, cargo: { external: [] } }\n",
        "cargo/declared",
    );
    // One list open, or both with a name to hold, still enforces something.
    for cargo in [
        r#"{ workspace: ["*"] }"#,
        r#"{ workspace: ["*"], external: ["*"], package: app }"#,
        "{}",
    ] {
        with_policy(&node(cargo), |loaded| assert!(loaded.is_ok(), "{cargo}"));
    }
}

#[test]
fn what_reads_as_a_rule_and_is_none_is_refused_where_it_is_written() {
    let node = |cargo: &str| {
        format!("tree:\n  \"crates/{{module}}/\": {{ layout: open, cargo: {cargo} }}\n")
    };
    for (manifest, expected) in [
        (
            "tree:\n  \"crates/\":\n    layout: open\n    children:\n      lib.rs: { cargo: {} }\n"
                .to_owned(),
            "children[\"lib.rs\"].cargo: `cargo` is about the crates in a folder",
        ),
        (
            node("{ external: [x], only: { x: { tier: [a] } } }"),
            "cargo.only.x.tier: `{tier}` is not a capture",
        ),
        (
            node("{ external: [x], only: { x: {} } }"),
            "cargo.only.x: `only` names no capture",
        ),
        (
            node("{ external: [x], optional: { y: [f] } }"),
            "cargo.optional.y: no list grants `y`",
        ),
        (
            node("{ workspace: [\"{tier}-x\"] }"),
            "cargo.workspace[0]: ",
        ),
        (
            node("{ externals: [x] }"),
            "cargo.externals: Unexpected key",
        ),
        (
            "cargo: { checks: { lint: { message: x } } }\ntree: {}\n".to_owned(),
            "cargo.checks.lint: Unexpected key",
        ),
    ] {
        let message = refusal(&manifest);
        assert!(message.contains(expected), "{message}\nlacks {expected}");
    }
}

#[test]
fn a_workspace_that_cannot_be_read_whole_is_not_judged() {
    with_policy(TIERS, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let fs = FileSystemFake::default();
        let absent = evaluate_manifests_use_case(policy, &CargoWorkspaceFake(None), &fs);
        assert!(absent.unwrap_err().to_string().contains("no `Cargo.toml`"));
        let partly = CargoWorkspace {
            unread: vec![(
                "crates/a/Cargo.toml".to_owned(),
                "does not parse".to_owned(),
            )],
            ..CargoWorkspace::default()
        };
        let partly = evaluate_manifests_use_case(policy, &CargoWorkspaceFake(Some(partly)), &fs);
        assert!(
            partly
                .unwrap_err()
                .to_string()
                .contains("  crates/a/Cargo.toml: does not parse")
        );
    });
    // Without the family's keys no workspace is asked for.
    with_policy("tree: {}\n", |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let none = CargoWorkspaceFake(None);
        let found = evaluate_manifests_use_case(policy, &none, &FileSystemFake::default());
        assert_eq!(found, Ok(Vec::new()));
    });
}

#[test]
fn a_manifest_is_explained_with_its_captures_filled_in() {
    with_policy(TIERS, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let one = explain_manifest_use_case(policy, "crates/todos/domain/Cargo.toml").unwrap();
        assert_eq!(one.package, ["todos-domain"]);
        assert_eq!(
            one.takes,
            [
                (
                    "workspace",
                    vec!["kernel".to_owned(), "todos-types".to_owned()]
                ),
                ("external", vec!["serde".to_owned()]),
                ("devExternal", vec!["proptest".to_owned()]),
            ]
        );
        assert_eq!(
            explain_manifest_use_case(policy, "crates/todos/domain/src/lib.rs"),
            None
        );
        assert_eq!(explain_manifest_use_case(policy, "tools/Cargo.toml"), None);
    });
}
